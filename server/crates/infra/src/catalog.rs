//! 전시 조회 (05-api §2.2). 판매 중이고 판매 기간 안인 상품만 보인다.
use serde::Serialize;
use sqlx::{FromRow, PgPool};
use uuid::Uuid;

/// 쇼핑몰에 보여도 되는 상품 조건 (BR-76 판매 시작 조건은 DB CHECK가 보장)
const VISIBLE: &str = "p.status = 'on_sale'
    AND (p.sale_starts_at IS NULL OR p.sale_starts_at <= now())
    AND (p.sale_ends_at IS NULL OR p.sale_ends_at > now())";

#[derive(Debug, Clone, FromRow, Serialize)]
pub struct CategoryRow {
    pub id: Uuid,
    pub code: String,
    pub name: String,
}

#[derive(Debug, Clone, FromRow)]
pub struct ProductCardRow {
    pub id: Uuid,
    pub kind: String,
    pub brand: String,
    pub name: String,
    pub summary: Option<String>,
    pub list_price: i64,
    pub sale_price: i64,
    pub image_url: Option<String>,
    pub category_code: String,
    pub region_name: Option<String>,
}

#[derive(Debug, Clone, FromRow)]
pub struct ProductDetailRow {
    pub id: Uuid,
    pub source: String,
    pub kind: String,
    pub brand: String,
    pub name: String,
    pub summary: Option<String>,
    pub description: String,
    pub usage_guide: String,
    pub notices: String,
    pub refund_policy: String,
    pub list_price: i64,
    pub sale_price: i64,
    pub valid_days: i32,
    pub stock: Option<i32>,
    pub max_per_order: Option<i32>,
    pub image_url: Option<String>,
    pub gallery: serde_json::Value,
    pub detail_blocks: serde_json::Value,
    pub disclosure: Option<serde_json::Value>,
    pub category_code: String,
    pub region_name: Option<String>,
    pub merchant_name: Option<String>,
    pub merchant_address: Option<String>,
}

#[derive(Debug, Clone, FromRow)]
pub struct CurationRow {
    pub id: Uuid,
    pub code: String,
    pub title: String,
}

#[derive(Debug, Clone, Default)]
pub struct ProductQuery {
    pub category: Option<String>,
    pub region: Option<String>,
    pub q: Option<String>,
    /// 마지막으로 받은 상품 id (UUIDv7이라 시간순 정렬과 같다)
    pub after: Option<Uuid>,
    pub limit: i64,
}

const CARD_COLUMNS: &str =
    "p.id, p.kind, p.brand, p.name, p.summary, p.list_price, p.sale_price, p.image_url,
    c.code AS category_code, r.name AS region_name";

pub async fn categories(pool: &PgPool) -> sqlx::Result<Vec<CategoryRow>> {
    sqlx::query_as("SELECT id, code, name FROM categories ORDER BY sort_order, name")
        .fetch_all(pool)
        .await
}

/// `limit + 1`개를 읽어 다음 페이지 여부를 판단한다.
pub async fn list_products(
    pool: &PgPool,
    q: &ProductQuery,
) -> sqlx::Result<(Vec<ProductCardRow>, Option<Uuid>)> {
    let limit = q.limit.clamp(1, 50);
    let sql = format!(
        "SELECT {CARD_COLUMNS}
         FROM products p
         JOIN categories c ON c.id = p.category_id
         LEFT JOIN regions r ON r.id = p.region_id
         WHERE {VISIBLE}
           AND ($1::text IS NULL OR c.code = $1)
           AND ($2::text IS NULL OR r.code = $2)
           AND ($3::text IS NULL OR p.name ILIKE '%' || $3 || '%' OR p.brand ILIKE '%' || $3 || '%')
           AND ($4::uuid IS NULL OR p.id < $4)
         ORDER BY p.id DESC
         LIMIT $5"
    );
    let mut rows: Vec<ProductCardRow> = sqlx::query_as(&sql)
        .bind(&q.category)
        .bind(&q.region)
        .bind(q.q.as_deref().map(escape_like))
        .bind(q.after)
        .bind(limit + 1)
        .fetch_all(pool)
        .await?;
    let next = if rows.len() as i64 > limit {
        rows.truncate(limit as usize);
        rows.last().map(|r| r.id)
    } else {
        None
    };
    Ok((rows, next))
}

pub async fn product(pool: &PgPool, id: Uuid) -> sqlx::Result<Option<ProductDetailRow>> {
    let sql = format!(
        "SELECT p.id, p.source, p.kind, p.brand, p.name, p.summary, p.description, p.usage_guide, p.notices,
                p.refund_policy, p.list_price, p.sale_price, p.valid_days, p.stock, p.max_per_order, p.image_url,
                p.gallery, p.detail_blocks, p.disclosure,
                c.code AS category_code, r.name AS region_name,
                m.name AS merchant_name, m.address AS merchant_address
         FROM products p
         JOIN categories c ON c.id = p.category_id
         LEFT JOIN regions r ON r.id = p.region_id
         LEFT JOIN merchants m ON m.id = p.merchant_id
         WHERE p.id = $1 AND {VISIBLE}"
    );
    sqlx::query_as(&sql).bind(id).fetch_optional(pool).await
}

pub async fn active_curations(pool: &PgPool) -> sqlx::Result<Vec<CurationRow>> {
    sqlx::query_as(
        "SELECT id, code, title FROM curations
         WHERE active AND (visible_from IS NULL OR visible_from <= now())
           AND (visible_until IS NULL OR visible_until > now())
         ORDER BY sort_order, title",
    )
    .fetch_all(pool)
    .await
}

pub async fn curation_by_code(pool: &PgPool, code: &str) -> sqlx::Result<Option<CurationRow>> {
    sqlx::query_as(
        "SELECT id, code, title FROM curations
         WHERE code = $1 AND active AND (visible_from IS NULL OR visible_from <= now())
           AND (visible_until IS NULL OR visible_until > now())",
    )
    .bind(code)
    .fetch_optional(pool)
    .await
}

pub async fn curation_products(
    pool: &PgPool,
    curation_id: Uuid,
    limit: i64,
) -> sqlx::Result<Vec<ProductCardRow>> {
    let sql = format!(
        "SELECT {CARD_COLUMNS}
         FROM curation_items ci
         JOIN products p ON p.id = ci.product_id
         JOIN categories c ON c.id = p.category_id
         LEFT JOIN regions r ON r.id = p.region_id
         WHERE ci.curation_id = $1 AND {VISIBLE}
         ORDER BY ci.sort_order, p.id
         LIMIT $2"
    );
    sqlx::query_as(&sql)
        .bind(curation_id)
        .bind(limit)
        .fetch_all(pool)
        .await
}

fn escape_like(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_")
}
