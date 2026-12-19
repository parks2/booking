//! 환불 (R-03): 7일 청약철회 접수(BR-40) → 벤더 취소(outbox `vendor.cancel`) → PG 부분취소(outbox `payment.cancel`)
//! → 원장·결제·주문·쿠폰 반영 → 구매자 안내. 순서는 바꾸지 않는다: 벤더 취소가 성공해야 돈이 나간다.
use super::{notifications, Ctx, PResult, ProcessError};
use crate::outbox;
use domain::outbox::Topic;
use integrations::payment::CancelRequest;
use integrations::voucher::CancelOutcome;
use serde::Serialize;
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct WithdrawAccepted {
    pub refund_id: Uuid,
    pub refund_amount: i64,
    /// requested (벤더 취소 중이거나 환불 대기)
    pub status: &'static str,
}

#[derive(sqlx::FromRow)]
struct WithdrawRow {
    status: String,
    source: String,
    paid_amount: i64,
    delivered_at: Option<chrono::DateTime<chrono::Utc>>,
    issued_at: Option<chrono::DateTime<chrono::Utc>>,
    order_id: uuid::Uuid,
    order_no: String,
    buyer_phone_hash: Vec<u8>,
}

/// POST /orders/{orderNo}/coupons/{couponId}/withdraw — 구매자만, 쿠폰 1장 전액 (BR-40)
pub async fn withdraw(
    ctx: &Ctx,
    order_no: &str,
    coupon_id: Uuid,
    buyer_phone_hash: &[u8],
) -> PResult<WithdrawAccepted> {
    let not_found = || ProcessError::rule(404, "NOT_FOUND", "쿠폰을 찾을 수 없어요");
    let mut tx = ctx.pool.begin().await?;
    let c: WithdrawRow = sqlx::query_as(
        "SELECT c.status, c.source, c.paid_amount, c.delivered_at, c.issued_at, o.id AS order_id, o.order_no, o.buyer_phone_hash
         FROM coupons c JOIN order_items oi ON oi.id = c.order_item_id JOIN orders o ON o.id = oi.order_id
         WHERE c.id = $1 FOR UPDATE OF c",
    )
    .bind(coupon_id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(not_found)?;
    if c.order_no != order_no || c.buyer_phone_hash != buyer_phone_hash {
        return Err(not_found());
    }
    if c.status != "active" {
        return Err(ProcessError::rule(
            409,
            "NOT_WITHDRAWABLE",
            "사용했거나 취소할 수 없는 쿠폰이에요",
        ));
    }
    let base = c
        .delivered_at
        .or(c.issued_at)
        .ok_or_else(|| ProcessError::rule(409, "NOT_WITHDRAWABLE", "아직 발급 중인 쿠폰이에요"))?;
    let now = chrono::Utc::now();
    if !domain::coupon::withdrawal_open(base, now) {
        return Err(ProcessError::rule(
            409,
            "WITHDRAWAL_EXPIRED",
            "받은 날로부터 7일이 지나 청약철회할 수 없어요",
        ));
    }
    sqlx::query("UPDATE coupons SET status = 'refund_pending' WHERE id = $1")
        .bind(coupon_id)
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        "INSERT INTO coupon_events (coupon_id, from_status, to_status, actor_type, reason) VALUES ($1, 'active', 'refund_pending', 'buyer', 'withdrawal_7d')",
    )
    .bind(coupon_id)
    .execute(&mut *tx)
    .await?;
    let vendor = c.source == "vendor";
    let refund_id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO refunds (id, coupon_id, order_id, kind, method, requester_type, requester_phone_hash, base_amount, refund_rate_bps,
                              refund_amount, vendor_cancel, status, pg_idempotency_key, due_at)
         VALUES ($1, $2, $3, 'withdrawal_7d', 'pg_cancel', 'buyer', $4, $5, 10000, $5, $6, $7, $8, $9)",
    )
    .bind(refund_id)
    .bind(coupon_id)
    .bind(c.order_id)
    .bind(buyer_phone_hash)
    .bind(c.paid_amount)
    .bind(if vendor { "pending" } else { "not_required" })
    .bind(if vendor { "vendor_cancelling" } else { "approved" })
    .bind(format!("R{}", refund_id.simple()))
    .bind(domain::coupon::add_business_days(now, 3))
    .execute(&mut *tx)
    .await
    .map_err(|e| match e {
        sqlx::Error::Database(d) if d.is_unique_violation() => {
            ProcessError::rule(409, "REFUND_IN_PROGRESS", "이미 환불이 진행 중이에요")
        }
        other => other.into(),
    })?;
    let topic = if vendor {
        Topic::VendorCancel
    } else {
        Topic::PaymentCancel
    };
    outbox::enqueue(
        &mut *tx,
        topic,
        refund_id,
        serde_json::json!({ "refundId": refund_id }),
    )
    .await?;
    tx.commit().await?;
    Ok(WithdrawAccepted {
        refund_id,
        refund_amount: c.paid_amount,
        status: "requested",
    })
}

/// outbox `vendor.cancel`: 벤더 PIN 취소. 성공 → PG 취소 적재, "이미 사용됨" → 철회 거절·쿠폰 used (BR-40·25f)
pub async fn vendor_cancel(ctx: &Ctx, refund_id: Uuid) -> PResult<()> {
    let row: Option<(String, Uuid, Option<String>, Option<String>)> = sqlx::query_as(
        "SELECT r.status, c.id, c.vendor_tr_id, v.code
         FROM refunds r JOIN coupons c ON c.id = r.coupon_id JOIN products p ON p.id = c.product_id LEFT JOIN vendors v ON v.id = p.vendor_id
         WHERE r.id = $1",
    )
    .bind(refund_id)
    .fetch_optional(&ctx.pool)
    .await?;
    let Some((status, coupon_id, tr_id, code)) = row else {
        return Ok(());
    };
    if status != "vendor_cancelling" {
        return Ok(());
    }
    let code = code.unwrap_or_default();
    let vendor = ctx.ext.vendor(&code).ok_or_else(|| {
        ProcessError::External(integrations::IntegrationError::permanent(
            "registry",
            "NO_ADAPTER",
            format!("벤더 어댑터 없음: {code}"),
        ))
    })?;
    let tr_id = tr_id.ok_or_else(|| ProcessError::Other(anyhow::anyhow!("벤더 거래 ID 없음")))?;
    let outcome = vendor.cancel(&tr_id).await?;
    let mut tx = ctx.pool.begin().await?;
    match outcome {
        CancelOutcome::Cancelled => {
            let n = sqlx::query("UPDATE refunds SET vendor_cancel = 'succeeded', status = 'approved' WHERE id = $1 AND status = 'vendor_cancelling'")
                .bind(refund_id)
                .execute(&mut *tx)
                .await?
                .rows_affected();
            if n == 1 {
                super::coupons::record_vendor_recovery(&mut tx, refund_id).await?;
                outbox::enqueue(
                    &mut *tx,
                    Topic::PaymentCancel,
                    refund_id,
                    serde_json::json!({ "refundId": refund_id }),
                )
                .await?;
            }
        }
        CancelOutcome::AlreadyUsed => {
            sqlx::query(
                "UPDATE refunds SET vendor_cancel = 'failed_used', status = 'rejected', reject_reason = '벤더 사용 확인' WHERE id = $1 AND status = 'vendor_cancelling'",
            )
            .bind(refund_id)
            .execute(&mut *tx)
            .await?;
            let n = sqlx::query("UPDATE coupons SET status = 'used', used_at = COALESCE(used_at, now()) WHERE id = $1 AND status = 'refund_pending'")
                .bind(coupon_id)
                .execute(&mut *tx)
                .await?
                .rows_affected();
            if n == 1 {
                sqlx::query(
                    "INSERT INTO coupon_events (coupon_id, from_status, to_status, actor_type, reason) VALUES ($1, 'refund_pending', 'used', 'vendor', 'vendor_reports_used')",
                )
                .bind(coupon_id)
                .execute(&mut *tx)
                .await?;
            }
            tracing::warn!(%refund_id, "벤더가 사용됨으로 응답 → 청약철회 거절");
        }
    }
    tx.commit().await?;
    Ok(())
}

/// `vendor.cancel` dead: 벤더 취소가 기술적으로 실패 → 사람이 판단 (BR-40)
pub async fn on_vendor_cancel_dead(ctx: &Ctx, refund_id: Uuid, last_error: &str) -> PResult<()> {
    sqlx::query("UPDATE refunds SET vendor_cancel = 'failed_error', status = 'needs_review' WHERE id = $1 AND status = 'vendor_cancelling'")
        .bind(refund_id)
        .execute(&ctx.pool)
        .await?;
    tracing::error!(%refund_id, error = last_error, alert = "ops", "벤더 취소 실패: 운영자 확인 필요");
    Ok(())
}

#[derive(sqlx::FromRow)]
struct RefundRow {
    status: String,
    kind: String,
    order_id: Uuid,
    coupon_id: Option<Uuid>,
    booking_id: Option<Uuid>,
    refund_amount: i64,
    pg_idempotency_key: Option<String>,
    payment_key: Option<String>,
}

fn reason(kind: &str) -> &'static str {
    match kind {
        "issue_failed" => "쿠폰 발급 실패 자동 환불",
        "withdrawal_7d" => "청약철회",
        "booking_failed" => "예약 실패 자동 환불",
        "booking_cancel" => "예약 취소",
        "supplier_cancel" => "공급사 사정 취소",
        "merchant_unavailable" => "사용처 사정으로 사용 불가",
        _ => "환불",
    }
}

pub async fn pg_cancel(ctx: &Ctx, refund_id: Uuid) -> PResult<()> {
    let row: Option<RefundRow> = sqlx::query_as(
        "SELECT r.status, r.kind, r.order_id, r.coupon_id, r.booking_id, r.refund_amount, r.pg_idempotency_key, p.payment_key
         FROM refunds r JOIN payments p ON p.order_id = r.order_id WHERE r.id = $1 AND r.method = 'pg_cancel'",
    )
    .bind(refund_id)
    .fetch_optional(&ctx.pool)
    .await?;
    let Some(r) = row else { return Ok(()) };
    if !matches!(r.status.as_str(), "approved" | "processing") {
        return Ok(());
    }
    sqlx::query("UPDATE refunds SET status = 'processing' WHERE id = $1 AND status = 'approved'")
        .bind(refund_id)
        .execute(&ctx.pool)
        .await?;

    let payment_key = r
        .payment_key
        .clone()
        .ok_or_else(|| ProcessError::Other(anyhow::anyhow!("결제 키 없음")))?;
    let res = ctx
        .ext
        .payments
        .cancel(&CancelRequest {
            payment_key,
            amount: r.refund_amount,
            reason: reason(&r.kind).into(),
            idempotency_key: r
                .pg_idempotency_key
                .clone()
                .unwrap_or_else(|| format!("R{}", refund_id.simple())),
        })
        .await?;

    let mut tx = ctx.pool.begin().await?;
    let done = sqlx::query(
        "UPDATE refunds SET status = 'completed', completed_at = now(), pg_transaction_key = $2 WHERE id = $1 AND status = 'processing'",
    )
    .bind(refund_id)
    .bind(&res.transaction_key)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if done == 0 {
        return Ok(());
    }
    sqlx::query(
        "UPDATE payments SET cancelled_amount = cancelled_amount + $2,
                status = CASE WHEN cancelled_amount + $2 >= amount THEN 'cancelled' ELSE 'partially_cancelled' END
         WHERE order_id = $1",
    )
    .bind(r.order_id)
    .bind(r.refund_amount)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "UPDATE orders SET refunded_total = refunded_total + $2,
                status = CASE WHEN refunded_total + $2 >= total THEN 'refunded' ELSE 'partially_refunded' END
         WHERE id = $1",
    )
    .bind(r.order_id)
    .bind(r.refund_amount)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "INSERT INTO ledger_entries (coupon_id, booking_id, order_id, entry_type, amount, refund_id) VALUES ($1, $2, $3, 'pg_cancel', $4, $5)",
    )
    .bind(r.coupon_id)
    .bind(r.booking_id)
    .bind(r.order_id)
    .bind(-r.refund_amount)
    .bind(refund_id)
    .execute(&mut *tx)
    .await?;
    // 쿠폰 환불이면 쿠폰을 최종 상태로 (발급 실패 환불은 쿠폰이 이미 issue_failed)
    if let Some(coupon_id) = r.coupon_id {
        let n = sqlx::query(
            "UPDATE coupons SET status = 'cancelled' WHERE id = $1 AND status = 'refund_pending'",
        )
        .bind(coupon_id)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        if n == 1 {
            sqlx::query(
                "INSERT INTO coupon_events (coupon_id, from_status, to_status, actor_type, reason) VALUES ($1, 'refund_pending', 'cancelled', 'system', 'refund_completed')",
            )
            .bind(coupon_id)
            .execute(&mut *tx)
            .await?;
        }
    }
    notifications::enqueue_refund_notice(&mut tx, ctx, refund_id).await?;
    tx.commit().await?;
    Ok(())
}

/// `payment.cancel` dead: 돈이 안 나간 상태 → 운영자 확인 + 긴급 경보
pub async fn on_cancel_dead(ctx: &Ctx, refund_id: Uuid, last_error: &str) -> PResult<()> {
    sqlx::query("UPDATE refunds SET status = 'needs_review' WHERE id = $1 AND status IN ('approved', 'processing')")
        .bind(refund_id)
        .execute(&ctx.pool)
        .await?;
    tracing::error!(%refund_id, error = last_error, alert = "urgent", "PG 환불 실패: 운영자 확인 필요");
    Ok(())
}
