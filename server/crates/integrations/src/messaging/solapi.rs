//! 솔라피 메시지 API v4 (https://developers.solapi.com). 그룹 API를 써서 "요청 ID 먼저 커밋" 흐름을 맞춘다:
//! 그룹 생성(= 요청 ID) → 메시지 추가 → 그룹 발송. 재시도 때는 그룹 상태를 조회한다.
use super::*;
use crate::http::{client, json_or_error, transport_error};
use crate::IntegrationError;
use base64::{engine::general_purpose::STANDARD, Engine};
use hmac::{Hmac, Mac};
use rand::RngCore;
use serde_json::{json, Value};
use sha2::Sha256;
use std::time::Duration;

const PROVIDER: &str = "solapi";

pub struct Solapi {
    base_url: String,
    api_key: String,
    api_secret: String,
    /// 등록된 발신번호
    sender: String,
    /// 카카오 비즈니스 채널 ID (알림톡)
    pf_id: String,
    http: reqwest::Client,
}

impl Solapi {
    pub fn new(
        base_url: impl Into<String>,
        api_key: &str,
        api_secret: &str,
        sender: &str,
        pf_id: &str,
    ) -> Self {
        Solapi {
            base_url: base_url.into().trim_end_matches('/').to_string(),
            api_key: api_key.into(),
            api_secret: api_secret.into(),
            sender: sender.into(),
            pf_id: pf_id.into(),
            http: client(Duration::from_secs(10)),
        }
    }

    /// `Authorization: HMAC-SHA256 apiKey=…, date=…, salt=…, signature=hex(HMAC(secret, date+salt))`
    fn auth_header(&self) -> String {
        let date = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        let mut salt = [0u8; 16];
        rand::thread_rng().fill_bytes(&mut salt);
        let salt = hex::encode(salt);
        Self::sign(&self.api_key, &self.api_secret, &date, &salt)
    }

    pub(crate) fn sign(api_key: &str, secret: &str, date: &str, salt: &str) -> String {
        let mut mac = Hmac::<Sha256>::new_from_slice(secret.as_bytes()).expect("hmac key");
        mac.update(date.as_bytes());
        mac.update(salt.as_bytes());
        let sig = hex::encode(mac.finalize().into_bytes());
        format!("HMAC-SHA256 apiKey={api_key}, date={date}, salt={salt}, signature={sig}")
    }

    fn message_json(&self, msg: &OutboundMessage) -> Value {
        let base = json!({ "to": msg.to, "from": self.sender });
        let mut m = base.as_object().unwrap().clone();
        match &msg.body {
            Body::Sms { text } => {
                m.insert("type".into(), "SMS".into());
                m.insert("text".into(), text.clone().into());
            }
            Body::Lms { subject, text } => {
                m.insert("type".into(), "LMS".into());
                m.insert("subject".into(), subject.clone().into());
                m.insert("text".into(), text.clone().into());
            }
            Body::Mms {
                subject,
                text,
                image_id,
            } => {
                m.insert("type".into(), "MMS".into());
                m.insert("subject".into(), subject.clone().into());
                m.insert("text".into(), text.clone().into());
                m.insert("imageId".into(), image_id.clone().into());
            }
            Body::Alimtalk {
                template_id,
                text,
                buttons,
                fallback,
            } => {
                m.insert("type".into(), "ATA".into());
                // 솔라피는 알림톡 실패 시 `text`로 문자를 대체 발송한다. 대체 문구가 따로 있으면 그것을 쓴다
                m.insert(
                    "text".into(),
                    fallback
                        .as_ref()
                        .map(|f| f.text.clone())
                        .unwrap_or_else(|| text.clone())
                        .into(),
                );
                if let Some(Fallback {
                    subject: Some(s), ..
                }) = fallback
                {
                    m.insert("subject".into(), s.clone().into());
                }
                let btns: Vec<Value> = buttons
                    .iter()
                    .map(|b| json!({ "buttonType": "WL", "buttonName": b.name, "linkMo": b.url, "linkPc": b.url }))
                    .collect();
                m.insert(
                    "kakaoOptions".into(),
                    json!({
                        "pfId": self.pf_id,
                        "templateId": template_id,
                        "buttons": btns,
                        "disableSms": fallback.is_none(),
                    }),
                );
            }
        }
        Value::Object(m)
    }

    async fn call(
        &self,
        method: reqwest::Method,
        path: &str,
        body: Option<Value>,
    ) -> Result<Value> {
        let mut req = self
            .http
            .request(method, format!("{}{}", self.base_url, path))
            .header("Authorization", self.auth_header());
        if let Some(b) = body {
            req = req.json(&b);
        }
        let res = req.send().await.map_err(|e| transport_error(PROVIDER, e))?;
        json_or_error(PROVIDER, res).await
    }
}

#[async_trait]
impl Messenger for Solapi {
    fn info(&self) -> AdapterInfo {
        AdapterInfo {
            provider: PROVIDER,
            api_version: "messages-v4",
        }
    }

    async fn prepare(&self) -> Result<String> {
        let v = self
            .call(
                reqwest::Method::POST,
                "/messages/v4/groups",
                Some(json!({})),
            )
            .await?;
        v.get("groupId")
            .and_then(Value::as_str)
            .map(str::to_string)
            .ok_or_else(|| IntegrationError::unknown(PROVIDER, "NO_GROUP_ID", "groupId 없음"))
    }

    async fn send(&self, request_id: &str, msg: &OutboundMessage) -> Result<SendReceipt> {
        let path = format!("/messages/v4/groups/{request_id}/messages");
        self.call(
            reqwest::Method::PUT,
            &path,
            Some(json!({ "messages": [self.message_json(msg)] })),
        )
        .await?;
        let v = self
            .call(
                reqwest::Method::POST,
                &format!("/messages/v4/groups/{request_id}/send"),
                None,
            )
            .await?;
        let msg_id = v
            .get("messageList")
            .and_then(|l| l.as_object())
            .and_then(|o| o.keys().next().cloned());
        Ok(SendReceipt {
            provider_msg_id: msg_id,
            channel: msg.body.channel(),
        })
    }

    async fn lookup(&self, request_id: &str) -> Result<LookupResult> {
        let v = self
            .call(
                reqwest::Method::GET,
                &format!("/messages/v4/groups/{request_id}"),
                None,
            )
            .await?;
        let status = v.get("status").and_then(Value::as_str).unwrap_or("");
        let total = v
            .pointer("/count/total")
            .and_then(Value::as_i64)
            .unwrap_or(0);
        Ok(match status {
            "PENDING" if total == 0 => LookupResult::NotSent,
            // 메시지는 추가됐지만 발송 요청 전에 끊겼다 → 다시 send 해도 같은 그룹이라 한 번만 나간다
            "PENDING" => LookupResult::NotSent,
            "FAILED" => LookupResult::Failed {
                code: v.get("log").map(|l| l.to_string()).unwrap_or_default(),
            },
            "COMPLETE"
                if v.pointer("/count/successful")
                    .and_then(Value::as_i64)
                    .unwrap_or(0)
                    > 0 =>
            {
                LookupResult::Delivered
            }
            _ => LookupResult::Accepted {
                provider_msg_id: None,
            },
        })
    }

    async fn upload_mms_image(&self, jpg: &[u8]) -> Result<String> {
        let v = self
            .call(
                reqwest::Method::POST,
                "/storage/v1/files",
                Some(json!({ "file": STANDARD.encode(jpg), "type": "MMS" })),
            )
            .await?;
        v.get("fileId")
            .and_then(Value::as_str)
            .map(str::to_string)
            .ok_or_else(|| IntegrationError::permanent(PROVIDER, "NO_FILE_ID", "fileId 없음"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signature_format() {
        let h = Solapi::sign("KEY", "SECRET", "2026-12-17T00:00:00.000Z", "abc");
        assert!(h.starts_with(
            "HMAC-SHA256 apiKey=KEY, date=2026-12-17T00:00:00.000Z, salt=abc, signature="
        ));
        let sig = h.rsplit('=').next().unwrap();
        assert_eq!(sig.len(), 64);
        // 같은 입력 → 같은 서명
        assert_eq!(
            h,
            Solapi::sign("KEY", "SECRET", "2026-12-17T00:00:00.000Z", "abc")
        );
    }
}
