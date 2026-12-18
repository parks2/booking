//! 로컬 개발용 이미지 내려보내기 `/files/{key}` — 저장소가 `local`·`memory`일 때만 붙는다.
//! 운영(`s3`)에서는 CDN이 저장소를 바로 내보내므로 api를 거치지 않는다.
use crate::{error::ApiError, AppState};
use axum::{
    extract::{Path, State},
    http::header,
    response::IntoResponse,
};
use integrations::storage::content_type_for;

pub async fn get(
    State(s): State<AppState>,
    Path(key): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    let bytes = s
        .ctx
        .ext
        .storage
        .get(&key)
        .await
        .map_err(|_| ApiError::NotFound)?
        .ok_or(ApiError::NotFound)?;
    Ok((
        [
            (header::CONTENT_TYPE, content_type_for(&key)),
            // 키에 UUID가 들어가 내용이 바뀌지 않는다
            (header::CACHE_CONTROL, "public, max-age=31536000, immutable"),
        ],
        bytes,
    ))
}
