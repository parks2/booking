//! 운영 어드민 상품 조회 (F-813 일부): 목록·상세. 이미지는 공개 주소로 내보낸다
use super::media::display_url;
use super::paging::{counted, Counted, Page, PageParams};
use super::{Ctx, PResult, ProcessError};
use chrono::{DateTime, Utc};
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
    /// 추가 이미지 (순서대로). 저장할 때는 `key`를 넘긴다
    pub gallery: Vec<ImageRef>,
    /// 상세 블록: `{type:"image", key, alt, url}` · `{type:"text", text}` · `{type:"notice", title?, text}`
    #[schema(value_type = Vec<super::product_detail::DetailBlockView>)]
    pub detail_blocks: serde_json::Value,
    /// 현재 발송 설정으로 테스트 발송을 마친 시각 (판매 시작 조건)
    pub delivery_tested_at: Option<DateTime<Utc>>,
    /// 상세 모바일 미리보기를 확인한 시각 (판매 시작 조건). 판매 전 상품을 고치면 지워진다
    pub detail_reviewed_at: Option<DateTime<Utc>>,
    /// 확인한 운영자 이메일
    pub detail_reviewed_by: Option<String>,
    /// 고객 화면 상세를 마지막으로 바꾼 운영자 이메일
    pub detail_edited_by: Option<String>,
    /// 판매 중 상품에서 고쳐 확인을 기다리는 상세 (없으면 null)
    pub detail_draft: Option<DetailDraft>,
}

/// 확인을 기다리는 상세 초안
#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DetailDraft {
    pub gallery: Vec<ImageRef>,
    #[schema(value_type = Vec<super::product_detail::DetailBlockView>)]
    pub detail_blocks: serde_json::Value,
    /// 고친 운영자 이메일
    pub saved_by: Option<String>,
    /// 저장 시각. 확인·반려할 때 그대로 보낸다
    pub saved_at: DateTime<Utc>,
    pub rejected_reason: Option<String>,
    pub rejected_by: Option<String>,
}

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
pub struct ImageRef {
    pub key: String,
    pub url: String,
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
    detail_blocks: serde_json::Value,
    delivery_tested_at: Option<DateTime<Utc>>,
    detail_reviewed_at: Option<DateTime<Utc>>,
    reviewed_by: Option<String>,
    edited_by: Option<String>,
    detail_draft: Option<serde_json::Value>,
    detail_draft_at: Option<DateTime<Utc>>,
    draft_by: Option<String>,
    detail_rejected_reason: Option<String>,
    rejected_by: Option<String>,
}

const SELECT: &str = "SELECT p.id, p.source, p.brand, p.name, p.status, p.delivery_mode, p.image_url, p.mms_image_key,
        p.mms_template_id, t.name AS mms_template_name, p.mms_display_name, p.mms_usage_place, p.gallery,
        p.detail_blocks, p.delivery_tested_at, p.detail_reviewed_at, rv.email AS reviewed_by, ed.email AS edited_by,
        p.detail_draft, p.detail_draft_at, dr.email AS draft_by, p.detail_rejected_reason, rj.email AS rejected_by
 FROM products p LEFT JOIN mms_image_templates t ON t.id = p.mms_template_id
 LEFT JOIN admin_users rv ON rv.id = p.detail_reviewed_by
 LEFT JOIN admin_users ed ON ed.id = p.detail_edited_by
 LEFT JOIN admin_users dr ON dr.id = p.detail_draft_by
 LEFT JOIN admin_users rj ON rj.id = p.detail_rejected_by";

fn image_refs(ctx: &Ctx, gallery: &serde_json::Value) -> Vec<ImageRef> {
    gallery
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str())
        .map(|k| ImageRef {
            key: k.to_string(),
            url: display_url(ctx, Some(k.to_string())).unwrap_or_default(),
        })
        .collect()
}

/// 상세 블록 이미지에 공개 주소(`url`)를 붙인다
fn with_urls(ctx: &Ctx, mut blocks: serde_json::Value) -> serde_json::Value {
    for b in blocks.as_array_mut().into_iter().flatten() {
        if let Some(k) = b.get("key").and_then(|k| k.as_str()).map(str::to_string) {
            b["url"] = display_url(ctx, Some(k)).unwrap_or_default().into();
        }
    }
    blocks
}

fn to_view(ctx: &Ctx, r: Row) -> AdminProduct {
    let gallery = image_refs(ctx, &r.gallery);
    let detail_blocks = with_urls(ctx, r.detail_blocks);
    let detail_draft = match (r.detail_draft, r.detail_draft_at) {
        (Some(d), Some(at)) => Some(DetailDraft {
            gallery: image_refs(ctx, &d["gallery"]),
            detail_blocks: with_urls(ctx, d["blocks"].clone()),
            saved_by: r.draft_by,
            saved_at: at,
            rejected_reason: r.detail_rejected_reason,
            rejected_by: r.rejected_by,
        }),
        _ => None,
    };
    AdminProduct {
        detail_reviewed_at: r.detail_reviewed_at,
        detail_reviewed_by: r.reviewed_by,
        detail_edited_by: r.edited_by,
        detail_draft,
        gallery,
        detail_blocks,
        delivery_tested_at: r.delivery_tested_at,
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

/// 검색어(브랜드·상품명)·발송 방식으로 거른다. 최근 고친 순, 쪽 나눔
pub async fn list(
    ctx: &Ctx,
    q: Option<&str>,
    delivery_mode: Option<&str>,
    page: &PageParams,
) -> PResult<Page<AdminProduct>> {
    let like = q.map(|s| {
        format!(
            "%{}%",
            s.trim()
                .replace('\\', "\\\\")
                .replace('%', "\\%")
                .replace('_', "\\_")
        )
    });
    let rows: Vec<Counted<Row>> = sqlx::query_as(&format!(
        "{} WHERE ($1::text IS NULL OR p.name ILIKE $1 OR p.brand ILIKE $1)
           AND ($2::text IS NULL OR p.delivery_mode = $2)
         ORDER BY p.updated_at DESC, p.id LIMIT $3 OFFSET $4",
        counted(SELECT, "FROM products p")
    ))
    .bind(like)
    .bind(delivery_mode)
    .bind(page.size())
    .bind(page.offset())
    .fetch_all(&ctx.pool)
    .await?;
    Ok(page.wrap(rows, |r| to_view(ctx, r)))
}

pub async fn get(ctx: &Ctx, id: Uuid) -> PResult<AdminProduct> {
    let row: Option<Row> = sqlx::query_as(&format!("{SELECT} WHERE p.id = $1"))
        .bind(id)
        .fetch_optional(&ctx.pool)
        .await?;
    row.map(|r| to_view(ctx, r))
        .ok_or_else(|| ProcessError::rule(404, "NOT_FOUND", "상품을 찾을 수 없어요"))
}
