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
}

#[derive(Debug, thiserror::Error)]
pub enum ApiError {
    #[error("not found")]
    NotFound,
    #[error("{1}")]
    BadRequest(&'static str, String),
    #[error(transparent)]
    Db(#[from] sqlx::Error),
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let (status, code, title, detail) = match &self {
            ApiError::NotFound => (StatusCode::NOT_FOUND, "NOT_FOUND", "찾을 수 없어요", None),
            ApiError::BadRequest(code, d) => (
                StatusCode::BAD_REQUEST,
                *code,
                "요청이 올바르지 않아요",
                Some(d.clone()),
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
        };
        (
            status,
            [(header::CONTENT_TYPE, "application/problem+json")],
            Json(body),
        )
            .into_response()
    }
}
