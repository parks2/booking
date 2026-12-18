//! 운영 어드민 상품 조회 (F-813 일부): 목록·상세. 이미지는 공개 주소로 내보낸다
use super::media::{display_gallery, display_url};
use super::{Ctx, PResult, ProcessError};
use serde::Serialize;
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AdminProduct {
    pub id: Uuid,
    /// vendor · direct
    pub source: String,
    pub brand: String,
    pub name: String,
    /// draft · on_sale · paused · ended …
    pub status: String,
    /// link · mms_image · text_code
    pub delivery_mode: String,
    pub image_url: Option<String>,
    /// MMS 합성용 업체 이미지 (공개 주소)
    pub mms_image_url: Option<String>,
    pub mms_template_id: Option<Uuid>,
    pub mms_template_name: Option<String>,
    pub mms_display_name: Option<String>,
    pub mms_usage_place: Option<String>,
    #[schema(value_type = Vec<String>)]
    pub gallery: serde_json::Value,
}

#[derive(sqlx::FromRow)]
struct Row {
    id: Uuid,
    source: String,
    brand: String,
    name: String,
    status: String,
    delivery_mode: String,
    image_url: Option<String>,
    mms_image_key: Option<String>,
    mms_template_id: Option<Uuid>,
    mms_template_name: Option<String>,
    mms_display_name: Option<String>,
    mms_usage_place: Option<String>,
    gallery: serde_json::Value,
}

const SELECT: &str = "SELECT p.id, p.source, p.brand, p.name, p.status, p.delivery_mode, p.image_url, p.mms_image_key,
        p.mms_template_id, t.name AS mms_template_name, p.mms_display_name, p.mms_usage_place, p.gallery
 FROM products p LEFT JOIN mms_image_templates t ON t.id = p.mms_template_id";

fn to_view(ctx: &Ctx, r: Row) -> AdminProduct {
    AdminProduct {
        gallery: display_gallery(ctx, &r.gallery),
        image_url: display_url(ctx, r.image_url),
        mms_image_url: display_url(ctx, r.mms_image_key),
        id: r.id,
        source: r.source,
        brand: r.brand,
        name: r.name,
        status: r.status,
        delivery_mode: r.delivery_mode,
        mms_template_id: r.mms_template_id,
        mms_template_name: r.mms_template_name,
        mms_display_name: r.mms_display_name,
        mms_usage_place: r.mms_usage_place,
    }
}

/// 검색어(브랜드·상품명)·발송 방식으로 거른다. 200개까지
pub async fn list(
    ctx: &Ctx,
    q: Option<&str>,
    delivery_mode: Option<&str>,
) -> PResult<Vec<AdminProduct>> {
    let like = q.map(|s| {
        format!(
            "%{}%",
            s.trim()
                .replace('\\', "\\\\")
                .replace('%', "\\%")
                .replace('_', "\\_")
        )
    });
    let rows: Vec<Row> = sqlx::query_as(&format!(
        "{SELECT} WHERE ($1::text IS NULL OR p.name ILIKE $1 OR p.brand ILIKE $1)
           AND ($2::text IS NULL OR p.delivery_mode = $2)
         ORDER BY p.updated_at DESC, p.id LIMIT 200"
    ))
    .bind(like)
    .bind(delivery_mode)
    .fetch_all(&ctx.pool)
    .await?;
    Ok(rows.into_iter().map(|r| to_view(ctx, r)).collect())
}

pub async fn get(ctx: &Ctx, id: Uuid) -> PResult<AdminProduct> {
    let row: Option<Row> = sqlx::query_as(&format!("{SELECT} WHERE p.id = $1"))
        .bind(id)
        .fetch_optional(&ctx.pool)
        .await?;
    row.map(|r| to_view(ctx, r))
        .ok_or_else(|| ProcessError::rule(404, "NOT_FOUND", "상품을 찾을 수 없어요"))
}
