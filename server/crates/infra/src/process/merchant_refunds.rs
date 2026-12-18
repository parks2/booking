//! 가맹점 사용 불가 일괄 환불 (BR-43a, R-18, F-807).
//! 가맹점 폐업 등으로 쿠폰을 쓸 수 없으면, 운영자가 가맹점 단위로 한 번에 **100%** 환불한다.
//! - 대상: 그 가맹점 상품의 `active` 쿠폰. 사용·만료·환불 진행 중인 쿠폰은 건드리지 않는다
//! - 미리 본 장수(`expectedCount`)와 실제가 다르면 거절한다(그사이 사용·환불된 쿠폰이 있으면 다시 확인)
//! - 신청하면 가맹점을 `suspended`, 판매 중인 상품을 `paused`로 바꿔 더 팔리지 않게 한다
//! - 쿠폰마다 refunds(kind=merchant_unavailable, pg_cancel)를 만들고 기존 환불 체인을 그대로 탄다:
//!   벤더 쿠폰은 벤더 취소가 먼저(R-03), 실패하면 needs_review → 환불 화면에서 판단
//! - 완료되면 구매자에게 M-08-merchant, 선물 받은 분에게 M-11-merchant
use super::admin_auth::{audit, AdminUser, Role};
use super::admin_orders::check_reason;
use super::{Ctx, PResult, ProcessError};
use crate::outbox;
use chrono::{DateTime, Utc};
use domain::outbox::Topic;
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

const READERS: &[Role] = &[Role::Ops, Role::Cs, Role::Viewer, Role::Finance];
const REQUESTERS: &[Role] = &[Role::Ops, Role::Finance];

fn not_found() -> ProcessError {
    ProcessError::rule(404, "NOT_FOUND", "가맹점을 찾을 수 없어요")
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MerchantSummary {
    pub id: Uuid,
    pub name: String,
    pub business_no: String,
    pub address: String,
    /// active · suspended · terminated
    pub status: String,
    pub product_count: i64,
    /// 사용 가능한(active) 쿠폰 수
    pub active_coupons: i64,
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MerchantRefundProduct {
    pub id: Uuid,
    pub name: String,
    /// vendor · direct
    pub source: String,
    /// draft · on_sale · paused · ended
    pub status: String,
    pub active_coupons: i64,
    pub amount: i64,
    /// 이미 환불이 진행 중이라 이번에 빠지는 쿠폰
    pub refund_pending: i64,
}

/// 일괄 환불 묶음과 진행 상황
#[derive(Debug, Clone, Serialize, sqlx::FromRow, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct RefundBatch {
    pub id: Uuid,
    pub reason: String,
    pub requested_by: String,
    pub created_at: DateTime<Utc>,
    pub coupon_count: i32,
    pub total_amount: i64,
    pub completed: i64,
    pub completed_amount: i64,
    /// 벤더 취소·카드 취소 진행 중
    pub in_progress: i64,
    pub needs_review: i64,
    /// 벤더가 사용됨으로 응답했거나 운영자가 거절
    pub rejected: i64,
}

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MerchantRefundPreview {
    pub merchant: MerchantSummary,
    pub products: Vec<MerchantRefundProduct>,
    /// 이번에 환불할 쿠폰 수와 금액 (100%)
    pub coupon_count: i64,
    pub total_amount: i64,
    /// 그중 벤더 취소가 먼저 필요한 쿠폰
    pub vendor_coupons: i64,
    pub batches: Vec<RefundBatch>,
}

#[derive(Debug, Clone, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct RefundAllInput {
    /// 사유 (2~200자, 감사 로그)
    pub reason: String,
    /// 미리보기에서 본 장수. 다르면 409 COUNT_CHANGED
    pub expected_count: i64,
}

const SUMMARY: &str = "SELECT m.id, m.name, m.business_no, m.address, m.status,
        (SELECT count(*) FROM products p WHERE p.merchant_id = m.id) AS product_count,
        (SELECT count(*) FROM coupons c JOIN products p ON p.id = c.product_id
          WHERE p.merchant_id = m.id AND c.status = 'active') AS active_coupons
   FROM merchants m";

/// 가맹점 목록 (이름·사업자번호 검색)
pub async fn list(ctx: &Ctx, admin: &AdminUser, q: Option<&str>) -> PResult<Vec<MerchantSummary>> {
    admin.require(READERS)?;
    let q = q.map(str::trim).filter(|s| !s.is_empty());
    Ok(sqlx::query_as(&format!(
        "{SUMMARY} WHERE ($1::text IS NULL OR m.name ILIKE '%' || $1 || '%' OR m.business_no LIKE '%' || $1 || '%')
         ORDER BY m.status = 'active' DESC, m.name LIMIT 200"
    ))
    .bind(q)
    .fetch_all(&ctx.pool)
    .await?)
}

async fn summary(ctx: &Ctx, id: Uuid) -> PResult<MerchantSummary> {
    sqlx::query_as(&format!("{SUMMARY} WHERE m.id = $1"))
        .bind(id)
        .fetch_optional(&ctx.pool)
        .await?
        .ok_or_else(not_found)
}

async fn batches(ctx: &Ctx, merchant_id: Uuid) -> PResult<Vec<RefundBatch>> {
    Ok(sqlx::query_as(
        "SELECT b.id, b.reason, a.email AS requested_by, b.created_at, b.coupon_count, b.total_amount,
                count(*) FILTER (WHERE r.status = 'completed') AS completed,
                COALESCE(sum(r.refund_amount) FILTER (WHERE r.status = 'completed'), 0)::bigint AS completed_amount,
                count(*) FILTER (WHERE r.status IN ('requested','vendor_cancelling','approved','processing')) AS in_progress,
                count(*) FILTER (WHERE r.status = 'needs_review') AS needs_review,
                count(*) FILTER (WHERE r.status = 'rejected') AS rejected
         FROM refund_batches b JOIN admin_users a ON a.id = b.requested_by LEFT JOIN refunds r ON r.batch_id = b.id
         WHERE b.merchant_id = $1 GROUP BY b.id, a.email ORDER BY b.created_at DESC",
    )
    .bind(merchant_id)
    .fetch_all(&ctx.pool)
    .await?)
}

/// 일괄 환불 미리보기: 상품별 대상 장수·금액, 지난 묶음의 진행 상황
pub async fn preview(
    ctx: &Ctx,
    admin: &AdminUser,
    merchant_id: Uuid,
) -> PResult<MerchantRefundPreview> {
    admin.require(READERS)?;
    let merchant = summary(ctx, merchant_id).await?;
    let products: Vec<MerchantRefundProduct> = sqlx::query_as(
        "SELECT p.id, p.name, p.source, p.status,
                count(c.id) FILTER (WHERE c.status = 'active') AS active_coupons,
                COALESCE(sum(c.paid_amount) FILTER (WHERE c.status = 'active'), 0)::bigint AS amount,
                count(c.id) FILTER (WHERE c.status = 'refund_pending') AS refund_pending
         FROM products p LEFT JOIN coupons c ON c.product_id = p.id
         WHERE p.merchant_id = $1 GROUP BY p.id ORDER BY p.name",
    )
    .bind(merchant_id)
    .fetch_all(&ctx.pool)
    .await?;
    let coupon_count = products.iter().map(|p| p.active_coupons).sum();
    let total_amount = products.iter().map(|p| p.amount).sum();
    let vendor_coupons = products
        .iter()
        .filter(|p| p.source == "vendor")
        .map(|p| p.active_coupons)
        .sum();
    Ok(MerchantRefundPreview {
        merchant,
        products,
        coupon_count,
        total_amount,
        vendor_coupons,
        batches: batches(ctx, merchant_id).await?,
    })
}

/// 일괄 환불 신청 (ops·finance). 한 트랜잭션: 가맹점 정지·상품 판매 중지·쿠폰별 환불 생성·outbox 적재
pub async fn refund_all(
    ctx: &Ctx,
    admin: &AdminUser,
    merchant_id: Uuid,
    input: &RefundAllInput,
) -> PResult<RefundBatch> {
    admin.require(REQUESTERS)?;
    let reason = check_reason(&input.reason)?;
    let mut tx = ctx.pool.begin().await?;
    let (status,): (String,) =
        sqlx::query_as("SELECT status FROM merchants WHERE id = $1 FOR UPDATE")
            .bind(merchant_id)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or_else(not_found)?;
    let coupons: Vec<(Uuid, Uuid, i64, String)> = sqlx::query_as(
        "SELECT c.id, oi.order_id, c.paid_amount, c.source FROM coupons c
         JOIN products p ON p.id = c.product_id JOIN order_items oi ON oi.id = c.order_item_id
         WHERE p.merchant_id = $1 AND c.status = 'active' ORDER BY c.id FOR UPDATE OF c",
    )
    .bind(merchant_id)
    .fetch_all(&mut *tx)
    .await?;
    if coupons.is_empty() {
        return Err(ProcessError::rule(
            409,
            "NOTHING_TO_REFUND",
            "환불할 사용 가능 쿠폰이 없어요",
        ));
    }
    if coupons.len() as i64 != input.expected_count {
        return Err(ProcessError::rule(
            409,
            "COUNT_CHANGED",
            format!(
                "그사이 대상이 바뀌었어요 ({}장 → {}장). 다시 확인해 주세요",
                input.expected_count,
                coupons.len()
            ),
        ));
    }
    if status == "active" {
        sqlx::query("UPDATE merchants SET status = 'suspended' WHERE id = $1")
            .bind(merchant_id)
            .execute(&mut *tx)
            .await?;
    }
    let paused: Vec<(Uuid,)> = sqlx::query_as(
        "UPDATE products SET status = 'paused' WHERE merchant_id = $1 AND status = 'on_sale' RETURNING id",
    )
    .bind(merchant_id)
    .fetch_all(&mut *tx)
    .await?;
    let total: i64 = coupons.iter().map(|c| c.2).sum();
    let batch_id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO refund_batches (id, merchant_id, reason, requested_by, coupon_count, total_amount) VALUES ($1, $2, $3, $4, $5, $6)",
    )
    .bind(batch_id)
    .bind(merchant_id)
    .bind(&reason)
    .bind(admin.id)
    .bind(coupons.len() as i32)
    .bind(total)
    .execute(&mut *tx)
    .await?;
    for (coupon_id, order_id, amount, source) in &coupons {
        let vendor = source == "vendor";
        sqlx::query("UPDATE coupons SET status = 'refund_pending' WHERE id = $1")
            .bind(coupon_id)
            .execute(&mut *tx)
            .await?;
        sqlx::query(
            "INSERT INTO coupon_events (coupon_id, from_status, to_status, actor_type, actor_id, reason, data)
             VALUES ($1, 'active', 'refund_pending', 'admin', $2, 'merchant_unavailable', $3)",
        )
        .bind(coupon_id)
        .bind(admin.id)
        .bind(json!({ "batchId": batch_id }))
        .execute(&mut *tx)
        .await?;
        let refund_id = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO refunds (id, coupon_id, order_id, kind, method, requester_type, base_amount, refund_rate_bps,
                                  refund_amount, vendor_cancel, status, pg_idempotency_key, approved_by, approved_at, batch_id)
             VALUES ($1, $2, $3, 'merchant_unavailable', 'pg_cancel', 'admin', $4, 10000, $4, $5, $6, $7, $8, now(), $9)",
        )
        .bind(refund_id)
        .bind(coupon_id)
        .bind(order_id)
        .bind(amount)
        .bind(if vendor { "pending" } else { "not_required" })
        .bind(if vendor { "vendor_cancelling" } else { "approved" })
        .bind(format!("R{}", refund_id.simple()))
        .bind(admin.id)
        .bind(batch_id)
        .execute(&mut *tx)
        .await?;
        outbox::enqueue(
            &mut *tx,
            if vendor {
                Topic::VendorCancel
            } else {
                Topic::PaymentCancel
            },
            refund_id,
            json!({ "refundId": refund_id }),
        )
        .await?;
    }
    tx.commit().await?;
    audit(
        ctx,
        admin.id,
        "refund.merchant_all",
        "merchant",
        &merchant_id.to_string(),
        json!({
            "batchId": batch_id, "reason": reason, "couponCount": coupons.len(), "totalAmount": total,
            "merchantSuspended": status == "active", "pausedProducts": paused.len(),
        }),
    )
    .await?;
    batches(ctx, merchant_id)
        .await?
        .into_iter()
        .find(|b| b.id == batch_id)
        .ok_or_else(not_found)
}
