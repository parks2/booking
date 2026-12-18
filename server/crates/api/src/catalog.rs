//! 전시 API (05-api §2.2)
use crate::{error::ApiError, AppState};
use axum::{
    extract::{Path, Query, State},
    Json,
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use infra::catalog::{self as repo, ProductCardRow, ProductDetailRow, ProductQuery};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Category {
    pub code: String,
    pub name: String,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ProductCard {
    pub id: Uuid,
    /// exchange = 교환권(벤더), voucher = 이용권(직접 계약)
    pub kind: String,
    pub brand: String,
    pub name: String,
    pub summary: Option<String>,
    pub list_price: i64,
    pub sale_price: i64,
    /// 정가 대비 할인율(%). 할인이 없으면 0
    pub discount_percent: i32,
    /// 공개 주소(CDN). `sample://…`는 개발용 — 클라이언트가 회색 슬롯으로 그린다
    pub image_url: Option<String>,
    pub category_code: String,
    pub region_name: Option<String>,
}

impl From<ProductCardRow> for ProductCard {
    fn from(r: ProductCardRow) -> Self {
        ProductCard {
            discount_percent: domain::money::discount_percent(r.list_price, r.sale_price),
            id: r.id,
            kind: r.kind,
            brand: r.brand,
            name: r.name,
            summary: r.summary,
            list_price: r.list_price,
            sale_price: r.sale_price,
            image_url: r.image_url,
            category_code: r.category_code,
            region_name: r.region_name,
        }
    }
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Merchant {
    pub name: String,
    pub address: String,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ProductDetail {
    #[serde(flatten)]
    pub card: ProductCard,
    pub description: String,
    pub usage_guide: String,
    pub notices: String,
    pub refund_policy: String,
    /// 구매일로부터 유효 일수
    pub valid_days: i32,
    pub max_per_order: i32,
    /// 직접 계약 상품 재고가 없으면 true
    pub sold_out: bool,
    /// 추가 이미지 공개 주소
    #[schema(value_type = Vec<String>)]
    pub gallery: serde_json::Value,
    /// 상세 블록 (순서대로). 이미지는 `url`·`alt`
    #[schema(value_type = Vec<infra::process::product_detail::DetailBlockView>)]
    pub detail_blocks: serde_json::Value,
    /// 상품정보제공 고시
    #[schema(value_type = Option<Object>)]
    pub disclosure: Option<serde_json::Value>,
    /// 직접 계약 이용권의 사용처
    pub merchant: Option<Merchant>,
}

impl From<ProductDetailRow> for ProductDetail {
    fn from(r: ProductDetailRow) -> Self {
        let merchant = match (r.merchant_name, r.merchant_address) {
            (Some(name), Some(address)) => Some(Merchant { name, address }),
            _ => None,
        };
        ProductDetail {
            card: ProductCard {
                discount_percent: domain::money::discount_percent(r.list_price, r.sale_price),
                id: r.id,
                kind: r.kind,
                brand: r.brand,
                name: r.name,
                summary: r.summary,
                list_price: r.list_price,
                sale_price: r.sale_price,
                image_url: r.image_url,
                category_code: r.category_code,
                region_name: r.region_name,
            },
            description: r.description,
            usage_guide: r.usage_guide,
            notices: r.notices,
            refund_policy: r.refund_policy,
            valid_days: r.valid_days,
            max_per_order: r.max_per_order.unwrap_or(domain::order::MAX_SELF_QUANTITY),
            sold_out: r.source == "direct" && r.stock.unwrap_or(0) <= 0,
            gallery: r.gallery,
            detail_blocks: r.detail_blocks,
            disclosure: r.disclosure,
            merchant,
        }
    }
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ProductPage {
    pub items: Vec<ProductCard>,
    pub next_cursor: Option<String>,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Curation {
    pub code: String,
    pub title: String,
    pub items: Vec<ProductCard>,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Home {
    pub categories: Vec<Category>,
    pub curations: Vec<Curation>,
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct ProductListParams {
    pub category: Option<String>,
    pub region: Option<String>,
    pub q: Option<String>,
    pub cursor: Option<String>,
    /// 1~50, 기본 20
    pub limit: Option<i64>,
}

const HOME_CURATION_SIZE: i64 = 10;

/// 저장소 키 → 공개 주소 (객체 저장소·CDN)
fn card(s: &AppState, r: ProductCardRow) -> ProductCard {
    let mut c: ProductCard = r.into();
    c.image_url = infra::process::media::display_url(&s.ctx, c.image_url);
    c
}

fn detail(s: &AppState, r: ProductDetailRow) -> ProductDetail {
    let mut d: ProductDetail = r.into();
    d.card.image_url = infra::process::media::display_url(&s.ctx, d.card.image_url);
    d.gallery = infra::process::media::display_gallery(&s.ctx, &d.gallery);
    // 상세 블록의 이미지 키 → url
    if let Some(blocks) = d.detail_blocks.as_array_mut() {
        for b in blocks {
            if let Some(key) = b.get("key").and_then(|k| k.as_str()).map(str::to_string) {
                b["url"] = infra::process::media::display_url(&s.ctx, Some(key)).into();
            }
        }
    }
    d
}

#[utoipa::path(get, path = "/api/v1/home", tag = "catalog", responses((status = 200, body = Home)))]
pub async fn home(State(s): State<AppState>) -> Result<Json<Home>, ApiError> {
    let categories = repo::categories(&s.pool).await?;
    let mut curations = Vec::new();
    for c in repo::active_curations(&s.pool).await? {
        let items = repo::curation_products(&s.pool, c.id, HOME_CURATION_SIZE).await?;
        if !items.is_empty() {
            curations.push(Curation {
                code: c.code,
                title: c.title,
                items: items.into_iter().map(|r| card(&s, r)).collect(),
            });
        }
    }
    Ok(Json(Home {
        categories: categories
            .into_iter()
            .map(|c| Category {
                code: c.code,
                name: c.name,
            })
            .collect(),
        curations,
    }))
}

#[utoipa::path(get, path = "/api/v1/categories", tag = "catalog", responses((status = 200, body = Vec<Category>)))]
pub async fn categories(State(s): State<AppState>) -> Result<Json<Vec<Category>>, ApiError> {
    let rows = repo::categories(&s.pool).await?;
    Ok(Json(
        rows.into_iter()
            .map(|c| Category {
                code: c.code,
                name: c.name,
            })
            .collect(),
    ))
}

#[utoipa::path(get, path = "/api/v1/curations/{code}", tag = "catalog",
    params(("code" = String, Path)),
    responses((status = 200, body = Curation), (status = 404, body = crate::error::Problem)))]
pub async fn curation(
    State(s): State<AppState>,
    Path(code): Path<String>,
) -> Result<Json<Curation>, ApiError> {
    let c = repo::curation_by_code(&s.pool, &code)
        .await?
        .ok_or(ApiError::NotFound)?;
    let items = repo::curation_products(&s.pool, c.id, 50).await?;
    Ok(Json(Curation {
        code: c.code,
        title: c.title,
        items: items.into_iter().map(|r| card(&s, r)).collect(),
    }))
}

#[utoipa::path(get, path = "/api/v1/products", tag = "catalog", params(ProductListParams),
    responses((status = 200, body = ProductPage), (status = 400, body = crate::error::Problem)))]
pub async fn list_products(
    State(s): State<AppState>,
    Query(p): Query<ProductListParams>,
) -> Result<Json<ProductPage>, ApiError> {
    let after = p.cursor.as_deref().map(decode_cursor).transpose()?;
    let blank = |v: Option<String>| v.filter(|s| !s.trim().is_empty());
    let q = ProductQuery {
        category: blank(p.category),
        region: blank(p.region),
        q: blank(p.q).map(|s| s.trim().to_string()),
        after,
        limit: p.limit.unwrap_or(20),
    };
    let (rows, next) = repo::list_products(&s.pool, &q).await?;
    Ok(Json(ProductPage {
        items: rows.into_iter().map(|r| card(&s, r)).collect(),
        next_cursor: next.map(|id| URL_SAFE_NO_PAD.encode(id.as_bytes())),
    }))
}

#[utoipa::path(get, path = "/api/v1/products/{id}", tag = "catalog",
    params(("id" = Uuid, Path)),
    responses((status = 200, body = ProductDetail), (status = 404, body = crate::error::Problem)))]
pub async fn product(
    State(s): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<ProductDetail>, ApiError> {
    // 잘못된 id도 404로 답한다(상품 존재 여부를 형식 오류와 구분해 노출하지 않음)
    let id = Uuid::parse_str(&id).map_err(|_| ApiError::NotFound)?;
    let row = repo::product(&s.pool, id)
        .await?
        .ok_or(ApiError::NotFound)?;
    Ok(Json(detail(&s, row)))
}

fn decode_cursor(c: &str) -> Result<Uuid, ApiError> {
    URL_SAFE_NO_PAD
        .decode(c)
        .ok()
        .and_then(|b| Uuid::from_slice(&b).ok())
        .ok_or_else(|| ApiError::BadRequest("INVALID_CURSOR", "cursor 값이 올바르지 않아요".into()))
}
