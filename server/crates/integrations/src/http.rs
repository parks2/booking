//! reqwest 공통: 타임아웃과 오류 분류
use crate::error::{ErrorKind, IntegrationError};
use reqwest::StatusCode;
use serde_json::Value;
use std::time::Duration;

pub(crate) fn client(timeout: Duration) -> reqwest::Client {
    reqwest::Client::builder()
        .timeout(timeout)
        .connect_timeout(Duration::from_secs(3))
        .user_agent("yeogi-server/0.1")
        .build()
        .expect("reqwest client")
}

/// 전송 단계 오류: 연결 실패는 요청이 안 간 것, 그 밖(타임아웃 등)은 갔는지 모름
pub(crate) fn transport_error(provider: &'static str, e: reqwest::Error) -> IntegrationError {
    let kind = if e.is_connect() {
        ErrorKind::Retryable
    } else {
        ErrorKind::Unknown
    };
    IntegrationError::new(kind, provider, "TRANSPORT", e.to_string())
}

/// HTTP 상태와 업체 오류 본문(`{code, message}` 또는 `{errorCode, errorMessage}`)으로 분류
pub(crate) fn status_error(
    provider: &'static str,
    status: StatusCode,
    body: &Value,
) -> IntegrationError {
    let code = body
        .get("code")
        .or_else(|| body.get("errorCode"))
        .and_then(Value::as_str)
        .map(str::to_string)
        .unwrap_or_else(|| format!("HTTP_{}", status.as_u16()));
    let message = body
        .get("message")
        .or_else(|| body.get("errorMessage"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let kind = if status == StatusCode::TOO_MANY_REQUESTS {
        ErrorKind::Retryable
    } else if status.is_server_error() || status == StatusCode::REQUEST_TIMEOUT {
        ErrorKind::Unknown
    } else {
        ErrorKind::Permanent
    };
    IntegrationError::new(kind, provider, code, message)
}

/// 응답을 JSON으로 읽고 2xx가 아니면 분류된 오류로
pub(crate) async fn json_or_error(
    provider: &'static str,
    res: reqwest::Response,
) -> Result<Value, IntegrationError> {
    let status = res.status();
    let body: Value = match res.bytes().await {
        Ok(b) if b.is_empty() => Value::Null,
        Ok(b) => serde_json::from_slice(&b).unwrap_or(Value::Null),
        Err(e) => return Err(transport_error(provider, e)),
    };
    if status.is_success() {
        Ok(body)
    } else {
        Err(status_error(provider, status, &body))
    }
}
