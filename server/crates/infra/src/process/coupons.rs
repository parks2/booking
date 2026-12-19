//! 쿠폰 발급 (outbox `coupon.issue`, BR-21~23·25d, 시퀀스 S1 뒷부분)
use super::{notifications, Ctx, PResult, ProcessError};
use crate::outbox;
use chrono::Utc;
use domain::outbox::Topic;
use integrations::voucher::IssueRequest;
use uuid::Uuid;

#[derive(sqlx::FromRow)]
struct IssueRow {
    status: String,
    source: String,
    vendor_code: Option<String>,
    goods_code: Option<String>,
    valid_days: i32,
    order_id: Uuid,
    purpose: String,
    cost_price: Option<i64>,
}

/// 벤더 거래 ID (BR-21): 쿠폰 ID에서 만든다 → 재시도해도 같은 값
pub fn vendor_tr_id(coupon_id: Uuid) -> String {
    format!("C{}", coupon_id.simple())
}

pub async fn issue(ctx: &Ctx, coupon_id: Uuid) -> PResult<()> {
    let row: Option<IssueRow> = sqlx::query_as(
        "SELECT c.status, c.source, v.code AS vendor_code, p.vendor_goods_code AS goods_code, p.valid_days,
                oi.order_id, o.purpose, p.cost_price
         FROM coupons c JOIN products p ON p.id = c.product_id LEFT JOIN vendors v ON v.id = p.vendor_id
         JOIN order_items oi ON oi.id = c.order_item_id JOIN orders o ON o.id = oi.order_id
         WHERE c.id = $1",
    )
    .bind(coupon_id)
    .fetch_optional(&ctx.pool)
    .await?;
    let Some(row) = row else { return Ok(()) };
    if row.status != "issuing" {
        return Ok(()); // 이미 처리됨 (재실행)
    }

    // ① 번호 확보 (트랜잭션 밖에서 외부 호출)
    let (code, valid_until, tr_id) = if row.source == "vendor" {
        let vcode = row.vendor_code.as_deref().unwrap_or_default();
        let vendor = ctx.ext.vendor(vcode).ok_or_else(|| {
            ProcessError::External(integrations::IntegrationError::permanent(
                "registry",
                "NO_ADAPTER",
                format!("벤더 어댑터 없음: {vcode}"),
            ))
        })?;
        let tr_id = vendor_tr_id(coupon_id);
        let issued = vendor
            .issue(&IssueRequest {
                tr_id: tr_id.clone(),
                goods_code: row.goods_code.clone().unwrap_or_default(),
            })
            .await?;
        (issued.code, issued.valid_until, Some(tr_id))
    } else {
        (
            String::new(),
            domain::time::valid_until(Utc::now(), row.valid_days),
            None,
        )
    };

    // ② 저장 + 문자 적재 (한 트랜잭션). 직접 번호는 겹치면 다시 뽑는다 (UNIQUE issuer_key, code_hash)
    for _ in 0..5 {
        let code = if row.source == "vendor" {
            code.clone()
        } else {
            domain::code::direct_coupon_code(&mut rand::thread_rng())
        };
        let mut tx = ctx.pool.begin().await?;
        let r = sqlx::query(
            "UPDATE coupons SET status = 'active', code_enc = $2, code_hash = $3, vendor_tr_id = $4, valid_until = $5, issued_at = now()
             WHERE id = $1 AND status = 'issuing'",
        )
        .bind(coupon_id)
        .bind(ctx.crypto.encrypt_str(&code))
        .bind(ctx.crypto.hash(&code))
        .bind(&tr_id)
        .bind(valid_until)
        .execute(&mut *tx)
        .await;
        match r {
            Ok(done) if done.rows_affected() == 0 => return Ok(()),
            Ok(_) => {}
            Err(sqlx::Error::Database(e)) if e.is_unique_violation() && row.source == "direct" => {
                continue
            }
            Err(e) => return Err(e.into()),
        }
        sqlx::query(
            "INSERT INTO coupon_events (coupon_id, from_status, to_status, actor_type, reason) VALUES ($1, 'issuing', 'active', 'system', 'issued')",
        )
        .bind(coupon_id)
        .execute(&mut *tx)
        .await?;
        // 벤더 매입 대금 (BR-08·93): 발급 시점 원가. 벤더 정산 대사의 기준
        if let (true, Some(cost)) = (row.source == "vendor", row.cost_price) {
            sqlx::query(
                "INSERT INTO ledger_entries (coupon_id, order_id, entry_type, amount, memo) VALUES ($1, $2, 'vendor_cost', $3, '벤더 쿠폰 매입')",
            )
            .bind(coupon_id)
            .bind(row.order_id)
            .bind(-cost)
            .execute(&mut *tx)
            .await?;
        }
        notifications::enqueue_coupon_arrival(&mut tx, ctx, coupon_id, &row.purpose).await?;
        if row.purpose == "gift" {
            notifications::enqueue_order_notice(&mut tx, ctx, row.order_id, "M-03", 1).await?;
        }
        tx.commit().await?;
        return Ok(());
    }
    Err(ProcessError::Other(anyhow::anyhow!(
        "쿠폰번호 생성 충돌이 계속돼요"
    )))
}

/// `coupon.issue` dead (BR-22): issue_failed → 환불 생성 → PG 부분취소 적재
pub async fn on_issue_dead(ctx: &Ctx, coupon_id: Uuid, last_error: &str) -> PResult<()> {
    let mut tx = ctx.pool.begin().await?;
    let row: Option<(i64, Uuid)> = sqlx::query_as(
        "SELECT c.paid_amount, oi.order_id FROM coupons c JOIN order_items oi ON oi.id = c.order_item_id
         WHERE c.id = $1 AND c.status = 'issuing' FOR UPDATE OF c",
    )
    .bind(coupon_id)
    .fetch_optional(&mut *tx)
    .await?;
    let Some((amount, order_id)) = row else {
        return Ok(());
    };
    sqlx::query("UPDATE coupons SET status = 'issue_failed' WHERE id = $1")
        .bind(coupon_id)
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        "INSERT INTO coupon_events (coupon_id, from_status, to_status, actor_type, reason, data)
         VALUES ($1, 'issuing', 'issue_failed', 'system', 'issue_retries_exhausted', jsonb_build_object('error', left($2, 200)))",
    )
    .bind(coupon_id)
    .bind(last_error)
    .execute(&mut *tx)
    .await?;
    let refund_id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO refunds (id, coupon_id, order_id, kind, method, requester_type, base_amount, refund_rate_bps, refund_amount,
                              vendor_cancel, status, pg_idempotency_key)
         VALUES ($1, $2, $3, 'issue_failed', 'pg_cancel', 'system', $4, 10000, $4, 'not_required', 'approved', $5)",
    )
    .bind(refund_id)
    .bind(coupon_id)
    .bind(order_id)
    .bind(amount)
    .bind(format!("R{}", refund_id.simple()))
    .execute(&mut *tx)
    .await?;
    outbox::enqueue(
        &mut *tx,
        Topic::PaymentCancel,
        refund_id,
        serde_json::json!({ "refundId": refund_id }),
    )
    .await?;
    tx.commit().await?;
    tracing::error!(%coupon_id, "쿠폰 발급 실패 → 자동 환불 적재");
    Ok(())
}

/// 벤더 취소 성공 → 매입 대금 회수 (`vendor_recovery`). 발급 때 남긴 원가만큼, 한 번만
pub async fn record_vendor_recovery(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    refund_id: Uuid,
) -> PResult<()> {
    sqlx::query(
        "INSERT INTO ledger_entries (coupon_id, order_id, entry_type, amount, refund_id, memo)
         SELECT l.coupon_id, l.order_id, 'vendor_recovery', -sum(l.amount), r.id, '벤더 쿠폰 취소 회수'
         FROM refunds r JOIN ledger_entries l ON l.coupon_id = r.coupon_id AND l.entry_type = 'vendor_cost'
         WHERE r.id = $1
           AND NOT EXISTS (SELECT 1 FROM ledger_entries x WHERE x.coupon_id = r.coupon_id AND x.entry_type = 'vendor_recovery')
         GROUP BY l.coupon_id, l.order_id, r.id",
    )
    .bind(refund_id)
    .execute(&mut **tx)
    .await?;
    Ok(())
}
