//! S3 호환 객체 저장소 (AWS Signature V4). 업체가 바뀌어도 endpoint·region·path style만 바꾼다.
//!
//! | 업체 | `S3_ENDPOINT` | `S3_REGION` | `S3_PATH_STYLE` |
//! |---|---|---|---|
//! | AWS S3 (서울) | `https://s3.ap-northeast-2.amazonaws.com` | `ap-northeast-2` | false |
//! | NCP Object Storage | `https://kr.object.ncloudstorage.com` | `kr-standard` | true |
//! | Cloudflare R2 | `https://<account>.r2.cloudflarestorage.com` | `auto` | true |
//! | MinIO (로컬·사내) | `http://localhost:9000` | `us-east-1` | true |
use super::*;
use crate::http::{client, transport_error};
use chrono::{DateTime, Utc};
use hmac::{Hmac, Mac};
use reqwest::{Method, StatusCode, Url};
use sha2::{Digest, Sha256};
use std::time::Duration;

const PROVIDER: &str = "s3";
/// 키는 매번 새 이름(UUID·sha)으로 쓰고 같은 키를 고쳐 쓰지 않는다 → CDN·브라우저가 1년 동안 그대로 둔다
pub const IMMUTABLE_CACHE: &str = "public, max-age=31536000, immutable";

#[derive(Debug, Clone)]
pub struct S3Config {
    pub endpoint: String,
    pub region: String,
    pub bucket: String,
    pub access_key_id: String,
    pub secret_access_key: String,
    /// true: `endpoint/bucket/key`, false: `bucket.endpoint/key`
    pub path_style: bool,
    /// 공개 주소 기준 (CDN). 예: `https://img.example.com`
    pub public_base_url: String,
}

pub struct S3Store {
    cfg: S3Config,
    http: reqwest::Client,
}

impl S3Store {
    pub fn new(cfg: S3Config) -> Self {
        S3Store {
            cfg,
            http: client(Duration::from_secs(20)),
        }
    }

    /// 요청 주소와 서명에 쓸 Host
    fn object_url(&self, key: &str) -> Result<(Url, String)> {
        let base = Url::parse(&self.cfg.endpoint).map_err(|e| {
            IntegrationError::permanent(PROVIDER, "CONFIG", format!("S3_ENDPOINT: {e}"))
        })?;
        let host = base.host_str().unwrap_or_default();
        let host = if self.cfg.path_style {
            host.to_string()
        } else {
            format!("{}.{host}", self.cfg.bucket)
        };
        let host = match base.port() {
            Some(p) => format!("{host}:{p}"),
            None => host,
        };
        let path = if self.cfg.path_style {
            format!("/{}/{}", self.cfg.bucket, key)
        } else {
            format!("/{key}")
        };
        let url = Url::parse(&format!(
            "{}://{host}{}",
            base.scheme(),
            uri_encode_path(&path)
        ))
        .map_err(|e| IntegrationError::permanent(PROVIDER, "CONFIG", e.to_string()))?;
        Ok((url, host))
    }

    async fn send(
        &self,
        method: Method,
        key: &str,
        body: Vec<u8>,
        content_type: Option<&str>,
    ) -> Result<(StatusCode, Vec<u8>)> {
        validate_key(PROVIDER, key)?;
        let (url, host) = self.object_url(key)?;
        let payload_hash = hex::encode(Sha256::digest(&body));
        let now = Utc::now();
        let mut headers: Vec<(String, String)> = vec![
            ("host".into(), host),
            ("x-amz-content-sha256".into(), payload_hash.clone()),
            (
                "x-amz-date".into(),
                now.format("%Y%m%dT%H%M%SZ").to_string(),
            ),
        ];
        if let Some(ct) = content_type {
            headers.push(("content-type".into(), ct.into()));
            headers.push(("cache-control".into(), IMMUTABLE_CACHE.into()));
        }
        let auth = sign(
            &SignInput {
                method: method.as_str(),
                path: url.path(),
                query: "",
                headers: &headers,
                payload_hash: &payload_hash,
                region: &self.cfg.region,
                service: "s3",
                access_key_id: &self.cfg.access_key_id,
                secret_access_key: &self.cfg.secret_access_key,
            },
            now,
        );
        let mut req = self.http.request(method, url);
        for (k, v) in &headers {
            if k != "host" {
                req = req.header(k.as_str(), v.as_str());
            }
        }
        let res = req
            .header("authorization", auth)
            .body(body)
            .send()
            .await
            .map_err(|e| transport_error(PROVIDER, e))?;
        let status = res.status();
        let bytes = res
            .bytes()
            .await
            .map_err(|e| transport_error(PROVIDER, e))?;
        Ok((status, bytes.to_vec()))
    }
}

/// S3 오류 본문(XML `<Code>`)과 HTTP 상태로 분류
fn s3_error(status: StatusCode, body: &[u8]) -> IntegrationError {
    let text = String::from_utf8_lossy(body);
    let tag = |t: &str| {
        let open = format!("<{t}>");
        text.find(&open).and_then(|i| {
            let rest = &text[i + open.len()..];
            rest.find(&format!("</{t}>")).map(|j| rest[..j].to_string())
        })
    };
    let code = tag("Code").unwrap_or_else(|| format!("HTTP_{}", status.as_u16()));
    let message = tag("Message").unwrap_or_default();
    let kind = if status == StatusCode::TOO_MANY_REQUESTS || code == "SlowDown" {
        crate::ErrorKind::Retryable
    } else if status.is_server_error() || status == StatusCode::REQUEST_TIMEOUT {
        crate::ErrorKind::Unknown
    } else {
        crate::ErrorKind::Permanent
    };
    IntegrationError::new(kind, PROVIDER, code, message)
}

#[async_trait]
impl ObjectStore for S3Store {
    fn info(&self) -> AdapterInfo {
        AdapterInfo {
            provider: PROVIDER,
            api_version: "sigv4",
        }
    }
    async fn put(&self, key: &str, bytes: Vec<u8>, content_type: &str) -> Result<()> {
        match self
            .send(Method::PUT, key, bytes, Some(content_type))
            .await?
        {
            (s, _) if s.is_success() => Ok(()),
            (s, b) => Err(s3_error(s, &b)),
        }
    }
    async fn get(&self, key: &str) -> Result<Option<Vec<u8>>> {
        match self.send(Method::GET, key, Vec::new(), None).await? {
            (s, b) if s.is_success() => Ok(Some(b)),
            (StatusCode::NOT_FOUND, _) => Ok(None),
            (s, b) => Err(s3_error(s, &b)),
        }
    }
    async fn delete(&self, key: &str) -> Result<()> {
        match self.send(Method::DELETE, key, Vec::new(), None).await? {
            (s, _) if s.is_success() || s == StatusCode::NOT_FOUND => Ok(()),
            (s, b) => Err(s3_error(s, &b)),
        }
    }
    fn public_url(&self, key: &str) -> String {
        join_url(&self.cfg.public_base_url, key)
    }
}

/// RFC 3986 비예약 문자와 `/`만 그대로 (S3 경로 규칙: 한 번만 인코딩)
fn uri_encode_path(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    for b in path.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~/".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

pub(crate) struct SignInput<'a> {
    pub method: &'a str,
    /// 이미 인코딩된 경로
    pub path: &'a str,
    /// 이미 정렬·인코딩된 쿼리 (없으면 빈 문자열)
    pub query: &'a str,
    /// 서명할 헤더 (이름 소문자)
    pub headers: &'a [(String, String)],
    pub payload_hash: &'a str,
    pub region: &'a str,
    pub service: &'a str,
    pub access_key_id: &'a str,
    pub secret_access_key: &'a str,
}

fn hmac(key: &[u8], data: &str) -> Vec<u8> {
    let mut m = Hmac::<Sha256>::new_from_slice(key).expect("hmac key");
    m.update(data.as_bytes());
    m.finalize().into_bytes().to_vec()
}

/// AWS Signature V4 → `Authorization` 헤더 값
pub(crate) fn sign(i: &SignInput<'_>, now: DateTime<Utc>) -> String {
    let amz_date = now.format("%Y%m%dT%H%M%SZ").to_string();
    let date = now.format("%Y%m%d").to_string();
    let mut hs: Vec<(String, String)> = i
        .headers
        .iter()
        .map(|(k, v)| (k.to_ascii_lowercase(), v.trim().to_string()))
        .collect();
    hs.sort();
    let canonical_headers: String = hs.iter().map(|(k, v)| format!("{k}:{v}\n")).collect();
    let signed_headers = hs
        .iter()
        .map(|(k, _)| k.as_str())
        .collect::<Vec<_>>()
        .join(";");
    let canonical = format!(
        "{}\n{}\n{}\n{canonical_headers}\n{signed_headers}\n{}",
        i.method, i.path, i.query, i.payload_hash
    );
    let scope = format!("{date}/{}/{}/aws4_request", i.region, i.service);
    let to_sign = format!(
        "AWS4-HMAC-SHA256\n{amz_date}\n{scope}\n{}",
        hex::encode(Sha256::digest(canonical.as_bytes()))
    );
    let k = hmac(format!("AWS4{}", i.secret_access_key).as_bytes(), &date);
    let k = hmac(&k, i.region);
    let k = hmac(&k, i.service);
    let k = hmac(&k, "aws4_request");
    let signature = hex::encode(hmac(&k, &to_sign));
    format!(
        "AWS4-HMAC-SHA256 Credential={}/{scope}, SignedHeaders={signed_headers}, Signature={signature}",
        i.access_key_id
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    /// AWS SigV4 테스트 모음 `get-vanilla`
    #[test]
    fn sigv4_aws_test_suite_get_vanilla() {
        let now = Utc.with_ymd_and_hms(2015, 8, 30, 12, 36, 0).unwrap();
        let headers = vec![
            ("Host".to_string(), "example.amazonaws.com".to_string()),
            ("X-Amz-Date".to_string(), "20150830T123600Z".to_string()),
        ];
        let auth = sign(
            &SignInput {
                method: "GET",
                path: "/",
                query: "",
                headers: &headers,
                payload_hash: &hex::encode(Sha256::digest(b"")),
                region: "us-east-1",
                service: "service",
                access_key_id: "AKIDEXAMPLE",
                secret_access_key: "wJalrXUtnFEMI/K7MDENG+bPxRfiCYEXAMPLEKEY",
            },
            now,
        );
        assert_eq!(
            auth,
            "AWS4-HMAC-SHA256 Credential=AKIDEXAMPLE/20150830/us-east-1/service/aws4_request, SignedHeaders=host;x-amz-date, Signature=5fa00fa31553b73ebf1942676e86291e8372ff2a2260956d9b8aae1d763fbf31"
        );
    }

    /// S3 PUT 서명이 AWS SDK(botocore `S3SigV4Auth`)와 같은지 — 같은 입력으로 뽑은 값
    #[test]
    fn sigv4_matches_botocore_s3_put() {
        let now = Utc.with_ymd_and_hms(2026, 12, 18, 3, 4, 5).unwrap();
        let hash = hex::encode(Sha256::digest(b"hello"));
        let headers = vec![
            ("host".to_string(), "localhost:9000".to_string()),
            ("x-amz-content-sha256".to_string(), hash.clone()),
            ("x-amz-date".to_string(), "20261218T030405Z".to_string()),
            ("content-type".to_string(), "image/jpeg".to_string()),
        ];
        let auth = sign(
            &SignInput {
                method: "PUT",
                path: "/yeogi-img/products/a.jpg",
                query: "",
                headers: &headers,
                payload_hash: &hash,
                region: "kr-standard",
                service: "s3",
                access_key_id: "AKID",
                secret_access_key: "SECRET/KEY",
            },
            now,
        );
        assert_eq!(
            auth,
            "AWS4-HMAC-SHA256 Credential=AKID/20261218/kr-standard/s3/aws4_request, SignedHeaders=content-type;host;x-amz-content-sha256;x-amz-date, Signature=c898b5fb96034d627c9242edff663eec8274d5677c268977e4324c78ee9bc3c9"
        );
    }

    #[test]
    fn urls_and_errors() {
        let s = |path_style| {
            S3Store::new(S3Config {
                endpoint: "https://kr.object.ncloudstorage.com".into(),
                region: "kr-standard".into(),
                bucket: "yeogi-img".into(),
                access_key_id: "a".into(),
                secret_access_key: "b".into(),
                path_style,
                public_base_url: "https://img.example.com/".into(),
            })
        };
        let (u, h) = s(true).object_url("products/a b.jpg").unwrap();
        assert_eq!(
            u.as_str(),
            "https://kr.object.ncloudstorage.com/yeogi-img/products/a%20b.jpg"
        );
        assert_eq!(h, "kr.object.ncloudstorage.com");
        let (u, h) = s(false).object_url("products/a.jpg").unwrap();
        assert_eq!(
            u.as_str(),
            "https://yeogi-img.kr.object.ncloudstorage.com/products/a.jpg"
        );
        assert_eq!(h, "yeogi-img.kr.object.ncloudstorage.com");
        assert_eq!(
            s(true).public_url("products/a.jpg"),
            "https://img.example.com/products/a.jpg"
        );

        let e = s3_error(
            StatusCode::FORBIDDEN,
            b"<Error><Code>SignatureDoesNotMatch</Code><Message>no</Message></Error>",
        );
        assert_eq!(
            (e.code.as_str(), e.kind),
            ("SignatureDoesNotMatch", crate::ErrorKind::Permanent)
        );
        assert_eq!(
            s3_error(
                StatusCode::SERVICE_UNAVAILABLE,
                b"<Error><Code>SlowDown</Code></Error>"
            )
            .kind,
            crate::ErrorKind::Retryable
        );
        assert_eq!(
            s3_error(StatusCode::INTERNAL_SERVER_ERROR, b"").kind,
            crate::ErrorKind::Unknown
        );
    }
}
