//! 웹훅 서명 공통: `x-webhook-timestamp`(유닉스 초) + `x-webhook-signature: sha256=<hex>`,
//! 서명 = HMAC-SHA256(비밀값, "{timestamp}.{본문}"). 시각이 5분 넘게 차이 나면 재전송으로 보고 거절,
//! 비교는 상수 시간. 실제 공급사가 자기 형식(헤더 이름·서명 대상)을 쓰면 어댑터에서 같은 원칙으로 맞춘다
use hmac::{Hmac, Mac};
use sha2::Sha256;

pub const TIMESTAMP_HEADER: &str = "x-webhook-timestamp";
pub const SIGNATURE_HEADER: &str = "x-webhook-signature";
/// 허용하는 시각 차이 (초)
pub const TOLERANCE_SECS: i64 = 300;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SignatureError {
    #[error("서명 헤더가 없어요")]
    Missing,
    #[error("서명 시각이 너무 오래됐거나 맞지 않아요")]
    Stale,
    #[error("서명이 맞지 않아요")]
    Mismatch,
}

fn mac(secret: &[u8], ts: i64, body: &[u8]) -> Hmac<Sha256> {
    let mut m = Hmac::<Sha256>::new_from_slice(secret).expect("hmac key");
    m.update(ts.to_string().as_bytes());
    m.update(b".");
    m.update(body);
    m
}

/// 서명 값 (`sha256=<hex>`)
pub fn sign(secret: &[u8], ts: i64, body: &[u8]) -> String {
    format!(
        "sha256={}",
        hex::encode(mac(secret, ts, body).finalize().into_bytes())
    )
}

fn header<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
    headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(name))
        .map(|(_, v)| v.trim())
}

pub fn verify(
    secret: &[u8],
    headers: &[(String, String)],
    body: &[u8],
    now_unix: i64,
) -> Result<(), SignatureError> {
    let ts: i64 = header(headers, TIMESTAMP_HEADER)
        .ok_or(SignatureError::Missing)?
        .parse()
        .map_err(|_| SignatureError::Stale)?;
    let sig = header(headers, SIGNATURE_HEADER).ok_or(SignatureError::Missing)?;
    if (now_unix - ts).abs() > TOLERANCE_SECS {
        return Err(SignatureError::Stale);
    }
    let raw = sig
        .strip_prefix("sha256=")
        .and_then(|h| hex::decode(h).ok())
        .ok_or(SignatureError::Mismatch)?;
    mac(secret, ts, body)
        .verify_slice(&raw)
        .map_err(|_| SignatureError::Mismatch)
}

/// 보내는 쪽(테스트·mock)용 헤더
pub fn signed_headers(secret: &[u8], body: &[u8], now_unix: i64) -> Vec<(String, String)> {
    vec![
        (TIMESTAMP_HEADER.into(), now_unix.to_string()),
        (SIGNATURE_HEADER.into(), sign(secret, now_unix, body)),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verify_signature_window_and_tamper() {
        let k = b"secret";
        let body = br#"{"eventKey":"e1"}"#;
        let h = signed_headers(k, body, 1_000_000);
        assert_eq!(verify(k, &h, body, 1_000_000), Ok(()));
        assert_eq!(verify(k, &h, body, 1_000_000 + 299), Ok(()));
        assert_eq!(
            verify(k, &h, body, 1_000_000 + 301),
            Err(SignatureError::Stale)
        );
        assert_eq!(
            verify(k, &h, b"{\"eventKey\":\"e2\"}", 1_000_000),
            Err(SignatureError::Mismatch)
        );
        assert_eq!(
            verify(b"other", &h, body, 1_000_000),
            Err(SignatureError::Mismatch)
        );
        assert_eq!(
            verify(k, &[], body, 1_000_000),
            Err(SignatureError::Missing)
        );
        // 시각을 바꾸면 서명이 맞지 않는다 (재전송 창을 늘리려는 조작)
        let mut moved = h.clone();
        moved[0].1 = (1_000_000 + 200).to_string();
        assert_eq!(
            verify(k, &moved, body, 1_000_200),
            Err(SignatureError::Mismatch)
        );
    }
}
