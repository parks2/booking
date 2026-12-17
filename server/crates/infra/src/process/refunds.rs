//! 환불 실행 (outbox `payment.cancel`, R-03): PG 부분취소 → 원장·결제·주문 반영 → 구매자 안내(M-08)
use super::{notifications, Ctx, PResult, ProcessError};
use integrations::payment::CancelRequest;
use uuid::Uuid;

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
