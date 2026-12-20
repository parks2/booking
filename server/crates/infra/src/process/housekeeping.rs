//! 보존 기간 정리 (04-data-model.md §4). 매일 새벽 worker가 돈다.
//! 거래 기록·원장·감사 로그(5년·2년)는 여기서 지우지 않는다(2인 승인 별도 절차).
//! 큰 삭제가 잠금을 오래 잡지 않게 한 번에 `BATCH`행씩 나눠 지운다.
use super::PResult;
use serde::Serialize;
use sqlx::PgPool;

const BATCH: i64 = 5_000;
/// 끝난 outbox 작업은 장애 조사용으로 14일 둔다 (dead는 남긴다)
pub const OUTBOX_DONE_DAYS: i64 = 14;
/// OTP: 하루 한도 계산(번호별 1일, IP별 KST 하루)이 끝난 뒤 → 25시간
pub const OTP_HOURS: i64 = 25;
/// 인증 문자 차단 기록은 현황 화면(최근)과 조사용으로 30일
pub const OTP_BLOCK_DAYS: i64 = 30;
/// PG·공급사 웹훅 원문 1년
pub const WEBHOOK_DAYS: i64 = 365;

#[derive(Debug, Default, Serialize, PartialEq, Eq)]
pub struct Cleaned {
    pub idempotency_keys: u64,
    pub phone_verifications: u64,
    pub otp_send_blocks: u64,
    pub outbox_done: u64,
    pub payment_webhook_events: u64,
    pub supplier_webhook_events: u64,
}

/// `select_ids`가 고른 행을 다 지울 때까지 나눠 지운다
async fn delete_batched(pool: &PgPool, table: &str, select_ids: &str) -> PResult<u64> {
    let sql = format!("DELETE FROM {table} WHERE ctid IN ({select_ids} LIMIT {BATCH})");
    let mut total = 0;
    loop {
        let n = sqlx::query(&sql).execute(pool).await?.rows_affected();
        total += n;
        if n < BATCH as u64 {
            return Ok(total);
        }
    }
}

pub async fn run(pool: &PgPool) -> PResult<Cleaned> {
    let mut c = Cleaned {
        idempotency_keys: delete_batched(
            pool,
            "idempotency_keys",
            "SELECT ctid FROM idempotency_keys WHERE expires_at < now()",
        )
        .await?,
        ..Default::default()
    };
    // 확인을 끝내지 못한 알림 번호가 옛 인증을 가리키면 끊는다 (인증은 3분이면 만료)
    sqlx::query(&format!(
        "UPDATE partner_contacts SET verification_id = NULL
         WHERE verification_id IN (SELECT id FROM phone_verifications WHERE created_at < now() - interval '{OTP_HOURS} hours')"
    ))
    .execute(pool)
    .await?;
    c.phone_verifications = delete_batched(
        pool,
        "phone_verifications",
        &format!("SELECT ctid FROM phone_verifications WHERE created_at < now() - interval '{OTP_HOURS} hours'"),
    )
    .await?;
    c.otp_send_blocks = delete_batched(
        pool,
        "otp_send_blocks",
        &format!("SELECT ctid FROM otp_send_blocks WHERE created_at < now() - interval '{OTP_BLOCK_DAYS} days'"),
    )
    .await?;
    c.outbox_done = delete_batched(
        pool,
        "outbox",
        &format!("SELECT ctid FROM outbox WHERE status = 'done' AND done_at < now() - interval '{OUTBOX_DONE_DAYS} days'"),
    )
    .await?;
    c.payment_webhook_events = delete_batched(
        pool,
        "payment_webhook_events",
        &format!("SELECT ctid FROM payment_webhook_events WHERE received_at < now() - interval '{WEBHOOK_DAYS} days'"),
    )
    .await?;
    c.supplier_webhook_events = delete_batched(
        pool,
        "supplier_webhook_events",
        &format!("SELECT ctid FROM supplier_webhook_events WHERE received_at < now() - interval '{WEBHOOK_DAYS} days'"),
    )
    .await?;
    Ok(c)
}
