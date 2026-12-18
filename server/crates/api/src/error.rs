//! RFC 9457 problem+json 오류 (05-api §1)
use axum::{
    http::{header, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use serde::Serialize;
use utoipa::ToSchema;

#[derive(Debug, Serialize, ToSchema)]
pub struct Problem {
    #[serde(rename = "type")]
    pub kind: String,
    pub title: String,
    pub status: u16,
    pub code: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// `LINK_GONE`일 때만: reissued · revoked · cancelled (BR-24)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Debug, thiserror::Error)]
pub enum ApiError {
    #[error("not found")]
    NotFound,
    #[error("{1}")]
    BadRequest(&'static str, String),
    #[error("unauthorized")]
    Unauthorized,
    /// 업무 규칙 위반 (상태, 코드, 문구)
    #[error("{1}")]
    Rule(u16, &'static str, String),
    /// 410 쿠폰 링크 무효 (사유, 문구)
    #[error("{1}")]
    LinkGone(&'static str, String),
    #[error(transparent)]
    Db(#[from] sqlx::Error),
    #[error("{0}")]
    Internal(String),
}

impl From<infra::process::ProcessError> for ApiError {
    fn from(e: infra::process::ProcessError) -> Self {
        use infra::process::ProcessError as P;
        match e {
            P::Rule(status, code, msg) => ApiError::Rule(status, code, msg),
            P::LinkGone(reason, msg) => ApiError::LinkGone(reason, msg),
            P::Db(e) => ApiError::Db(e),
            // 외부 업체 장애는 내부 사정을 숨기고 503
            P::External(e) => {
                tracing::error!(error = %e, "external error");
                ApiError::Rule(
                    503,
                    "UPSTREAM_UNAVAILABLE",
                    "잠시 후 다시 시도해 주세요".into(),
                )
            }
            P::Other(e) => ApiError::Internal(e.to_string()),
        }
    }
}

impl ApiError {
    /// (HTTP 상태, problem+json 본문) — 멱등 응답 저장에도 쓴다
    pub fn status_and_body(&self) -> (StatusCode, serde_json::Value) {
        let (status, code, title, detail) = match self {
            ApiError::NotFound => (StatusCode::NOT_FOUND, "NOT_FOUND", "찾을 수 없어요", None),
            ApiError::BadRequest(code, d) => (
                StatusCode::BAD_REQUEST,
                *code,
                "요청이 올바르지 않아요",
                Some(d.clone()),
            ),
            ApiError::Unauthorized => (
                StatusCode::UNAUTHORIZED,
                "UNAUTHORIZED",
                "인증이 필요해요",
                None,
            ),
            ApiError::LinkGone(_, msg) => (
                StatusCode::GONE,
                "LINK_GONE",
                "더 이상 쓸 수 없는 링크예요",
                Some(msg.clone()),
            ),
            ApiError::Rule(s, code, msg) => (
                StatusCode::from_u16(*s).unwrap_or(StatusCode::BAD_REQUEST),
                *code,
                "요청을 처리할 수 없어요",
                Some(msg.clone()),
            ),
            ApiError::Db(e) => {
                tracing::error!(error = %e, "db error");
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "INTERNAL",
                    "잠시 후 다시 시도해 주세요",
                    None,
                )
            }
            ApiError::Internal(e) => {
                tracing::error!(error = %e, "internal error");
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "INTERNAL",
                    "잠시 후 다시 시도해 주세요",
                    None,
                )
            }
        };
        let body = Problem {
            kind: format!(
                "https://docs.yeogi.example/problems/{}",
                code.to_lowercase()
            ),
            title: title.into(),
            status: status.as_u16(),
            code: code.into(),
            detail,
            reason: match self {
                ApiError::LinkGone(r, _) => Some((*r).into()),
                _ => None,
            },
        };
        (status, serde_json::to_value(body).unwrap())
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let (status, body) = self.status_and_body();
        problem_response(status, body)
    }
}

pub fn problem_response(status: StatusCode, body: serde_json::Value) -> Response {
    (
        status,
        [(header::CONTENT_TYPE, "application/problem+json")],
        Json(body),
    )
        .into_response()
}
