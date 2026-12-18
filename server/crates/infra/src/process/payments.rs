//! 결제 승인과 복구 (BR-03·07·08·20, 시퀀스 S1·S9)
use super::{bookings, Ctx, PResult, ProcessError};
use crate::outbox;
use chrono::Utc;
use domain::coupon::CouponStatus;
use domain::outbox::Topic;
use integrations::payment::{ConfirmRequest, PaymentResult, PaymentStatus};
use integrations::ErrorKind;
use sqlx::{Postgres, Transaction};
use uuid::Uuid;

/// `payments.provider` 값. mock은 토스 대역이라 같은 값을 쓰고, 원문(`raw_response`)에 mock 표시가 남는다
const PROVIDER_COLUMN: &str = "tosspayments";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfirmOutcome {
    Paid {
        order_no: String,
    },
    /// PG 응답을 못 받았다 → 클라이언트는 주문 조회로 폴링, 서버는 `recover_payment`가 마무리 (202)
    Confirming {
        order_no: String,
    },
}

#[derive(sqlx::FromRow)]
struct OrderLock {
    id: Uuid,
    total: i64,
    status: String,
    expired: bool,
    buyer_phone_hash: Vec<u8>,
}

async fn lock_order(
    tx: &mut Transaction<'_, Postgres>,
    order_no: &str,
) -> PResult<Option<OrderLock>> {
    Ok(sqlx::query_as(
        "SELECT id, total, status, payment_due_at < now() AS expired, buyer_phone_hash FROM orders WHERE order_no = $1 FOR UPDATE",
    )
    .bind(order_no)
    .fetch_optional(&mut **tx)
    .await?)
}

/// POST /payments/toss/confirm
pub async fn confirm(
    ctx: &Ctx,
    phone_hash: &[u8],
    payment_key: &str,
    order_no: &str,
    amount: i64,
) -> PResult<ConfirmOutcome> {
    // ① 검증 후 confirming 먼저 커밋 (BR-07)
    let mut tx = ctx.pool.begin().await?;
    let order = lock_order(&mut tx, order_no)
        .await?
        .filter(|o| o.buyer_phone_hash == phone_hash)
        .ok_or_else(|| ProcessError::rule(404, "NOT_FOUND", "주문을 찾을 수 없어요"))?;
    let existing: Option<(String, Option<String>)> =
        sqlx::query_as("SELECT status, payment_key FROM payments WHERE order_id = $1")
            .bind(order.id)
            .fetch_optional(&mut *tx)
            .await?;
    match (
        order.status.as_str(),
        existing.as_ref().map(|(s, _)| s.as_str()),
    ) {
        ("paid" | "partially_refunded" | "refunded", _) => {
            return Ok(ConfirmOutcome::Paid {
                order_no: order_no.into(),
            });
        }
        ("pending_payment", Some("confirming")) => {
            // 같은 주문 재시도: 같은 결제 키여야 한다
            if existing.as_ref().and_then(|(_, k)| k.as_deref()) != Some(payment_key) {
                return Err(ProcessError::rule(
                    409,
                    "INVALID_STATE",
                    "이미 다른 결제가 진행 중이에요",
                ));
            }
        }
        ("pending_payment", None) => {
            if order.expired {
                return Err(ProcessError::rule(
                    409,
                    "ORDER_EXPIRED",
                    "결제 시간이 지났어요. 다시 주문해 주세요",
                ));
            }
            if amount != order.total {
                return Err(ProcessError::rule(
                    409,
                    "AMOUNT_MISMATCH",
                    "결제 금액이 주문 금액과 달라요",
                ));
            }
            sqlx::query(
                "INSERT INTO payments (id, order_id, provider, payment_key, amount, status) VALUES ($1, $2, $3, $4, $5, 'confirming')",
            )
            .bind(Uuid::now_v7())
            .bind(order.id)
            .bind(PROVIDER_COLUMN)
            .bind(payment_key)
            .bind(order.total)
            .execute(&mut *tx)
            .await?;
        }
        ("expired", _) => {
            return Err(ProcessError::rule(
                409,
                "ORDER_EXPIRED",
                "결제 시간이 지났어요. 다시 주문해 주세요",
            ))
        }
        _ => {
            return Err(ProcessError::rule(
                409,
                "INVALID_STATE",
                "결제할 수 없는 주문이에요",
            ))
        }
    }
    tx.commit().await?;

    // ② PG 승인 (주문번호를 멱등키로)
    let req = ConfirmRequest {
        payment_key: payment_key.into(),
        order_no: order_no.into(),
        amount: order.total,
        idempotency_key: order_no.into(),
    };
    match ctx.ext.payments.confirm(&req).await {
        Ok(r) if r.status == PaymentStatus::Done && r.total_amount == order.total => {
            finalize_paid(ctx, order_no, &r).await?;
            Ok(ConfirmOutcome::Paid {
                order_no: order_no.into(),
            })
        }
        Ok(r) => {
            mark_failed(ctx, order_no, &format!("PG 상태 {:?}", r.status)).await?;
            Err(ProcessError::rule(
                402,
                "PAYMENT_FAILED",
                "결제가 완료되지 않았어요",
            ))
        }
        Err(e) if e.kind == ErrorKind::Permanent => {
            mark_failed(ctx, order_no, &e.code).await?;
            Err(ProcessError::rule(
                402,
                "PAYMENT_FAILED",
                if e.message.is_empty() {
                    "결제에 실패했어요".into()
                } else {
                    e.message
                },
            ))
        }
        Err(e) => {
            tracing::warn!(order_no, error = %e, "결제 승인 응답 없음 → 복구 대기");
            Ok(ConfirmOutcome::Confirming {
                order_no: order_no.into(),
            })
        }
    }
}

/// 승인 확정: 결제·주문·쿠폰·원장·outbox를 한 트랜잭션으로 (BR-20). 이미 처리됐으면 아무것도 안 한다
pub async fn finalize_paid(ctx: &Ctx, order_no: &str, r: &PaymentResult) -> PResult<bool> {
    let mut tx = ctx.pool.begin().await?;
    let Some(order) = lock_order(&mut tx, order_no).await? else {
        return Ok(false);
    };
    let updated = sqlx::query(
        "UPDATE payments SET status = 'approved', payment_key = $2, method = $3, approved_at = $4, raw_response = $5
         WHERE order_id = $1 AND status = 'confirming'",
    )
    .bind(order.id)
    .bind(&r.payment_key)
    .bind(&r.method)
    .bind(r.approved_at.unwrap_or_else(Utc::now))
    .bind(&r.raw)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if updated == 0 {
        return Ok(false);
    }
    sqlx::query("UPDATE orders SET status = 'paid', paid_at = now() WHERE id = $1")
        .bind(order.id)
        .execute(&mut *tx)
        .await?;

    // 예약: booking 상태 + outbox booking.create (BR-83). 쿠폰에는 나머지 금액을 배분한다 (BR-89)
    let booking_total = bookings::booking_total(&mut tx, order.id).await?;
    let booked = bookings::on_paid(&mut tx, order.id).await?;

    // 쿠폰 행: 선물은 받는 분마다 1장, 나에게는 수량만큼 구매자에게
    let item: Option<(Uuid, Uuid, i64, i32, String, Option<String>, String, i32)> = sqlx::query_as(
        "SELECT oi.id, oi.product_id, oi.unit_price, oi.quantity, p.source, v.code, p.delivery_mode, oi.valid_days
         FROM order_items oi JOIN products p ON p.id = oi.product_id LEFT JOIN vendors v ON v.id = p.vendor_id
         WHERE oi.order_id = $1 AND oi.item_type = 'coupon'",
    )
    .bind(order.id)
    .fetch_optional(&mut *tx)
    .await?;
    let Some(item) = item else {
        tx.commit().await?;
        tracing::info!(order_no, bookings = booked, "결제 확정");
        return Ok(true);
    };
    let (item_id, product_id, unit_price, quantity, source, vendor_code, delivery_mode, valid_days) =
        item;
    let recipients: Vec<(Uuid,)> =
        sqlx::query_as("SELECT id FROM order_recipients WHERE order_id = $1 ORDER BY id")
            .bind(order.id)
            .fetch_all(&mut *tx)
            .await?;
    let targets: Vec<Uuid> = if recipients.len() as i32 == quantity {
        recipients.iter().map(|(id,)| *id).collect()
    } else {
        vec![recipients[0].0; quantity as usize]
    };
    let paid = domain::money::allocate(
        order.total - booking_total,
        &vec![unit_price; targets.len()],
    );
    let issuer_key = match (&*source, vendor_code) {
        ("vendor", Some(code)) => format!("vendor:{code}"),
        _ => "direct".to_string(),
    };
    // 임시 유효기간 (벤더 발급 시 벤더 값으로 바꾼다, R-14)
    let valid_until = domain::time::valid_until(Utc::now(), valid_days);
    for (recipient_id, amount) in targets.iter().zip(paid) {
        let coupon_id = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO coupons (id, order_item_id, recipient_id, product_id, source, issuer_key, paid_amount, status, valid_until, delivery_mode)
             VALUES ($1, $2, $3, $4, $5, $6, $7, 'issuing', $8, $9)",
        )
        .bind(coupon_id)
        .bind(item_id)
        .bind(recipient_id)
        .bind(product_id)
        .bind(&source)
        .bind(&issuer_key)
        .bind(amount)
        .bind(valid_until)
        .bind(&delivery_mode)
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "INSERT INTO coupon_events (coupon_id, from_status, to_status, actor_type, reason) VALUES ($1, NULL, $2, 'system', 'payment_approved')",
        )
        .bind(coupon_id)
        .bind(CouponStatus::Issuing.as_str())
        .execute(&mut *tx)
        .await?;
        sqlx::query("INSERT INTO ledger_entries (coupon_id, order_id, entry_type, amount) VALUES ($1, $2, 'sale', $3)")
            .bind(coupon_id)
            .bind(order.id)
            .bind(amount)
            .execute(&mut *tx)
            .await?;
        outbox::enqueue(
            &mut *tx,
            Topic::CouponIssue,
            coupon_id,
            serde_json::json!({ "couponId": coupon_id }),
        )
        .await?;
    }
    tx.commit().await?;
    tracing::info!(
        order_no,
        coupons = targets.len(),
        bookings = booked,
        "결제 확정"
    );
    Ok(true)
}

/// 승인 실패: 결제·주문 실패, 직접 상품 재고 복원
pub async fn mark_failed(ctx: &Ctx, order_no: &str, reason: &str) -> PResult<()> {
    let mut tx = ctx.pool.begin().await?;
    let Some(order) = lock_order(&mut tx, order_no).await? else {
        return Ok(());
    };
    if order.status != "pending_payment" {
        return Ok(());
    }
    sqlx::query("UPDATE payments SET status = 'failed', raw_response = jsonb_build_object('reason', $2::text) WHERE order_id = $1 AND status = 'confirming'")
        .bind(order.id)
        .bind(reason)
        .execute(&mut *tx)
        .await?;
    sqlx::query("UPDATE orders SET status = 'payment_failed' WHERE id = $1")
        .bind(order.id)
        .execute(&mut *tx)
        .await?;
    restore_stock(&mut tx, order.id).await?;
    tx.commit().await?;
    Ok(())
}

async fn restore_stock(tx: &mut Transaction<'_, Postgres>, order_id: Uuid) -> PResult<()> {
    bookings::expire_unpaid(tx, order_id).await?;
    sqlx::query(
        "UPDATE products p SET stock = p.stock + oi.quantity
         FROM order_items oi WHERE oi.order_id = $1 AND oi.product_id = p.id AND p.source = 'direct'",
    )
    .bind(order_id)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

#[derive(Debug, PartialEq, Eq)]
pub enum Recovery {
    Paid,
    Failed,
    /// PG 조회 실패 → 다음 주기에 다시
    Unresolved,
    NothingToDo,
}

/// BR-07 `recover_payment(orderNo)`: confirming 결제를 PG 조회로 맞춘다
pub async fn recover_payment(ctx: &Ctx, order_no: &str) -> PResult<Recovery> {
    let row: Option<(i64, String)> = sqlx::query_as(
        "SELECT o.total, p.status FROM orders o JOIN payments p ON p.order_id = o.id WHERE o.order_no = $1",
    )
    .bind(order_no)
    .fetch_optional(&ctx.pool)
    .await?;
    let Some((total, status)) = row else {
        return Ok(Recovery::NothingToDo);
    };
    if status != "confirming" {
        return Ok(Recovery::NothingToDo);
    }
    match ctx.ext.payments.find_by_order(order_no).await {
        Ok(Some(r)) if r.status == PaymentStatus::Done && r.total_amount == total => {
            finalize_paid(ctx, order_no, &r).await?;
            Ok(Recovery::Paid)
        }
        Ok(Some(r)) if r.status == PaymentStatus::Done => {
            // 금액이 다른 승인 — 자동 처리하지 않는다
            tracing::error!(
                order_no,
                pg_amount = r.total_amount,
                total,
                "결제 금액 불일치: 운영자 확인 필요"
            );
            Ok(Recovery::Unresolved)
        }
        Ok(_) => {
            mark_failed(ctx, order_no, "not_approved").await?;
            Ok(Recovery::Failed)
        }
        Err(e) => {
            tracing::warn!(order_no, error = %e, "결제 조회 실패 — 다음 주기에 재시도");
            Ok(Recovery::Unresolved)
        }
    }
}

/// 스케줄 `payments.recover` (1분): 1분 넘게 confirming인 결제
pub async fn recover_stale(ctx: &Ctx) -> PResult<usize> {
    let rows: Vec<(String,)> = sqlx::query_as(
        "SELECT o.order_no FROM payments p JOIN orders o ON o.id = p.order_id
         WHERE p.status = 'confirming' AND p.created_at < now() - interval '1 minute' ORDER BY p.created_at LIMIT 100",
    )
    .fetch_all(&ctx.pool)
    .await?;
    for (no,) in &rows {
        if let Err(e) = recover_payment(ctx, no).await {
            tracing::error!(order_no = %no, error = %e, "복구 실패");
        }
    }
    Ok(rows.len())
}

/// 스케줄 `orders.expire_pending` (1분): 결제 기한이 지난 주문. 결제가 시작된 주문은 **PG 조회 후에만** 만료한다
pub async fn expire_pending(ctx: &Ctx) -> PResult<usize> {
    let rows: Vec<(String, bool)> = sqlx::query_as(
        "SELECT o.order_no, p.id IS NOT NULL FROM orders o LEFT JOIN payments p ON p.order_id = o.id
         WHERE o.status = 'pending_payment' AND o.payment_due_at < now() ORDER BY o.payment_due_at LIMIT 200",
    )
    .fetch_all(&ctx.pool)
    .await?;
    let mut expired = 0;
    for (no, has_payment) in rows {
        if has_payment {
            recover_payment(ctx, &no).await?;
            continue;
        }
        let mut tx = ctx.pool.begin().await?;
        let Some(order) = lock_order(&mut tx, &no).await? else {
            continue;
        };
        if order.status == "pending_payment" && order.expired {
            sqlx::query("UPDATE orders SET status = 'expired' WHERE id = $1")
                .bind(order.id)
                .execute(&mut *tx)
                .await?;
            restore_stock(&mut tx, order.id).await?;
            expired += 1;
        }
        tx.commit().await?;
    }
    Ok(expired)
}
