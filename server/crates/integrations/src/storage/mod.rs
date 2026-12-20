//! 객체 저장소 (상품 이미지·MMS 합성용 업체 이미지). 업무 코드는 키(`products/…/x.jpg`)만 DB에 남기고,
//! 화면에는 [`ObjectStore::public_url`](CDN 주소)로 내보낸다.
//!
//! - `memory`: 테스트용
//! - `local`: 로컬 개발. 폴더에 저장하고 api가 `/files/{key}`로 내보낸다
//! - `s3`: S3 호환 API (SigV4) — AWS S3, NCP Object Storage, Cloudflare R2, MinIO 등을 설정만 바꿔 쓴다
use crate::{AdapterInfo, IntegrationError, Result};
use async_trait::async_trait;

mod local;
mod memory;
mod s3;

pub use local::LocalStore;
pub use memory::MemoryStore;
pub use s3::{S3Config, S3Store};

#[async_trait]
pub trait ObjectStore: Send + Sync {
    fn info(&self) -> AdapterInfo;
    /// 같은 키로 다시 쓰면 덮어쓴다 (멱등)
    async fn put(&self, key: &str, bytes: Vec<u8>, content_type: &str) -> Result<()>;
    /// 없으면 `None`
    async fn get(&self, key: &str) -> Result<Option<Vec<u8>>>;
    /// 없어도 성공 (멱등)
    async fn delete(&self, key: &str) -> Result<()>;
    /// 브라우저·앱이 읽는 공개 주소 (CDN 기준 주소 + 키)
    fn public_url(&self, key: &str) -> String;
}

/// 키 규칙: 영문 소문자·숫자·`/._-`, 512자 이하, `..`·빈 구간·앞뒤 `/` 금지
pub fn validate_key(provider: &'static str, key: &str) -> Result<()> {
    let ok = !key.is_empty()
        && key.len() <= 512
        && key
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"/._-".contains(&b))
        && key
            .split('/')
            .all(|s| !s.is_empty() && s != "." && s != "..");
    if ok {
        Ok(())
    } else {
        Err(IntegrationError::permanent(
            provider,
            "INVALID_KEY",
            format!("쓸 수 없는 키: {key}"),
        ))
    }
}

/// DB 값 → 화면 주소. 키면 공개 주소로 바꾸고, 이미 주소(`http(s)://`)이거나 개발용 `sample://`이면 그대로 둔다
pub fn display_url(store: &dyn ObjectStore, value: &str) -> String {
    if is_stored_key(value) {
        store.public_url(value)
    } else {
        value.to_string()
    }
}

/// 저장소 키인가 (주소·`sample://`가 아님)
pub fn is_stored_key(value: &str) -> bool {
    !value.contains("://")
}

/// 확장자로 Content-Type (로컬 내려보내기용)
pub fn content_type_for(key: &str) -> &'static str {
    match key.rsplit('.').next() {
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("png") => "image/png",
        Some("webp") => "image/webp",
        Some("html") => "text/html; charset=utf-8",
        _ => "application/octet-stream",
    }
}

fn join_url(base: &str, key: &str) -> String {
    format!("{}/{}", base.trim_end_matches('/'), key)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys() {
        assert!(validate_key("t", "products/0194/mms/a.jpg").is_ok());
        for bad in ["", "/a", "a/", "a//b", "a/../b", "A.jpg", "a b", "a?.jpg"] {
            assert!(validate_key("t", bad).is_err(), "{bad}");
        }
        let m = MemoryStore::new("https://cdn.example.com/");
        assert_eq!(
            display_url(&m, "products/a.jpg"),
            "https://cdn.example.com/products/a.jpg"
        );
        assert_eq!(display_url(&m, "sample://surf"), "sample://surf");
        assert_eq!(display_url(&m, "https://x/y.png"), "https://x/y.png");
    }
}
