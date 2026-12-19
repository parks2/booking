//! 상품 이미지 올리기 (F-810 MMS 합성용 업체 이미지, F-813 대표·추가 이미지).
//! 파일은 객체 저장소에, DB에는 키만 둔다. 화면에는 `display_url`로 공개 주소를 내보낸다.
//! 운영 어드민 API(`POST /products/{id}/mms-image` 등)가 붙기 전에는 `api media upload` 명령으로 쓴다.
use super::{Ctx, PResult, ProcessError};
use integrations::storage;
use serde::Serialize;
use std::io::Cursor;
use uuid::Uuid;

/// 올린 파일 크기 상한 (02-service-plan §6.9 상세 블록 이미지 2MB)
pub const MAX_BYTES: usize = 2 * 1024 * 1024;
/// 해제 폭탄 방지: 가로·세로 상한
pub const MAX_SIDE: u32 = 6000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Slot {
    /// 대표 이미지 (`products.image_url`) — 가로 750px 이상
    Main,
    /// 추가 이미지 (`products.gallery`, 10장까지) — 올리기만 하고, 상세 저장(`product_detail::save`) 때 상품에 붙는다. 가로 750px 이상
    Gallery,
    /// MMS 합성용 업체 이미지 (`products.mms_image_key`, 바코드 미포함) — 가로 320px 이상
    Mms,
    /// 상세 블록 이미지 — 올리기만 하고, 블록 저장(`product_detail::save`) 때 상품에 붙는다. 가로 750px 이상
    Detail,
}

impl Slot {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "main" => Some(Slot::Main),
            "gallery" => Some(Slot::Gallery),
            "mms" => Some(Slot::Mms),
            "detail" => Some(Slot::Detail),
            _ => None,
        }
    }
    fn dir(self) -> &'static str {
        match self {
            Slot::Main => "main",
            Slot::Gallery => "gallery",
            Slot::Mms => "mms",
            Slot::Detail => "detail",
        }
    }
    fn min_width(self) -> u32 {
        match self {
            Slot::Mms => 320,
            _ => 750,
        }
    }
}

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Uploaded {
    pub key: String,
    pub url: String,
    pub width: u32,
    pub height: u32,
    pub bytes: usize,
    pub content_type: &'static str,
}

/// 형식(JPG·PNG·WebP)·용량·크기 검사 → (확장자, Content-Type, 가로, 세로)
pub fn inspect(bytes: &[u8], slot: Slot) -> PResult<(&'static str, &'static str, u32, u32)> {
    if bytes.len() > MAX_BYTES {
        return Err(ProcessError::rule(
            422,
            "IMAGE_TOO_LARGE",
            format!("이미지는 {}MB 이하로 올려 주세요", MAX_BYTES / 1024 / 1024),
        ));
    }
    let bad_format =
        || ProcessError::rule(422, "IMAGE_FORMAT", "JPG·PNG·WebP 이미지만 올릴 수 있어요");
    let reader = image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|_| bad_format())?;
    let (ext, ct) = match reader.format() {
        Some(image::ImageFormat::Jpeg) => ("jpg", "image/jpeg"),
        Some(image::ImageFormat::Png) => ("png", "image/png"),
        Some(image::ImageFormat::WebP) => ("webp", "image/webp"),
        _ => return Err(bad_format()),
    };
    let (w, h) = reader.into_dimensions().map_err(|_| bad_format())?;
    if w > MAX_SIDE || h > MAX_SIDE {
        return Err(ProcessError::rule(
            422,
            "IMAGE_TOO_BIG",
            format!("가로·세로 {MAX_SIDE}px 이하로 올려 주세요"),
        ));
    }
    if w < slot.min_width() {
        return Err(ProcessError::rule(
            422,
            "IMAGE_TOO_SMALL",
            format!("가로 {}px 이상 이미지를 올려 주세요", slot.min_width()),
        ));
    }
    Ok((ext, ct, w, h))
}

/// 검사 → 저장소에 쓰기 → DB에 키 기록 → (대표·MMS) 이전 파일 지우기.
/// 키에 UUID를 넣어 매번 새 이름으로 쓴다 → CDN 캐시를 비울 필요가 없다
pub async fn upload_product_image(
    ctx: &Ctx,
    product_id: Uuid,
    slot: Slot,
    bytes: Vec<u8>,
) -> PResult<Uploaded> {
    let (ext, content_type, width, height) = inspect(&bytes, slot)?;
    // 촬영 위치 등 메타데이터는 저장하지 않는다 (세로 사진 회전은 적용)
    let bytes = super::image_meta::strip_metadata(ext, bytes);
    let (width, height) = image::ImageReader::new(std::io::Cursor::new(&bytes))
        .with_guessed_format()
        .ok()
        .and_then(|r| r.into_dimensions().ok())
        .unwrap_or((width, height));
    let exists: Option<(Option<String>, Option<String>, i32)> = sqlx::query_as(
        "SELECT image_url, mms_image_key,
                GREATEST(jsonb_array_length(gallery), COALESCE(jsonb_array_length(detail_draft->'gallery'), 0))
         FROM products WHERE id = $1",
    )
    .bind(product_id)
    .fetch_optional(&ctx.pool)
    .await?;
    let Some((old_main, old_mms, gallery_len)) = exists else {
        return Err(ProcessError::rule(
            404,
            "NOT_FOUND",
            "상품을 찾을 수 없어요",
        ));
    };
    if slot == Slot::Gallery && gallery_len >= 10 {
        return Err(ProcessError::rule(
            422,
            "GALLERY_FULL",
            "추가 이미지는 10장까지예요",
        ));
    }
    let key = format!(
        "products/{product_id}/{}/{}.{ext}",
        slot.dir(),
        Uuid::now_v7().simple()
    );
    let size = bytes.len();
    ctx.ext.storage.put(&key, bytes, content_type).await?;

    let sql = match slot {
        Slot::Main => "UPDATE products SET image_url = $2, updated_at = now() WHERE id = $1",
        Slot::Mms => "UPDATE products SET mms_image_key = $2, updated_at = now() WHERE id = $1",
        // 추가·상세 이미지는 상세를 저장할 때 붙는다 (판매 중이면 초안 → 확인 뒤 반영).
        // 저장하지 않고 떠나면 `sweep_unattached`가 지운다
        Slot::Gallery | Slot::Detail => {
            "INSERT INTO product_uploads (product_id, key) VALUES ($1, $2)"
        }
    };
    if let Err(e) = sqlx::query(sql)
        .bind(product_id)
        .bind(&key)
        .execute(&ctx.pool)
        .await
    {
        // 기록에 실패하면 방금 올린 파일은 아무도 가리키지 않는다 → 지운다
        let _ = ctx.ext.storage.delete(&key).await;
        return Err(e.into());
    }
    let old = match slot {
        Slot::Main => old_main,
        Slot::Mms => old_mms,
        Slot::Gallery | Slot::Detail => None,
    };
    if let Some(old) = old.filter(|o| storage::is_stored_key(o) && *o != key) {
        if let Err(e) = ctx.ext.storage.delete(&old).await {
            tracing::warn!(key = %old, error = %e, "이전 상품 이미지 삭제 실패 (남아도 동작에는 영향 없음)");
        }
    }
    Ok(Uploaded {
        url: ctx.ext.storage.public_url(&key),
        key,
        width,
        height,
        bytes: size,
        content_type,
    })
}

/// DB 이미지 값(키·주소·`sample://`) → 화면 주소
pub fn display_url(ctx: &Ctx, value: Option<String>) -> Option<String> {
    value.map(|v| storage::display_url(ctx.ext.storage.as_ref(), &v))
}

/// 상품의 상세 이미지 키인지 (`products/{id}/detail/…`)
pub fn is_detail_key(product_id: Uuid, key: &str) -> bool {
    key.strip_prefix(&format!("products/{product_id}/detail/"))
        .is_some_and(|rest| !rest.is_empty() && !rest.contains('/'))
        && storage::is_stored_key(key)
}

/// 추가 이미지 배열(키 목록) → 주소 목록
pub fn display_gallery(ctx: &Ctx, gallery: &serde_json::Value) -> serde_json::Value {
    match gallery.as_array() {
        Some(items) => items
            .iter()
            .map(|v| match v.as_str() {
                Some(s) => {
                    serde_json::Value::String(storage::display_url(ctx.ext.storage.as_ref(), s))
                }
                None => v.clone(),
            })
            .collect(),
        None => gallery.clone(),
    }
}

/// 올린 뒤 이 시간이 지나도 상품에 붙지 않은 추가·상세 이미지는 지운다
pub const UNATTACHED_TTL_HOURS: i32 = 24;

/// 상품(고객 화면·초안) 어디에도 붙지 않은 채 오래된 업로드를 지운다 → 지운 파일 수.
/// 상품 행을 잠근 채 파일부터 지우고 기록을 지운다 → 같은 순간 상세 저장이 그 파일을 붙이지 못한다
pub async fn sweep_unattached(ctx: &Ctx, ttl_hours: i32) -> PResult<usize> {
    let due: Vec<(String, Uuid)> = sqlx::query_as(
        "SELECT key, product_id FROM product_uploads
         WHERE created_at < now() - make_interval(hours => $1)
         ORDER BY created_at LIMIT 200",
    )
    .bind(ttl_hours)
    .fetch_all(&ctx.pool)
    .await?;
    let mut deleted = 0;
    for (key, product_id) in due {
        let mut tx = ctx.pool.begin().await?;
        let (used,): (bool,) = sqlx::query_as(
            "SELECT COALESCE(bool_or(
                    p.gallery ? $2
                 OR COALESCE(p.detail_draft->'gallery' ? $2, false)
                 OR jsonb_path_exists(p.detail_blocks, '$[*] ? (@.key == $k)', jsonb_build_object('k', $2::text))
                 OR COALESCE(jsonb_path_exists(p.detail_draft->'blocks', '$[*] ? (@.key == $k)', jsonb_build_object('k', $2::text)), false)
             ), false)
             FROM (SELECT * FROM products WHERE id = $1 FOR UPDATE) p",
        )
        .bind(product_id)
        .bind(&key)
        .fetch_one(&mut *tx)
        .await?;
        if !used {
            if let Err(e) = ctx.ext.storage.delete(&key).await {
                tracing::warn!(key = %key, error = %e, "붙지 않은 상품 이미지 삭제 실패 (다음에 다시)");
                continue;
            }
            deleted += 1;
        }
        sqlx::query("DELETE FROM product_uploads WHERE key = $1")
            .bind(&key)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
    }
    Ok(deleted)
}
