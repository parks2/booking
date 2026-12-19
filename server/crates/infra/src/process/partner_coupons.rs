//! 가맹점 쿠폰 확인·사용 처리 (BR-44·45·46, F-405·702, 05-api §3).
//! - 대상은 **직접 발행 쿠폰**이고 이 가맹점 상품만. 벤더 쿠폰은 벤더 시스템에서 사용 처리한다(BR-47).
//! - 조회는 쿠폰번호(쿠폰 QR·바코드도 같은 번호). 검사 자리(Luhn)가 틀리면 DB를 보지 않는다.
//!   없는 번호를 10분에 30번 넘게 찾으면 그 가맹점 조회를 막는다(번호 맞히기 방지). 모든 조회를 `merchant_access_logs`에 남긴다.
//! - 사용 처리는 로그인한 직원의 **직원 PIN**이 맞아야 한다. 같은 쿠폰에서 5번 틀리면 그 쿠폰 10분,
//!   같은 가맹점에서 20번 틀리면 가맹점 PIN 입력 30분 잠금. 틀린 횟수는 오류를 돌려줘도 남는다.
//! - 같은 직원이 같은 쿠폰을 10분 안에 다시 보내면(응답 유실 재시도) 같은 결과를 돌려준다.
//! - 사용 취소는 사용 처리한 당일(KST)에 그 가맹점만, PIN 확인 후. 정산에 들어간 쿠폰은 취소할 수 없다.
use super::admin_auth::{hash_password, verify_password};
use super::partner_auth::MerchantUser;
use super::{Ctx, PResult, ProcessError};
use chrono::{DateTime, Duration, NaiveDate, Utc};
use serde::Serialize;
use uuid::Uuid;

pub const COUPON_PIN_FAILS: i32 = 5;
pub const COUPON_PIN_LOCK_MINUTES: i64 = 10;
pub const MERCHANT_PIN_FAILS: i32 = 20;
pub const MERCHANT_PIN_LOCK_MINUTES: i64 = 30;
pub const LOOKUP_MISSES: i64 = 30;
pub const LOOKUP_WINDOW_MINUTES: i64 = 10;
/// PIN은 이 날수마다 바꾸도록 안내 (BR-45)
pub const PIN_ROTATE_DAYS: i64 = 90;

fn not_found() -> ProcessError {
    ProcessError::rule(
        404,
        "COUPON_NOT_FOUND",
        "이 매장에서 쓸 수 있는 쿠폰을 찾지 못했어요. 번호를 확인해 주세요",
    )
}

/// 쿠폰번호에서 숫자만 (하이픈·공백·QR 앞뒤 공백)
pub fn normalize_code(raw: &str) -> String {
    raw.chars().filter(|c| c.is_ascii_digit()).collect()
}

/// 직원 PIN 규칙: 숫자 6자리, 같은 숫자 반복·연속 숫자 금지
pub fn check_pin(pin: &str) -> PResult<()> {
    let bad = |m: &str| Err(ProcessError::rule(422, "WEAK_PIN", m));
    if pin.len() != 6 || !pin.chars().all(|c| c.is_ascii_digit()) {
        return bad("직원 PIN은 숫자 6자리예요");
    }
    let d: Vec<i32> = pin.bytes().map(|b| i32::from(b - b'0')).collect();
    if d.iter().all(|&x| x == d[0]) {
        return bad("같은 숫자만 쓸 수 없어요");
    }
    let step = d[1] - d[0];
    if step.abs() == 1 && d.windows(2).all(|w| w[1] - w[0] == step) {
        return bad("연속된 숫자는 쓸 수 없어요");
    }
    Ok(())
}

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PinStatus {
    pub pin_set: bool,
    pub pin_rotated_at: Option<DateTime<Utc>>,
    /// 90일이 지나 바꾸기를 권하는지
    pub change_recommended: bool,
}

pub async fn pin_status(ctx: &Ctx, user: &MerchantUser) -> PResult<PinStatus> {
    let (set, at): (bool, Option<DateTime<Utc>>) = sqlx::query_as(
        "SELECT staff_pin_hash IS NOT NULL, pin_rotated_at FROM merchant_users WHERE id = $1",
    )
    .bind(user.id)
    .fetch_one(&ctx.pool)
    .await?;
    Ok(PinStatus {
        pin_set: set,
        pin_rotated_at: at,
        change_recommended: set
            && at.is_none_or(|t| t < Utc::now() - Duration::days(PIN_ROTATE_DAYS)),
    })
}

/// 직원 PIN 정하기·바꾸기. 비밀번호로 본인 확인
pub async fn set_pin(
    ctx: &Ctx,
    user: &MerchantUser,
    password: &str,
    pin: &str,
) -> PResult<PinStatus> {
    user.require_ready()?;
    let (hash,): (String,) =
        sqlx::query_as("SELECT password_hash FROM merchant_users WHERE id = $1")
            .bind(user.id)
            .fetch_one(&ctx.pool)
            .await?;
    if !verify_password(password, &hash) {
        return Err(ProcessError::rule(
            422,
            "WRONG_PASSWORD",
            "비밀번호가 맞지 않아요",
        ));
    }
    check_pin(pin)?;
    sqlx::query(
        "UPDATE merchant_users SET staff_pin_hash = $2, pin_rotated_at = now() WHERE id = $1",
    )
    .bind(user.id)
    .bind(hash_password(pin))
    .execute(&ctx.pool)
    .await?;
    pin_status(ctx, user).await
}

async fn log(
    ex: impl sqlx::PgExecutor<'_>,
    user: &MerchantUser,
    action: &str,
    coupon: Option<Uuid>,
    ip: Option<std::net::IpAddr>,
) -> PResult<()> {
    sqlx::query(
        "INSERT INTO merchant_access_logs (merchant_user_id, merchant_id, action, coupon_id, ip) VALUES ($1, $2, $3, $4, $5::inet)",
    )
    .bind(user.id)
    .bind(user.merchant_id)
    .bind(action)
    .bind(coupon)
    .bind(ip.map(|ip| ip.to_string()))
    .execute(ex)
    .await?;
    Ok(())
}

/// 조회 결과: 쿠폰 원문 번호는 돌려주지 않는다 (끝 4자리만)
#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CouponCheck {
    pub coupon_id: Uuid,
    pub code_last4: String,
    pub product_name: String,
    /// 판매가
    pub amount: i64,
    /// active · used · expired · refund_pending · cancelled · refunded
    pub status: String,
    pub valid_until: NaiveDate,
    /// 지금 사용 처리할 수 있는지, 아니면 그 이유
    pub can_redeem: bool,
    pub blocked_reason: Option<String>,
    pub used_at: Option<DateTime<Utc>>,
    pub used_by_name: Option<String>,
    /// 이 가맹점이 오늘 사용 처리한 쿠폰이라 취소할 수 있는지 (BR-46)
    pub can_cancel: bool,
    /// 이 쿠폰 PIN 입력 잠금 (5번 틀림)
    pub pin_locked_until: Option<DateTime<Utc>>,
}

#[derive(sqlx::FromRow)]
struct Row {
    id: Uuid,
    code_enc: Option<Vec<u8>>,
    product_name: String,
    amount: i64,
    status: String,
    valid_until: NaiveDate,
    used_at: Option<DateTime<Utc>>,
    used_merchant_id: Option<Uuid>,
    used_by: Option<Uuid>,
    used_by_name: Option<String>,
    staff_pin_locked_until: Option<DateTime<Utc>>,
    settled: bool,
}

const ROW: &str = "SELECT c.id, c.code_enc, COALESCE(oi.product_name, p.name) AS product_name, oi.unit_price::bigint AS amount, c.status,
        c.valid_until, c.used_at, c.used_merchant_id, c.used_by_merchant_user_id AS used_by, mu.name AS used_by_name, c.staff_pin_locked_until,
        EXISTS (SELECT 1 FROM merchant_settlement_items i WHERE i.coupon_id = c.id) AS settled
   FROM coupons c JOIN products p ON p.id = c.product_id JOIN order_items oi ON oi.id = c.order_item_id
   LEFT JOIN merchant_users mu ON mu.id = c.used_by_merchant_user_id";

fn check_of(ctx: &Ctx, user: &MerchantUser, r: Row, now: DateTime<Utc>) -> PResult<CouponCheck> {
    let today = domain::time::kst_date(now);
    let blocked = match r.status.as_str() {
        "active" if r.valid_until < today => Some("유효기간이 지났어요"),
        "active" => None,
        "used" => Some("이미 사용한 쿠폰이에요"),
        "expired" => Some("유효기간이 지났어요"),
        "refund_pending" => Some("환불이 진행 중인 쿠폰이라 쓸 수 없어요"),
        "cancelled" | "refunded" => Some("취소·환불된 쿠폰이에요"),
        _ => Some("아직 쓸 수 없는 쿠폰이에요"),
    };
    let code = match &r.code_enc {
        Some(enc) => ctx
            .crypto
            .decrypt_str(enc)
            .map_err(|e| ProcessError::Other(e.into()))?,
        None => String::new(),
    };
    let can_cancel = r.status == "used"
        && r.used_merchant_id == Some(user.merchant_id)
        && r.used_at
            .is_some_and(|t| domain::time::kst_date(t) == today)
        && !r.settled;
    Ok(CouponCheck {
        coupon_id: r.id,
        code_last4: code
            .chars()
            .rev()
            .take(4)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect(),
        product_name: r.product_name,
        amount: r.amount,
        status: r.status,
        valid_until: r.valid_until,
        can_redeem: blocked.is_none(),
        blocked_reason: blocked.map(str::to_string),
        used_at: r.used_at,
        used_by_name: r.used_by_name,
        can_cancel,
        pin_locked_until: r.staff_pin_locked_until.filter(|t| *t > now),
    })
}

/// 쿠폰번호로 조회 (이 가맹점의 직접 발행 쿠폰만)
pub async fn lookup(
    ctx: &Ctx,
    user: &MerchantUser,
    raw: &str,
    ip: Option<std::net::IpAddr>,
) -> PResult<CouponCheck> {
    user.require_ready()?;
    let (misses,): (i64,) = sqlx::query_as(
        "SELECT count(*) FROM merchant_access_logs WHERE merchant_id = $1 AND action = 'lookup' AND coupon_id IS NULL
            AND created_at > now() - make_interval(mins => $2)",
    )
    .bind(user.merchant_id)
    .bind(LOOKUP_WINDOW_MINUTES as i32)
    .fetch_one(&ctx.pool)
    .await?;
    if misses >= LOOKUP_MISSES {
        return Err(ProcessError::rule(
            429,
            "LOOKUP_LOCKED",
            "없는 번호를 여러 번 찾았어요. 10분 뒤 다시 시도해 주세요",
        ));
    }
    let code = normalize_code(raw);
    if code.len() != 12 || !domain::code::luhn_valid(&code) {
        log(&ctx.pool, user, "lookup", None, ip).await?;
        return Err(ProcessError::rule(
            422,
            "INVALID_CODE",
            "쿠폰번호 12자리를 확인해 주세요",
        ));
    }
    let row: Option<Row> = sqlx::query_as(&format!(
        "{ROW} WHERE c.issuer_key = 'direct' AND c.code_hash = $1 AND p.merchant_id = $2"
    ))
    .bind(ctx.crypto.hash(&code))
    .bind(user.merchant_id)
    .fetch_optional(&ctx.pool)
    .await?;
    log(&ctx.pool, user, "lookup", row.as_ref().map(|r| r.id), ip).await?;
    check_of(ctx, user, row.ok_or_else(not_found)?, Utc::now())
}

async fn own_row(
    ex: impl sqlx::PgExecutor<'_>,
    user: &MerchantUser,
    id: Uuid,
    lock: bool,
) -> PResult<Row> {
    sqlx::query_as(&format!(
        "{ROW} WHERE c.id = $1 AND c.issuer_key = 'direct' AND p.merchant_id = $2{}",
        if lock { " FOR UPDATE OF c" } else { "" }
    ))
    .bind(id)
    .bind(user.merchant_id)
    .fetch_optional(ex)
    .await?
    .ok_or_else(not_found)
}

/// PIN 확인 (쿠폰·가맹점 잠금 포함). 틀리면 실패 횟수를 커밋하고 오류
async fn verify_pin(
    ctx: &Ctx,
    user: &MerchantUser,
    coupon: Uuid,
    pin: &str,
    ip: Option<std::net::IpAddr>,
) -> PResult<()> {
    let mut tx = ctx.pool.begin().await?;
    let (status, m_fails, m_locked): (String, i32, Option<DateTime<Utc>>) = sqlx::query_as(
        "SELECT status, pin_failures, pin_locked_until FROM merchants WHERE id = $1 FOR UPDATE",
    )
    .bind(user.merchant_id)
    .fetch_one(&mut *tx)
    .await?;
    if status != "active" {
        return Err(ProcessError::rule(
            409,
            "MERCHANT_SUSPENDED",
            "가맹점이 정지돼 사용 처리를 할 수 없어요. 운영팀에 문의해 주세요",
        ));
    }
    let now = Utc::now();
    if m_locked.is_some_and(|t| t > now) {
        return Err(ProcessError::rule(
            429,
            "MERCHANT_PIN_LOCKED",
            "직원 PIN을 여러 번 틀려 30분 동안 사용 처리를 할 수 없어요",
        ));
    }
    let (c_fails, c_locked): (i32, Option<DateTime<Utc>>) = sqlx::query_as(
        "SELECT staff_pin_failures, staff_pin_locked_until FROM coupons WHERE id = $1 FOR UPDATE",
    )
    .bind(coupon)
    .fetch_one(&mut *tx)
    .await?;
    if c_locked.is_some_and(|t| t > now) {
        return Err(ProcessError::rule(
            429,
            "COUPON_PIN_LOCKED",
            "이 쿠폰에서 직원 PIN을 여러 번 틀려 10분 동안 잠겼어요",
        ));
    }
    let (hash,): (Option<String>,) =
        sqlx::query_as("SELECT staff_pin_hash FROM merchant_users WHERE id = $1")
            .bind(user.id)
            .fetch_one(&mut *tx)
            .await?;
    let Some(hash) = hash else {
        return Err(ProcessError::rule(
            409,
            "PIN_NOT_SET",
            "직원 PIN을 먼저 정해 주세요",
        ));
    };
    if verify_password(pin, &hash) {
        sqlx::query(
            "UPDATE coupons SET staff_pin_failures = 0 WHERE id = $1 AND staff_pin_failures <> 0",
        )
        .bind(coupon)
        .execute(&mut *tx)
        .await?;
        sqlx::query("UPDATE merchants SET pin_failures = 0 WHERE id = $1 AND pin_failures <> 0")
            .bind(user.merchant_id)
            .execute(&mut *tx)
            .await?;
        log(&mut *tx, user, "staff_pin_ok", Some(coupon), ip).await?;
        tx.commit().await?;
        return Ok(());
    }
    let c_fails = c_fails + 1;
    let m_fails = m_fails + 1;
    let c_lock = c_fails >= COUPON_PIN_FAILS;
    let m_lock = m_fails >= MERCHANT_PIN_FAILS;
    sqlx::query(
        "UPDATE coupons SET staff_pin_failures = $2,
                staff_pin_locked_until = CASE WHEN $3 THEN now() + make_interval(mins => $4) ELSE staff_pin_locked_until END
          WHERE id = $1",
    )
    .bind(coupon)
    .bind(if c_lock { 0 } else { c_fails })
    .bind(c_lock)
    .bind(COUPON_PIN_LOCK_MINUTES as i32)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "UPDATE merchants SET pin_failures = $2,
                pin_locked_until = CASE WHEN $3 THEN now() + make_interval(mins => $4) ELSE pin_locked_until END
          WHERE id = $1",
    )
    .bind(user.merchant_id)
    .bind(if m_lock { 0 } else { m_fails })
    .bind(m_lock)
    .bind(MERCHANT_PIN_LOCK_MINUTES as i32)
    .execute(&mut *tx)
    .await?;
    log(&mut *tx, user, "staff_pin_fail", Some(coupon), ip).await?;
    tx.commit().await?;
    if m_lock {
        tracing::warn!(merchant = %user.merchant_id, "가맹점 직원 PIN 잠금");
    }
    Err(ProcessError::rule(
        422,
        "WRONG_PIN",
        &if c_lock {
            "직원 PIN이 맞지 않아요. 이 쿠폰은 10분 동안 잠겼어요".to_string()
        } else {
            format!(
                "직원 PIN이 맞지 않아요 ({}번 더 틀리면 이 쿠폰이 10분 잠겨요)",
                COUPON_PIN_FAILS - c_fails
            )
        },
    ))
}

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Redeemed {
    pub coupon_id: Uuid,
    pub product_name: String,
    pub amount: i64,
    pub used_at: DateTime<Utc>,
    pub used_by_name: String,
    /// 화면 시계를 맞추는 서버 시각 (캡처 위조 방지 화면용)
    pub server_time: DateTime<Utc>,
}

/// 사용 처리 (직원 PIN). 같은 직원의 10분 안 재요청은 같은 결과
pub async fn redeem(
    ctx: &Ctx,
    user: &MerchantUser,
    id: Uuid,
    pin: &str,
    ip: Option<std::net::IpAddr>,
) -> PResult<Redeemed> {
    user.require_ready()?;
    let r = own_row(&ctx.pool, user, id, false).await?;
    let now = Utc::now();
    let done = |r: &Row| Redeemed {
        coupon_id: r.id,
        product_name: r.product_name.clone(),
        amount: r.amount,
        used_at: r.used_at.unwrap_or(now),
        used_by_name: r.used_by_name.clone().unwrap_or_else(|| user.name.clone()),
        server_time: Utc::now(),
    };
    // 응답 유실 재시도: 같은 직원이 방금 사용 처리한 쿠폰이면 같은 결과
    if r.status == "used"
        && r.used_by == Some(user.id)
        && r.used_at.is_some_and(|t| t > now - Duration::minutes(10))
    {
        return Ok(done(&r));
    }
    let check = check_of(ctx, user, r, now)?;
    if !check.can_redeem {
        return Err(ProcessError::rule(
            409,
            "NOT_REDEEMABLE",
            check
                .blocked_reason
                .as_deref()
                .unwrap_or("쓸 수 없는 쿠폰이에요"),
        ));
    }
    verify_pin(ctx, user, id, pin, ip).await?;
    let mut tx = ctx.pool.begin().await?;
    let n = sqlx::query(
        "UPDATE coupons SET status = 'used', used_at = now(), used_merchant_id = $2, used_by_merchant_user_id = $3
          WHERE id = $1 AND status = 'active' AND valid_until >= $4",
    )
    .bind(id)
    .bind(user.merchant_id)
    .bind(user.id)
    .bind(domain::time::kst_date(now))
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if n == 0 {
        return Err(ProcessError::rule(
            409,
            "NOT_REDEEMABLE",
            "방금 상태가 바뀌었어요. 다시 조회해 주세요",
        ));
    }
    sqlx::query(
        "INSERT INTO coupon_events (coupon_id, from_status, to_status, actor_type, actor_id, reason) VALUES ($1, 'active', 'used', 'merchant', $2, 'redeem')",
    )
    .bind(id)
    .bind(user.id)
    .execute(&mut *tx)
    .await?;
    log(&mut *tx, user, "redeem", Some(id), ip).await?;
    tx.commit().await?;
    Ok(done(&own_row(&ctx.pool, user, id, false).await?))
}

/// 사용 취소 (BR-46): 사용 처리한 당일(KST), 이 가맹점, 정산 전, 직원 PIN 확인
pub async fn cancel_redeem(
    ctx: &Ctx,
    user: &MerchantUser,
    id: Uuid,
    pin: &str,
    ip: Option<std::net::IpAddr>,
) -> PResult<CouponCheck> {
    user.require_ready()?;
    let r = own_row(&ctx.pool, user, id, false).await?;
    let now = Utc::now();
    let check = check_of(ctx, user, r, now)?;
    if !check.can_cancel {
        return Err(ProcessError::rule(
            409,
            "CANCEL_NOT_ALLOWED",
            "사용 취소는 이 매장에서 사용 처리한 당일에만 할 수 있어요",
        ));
    }
    verify_pin(ctx, user, id, pin, ip).await?;
    let mut tx = ctx.pool.begin().await?;
    let n = sqlx::query(
        "UPDATE coupons c SET status = 'active', used_at = NULL, used_merchant_id = NULL, used_by_merchant_user_id = NULL
          WHERE c.id = $1 AND c.status = 'used' AND c.used_merchant_id = $2 AND c.used_at >= $3
            AND NOT EXISTS (SELECT 1 FROM merchant_settlement_items i WHERE i.coupon_id = c.id)",
    )
    .bind(id)
    .bind(user.merchant_id)
    .bind(domain::time::kst_day_start(now))
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if n == 0 {
        return Err(ProcessError::rule(
            409,
            "CANCEL_NOT_ALLOWED",
            "방금 상태가 바뀌었어요. 다시 조회해 주세요",
        ));
    }
    sqlx::query(
        "INSERT INTO coupon_events (coupon_id, from_status, to_status, actor_type, actor_id, reason) VALUES ($1, 'used', 'active', 'merchant', $2, 'redeem_cancel')",
    )
    .bind(id)
    .bind(user.id)
    .execute(&mut *tx)
    .await?;
    log(&mut *tx, user, "redeem_cancel", Some(id), ip).await?;
    tx.commit().await?;
    check_of(
        ctx,
        user,
        own_row(&ctx.pool, user, id, false).await?,
        Utc::now(),
    )
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Redemption {
    pub coupon_id: Uuid,
    pub product_name: String,
    pub amount: i64,
    pub used_at: DateTime<Utc>,
    pub used_by_name: Option<String>,
    /// 오늘 사용분이고 정산 전이면 취소 가능
    pub can_cancel: bool,
}

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Redemptions {
    pub date: NaiveDate,
    pub count: i64,
    pub amount: i64,
    pub items: Vec<Redemption>,
}

/// 하루(KST) 사용 내역 (이 가맹점, 지금 사용 상태인 쿠폰)
pub async fn redemptions(
    ctx: &Ctx,
    user: &MerchantUser,
    date: Option<NaiveDate>,
) -> PResult<Redemptions> {
    user.require_ready()?;
    let now = Utc::now();
    let today = domain::time::kst_date(now);
    let date = date.unwrap_or(today);
    let start = domain::time::kst_day_start(date.and_hms_opt(12, 0, 0).unwrap().and_utc());
    let items: Vec<Redemption> = sqlx::query_as(
        "SELECT c.id AS coupon_id, COALESCE(oi.product_name, p.name) AS product_name, oi.unit_price::bigint AS amount, c.used_at,
                mu.name AS used_by_name,
                ($4 AND NOT EXISTS (SELECT 1 FROM merchant_settlement_items i WHERE i.coupon_id = c.id)) AS can_cancel
           FROM coupons c JOIN products p ON p.id = c.product_id JOIN order_items oi ON oi.id = c.order_item_id
           LEFT JOIN merchant_users mu ON mu.id = c.used_by_merchant_user_id
          WHERE c.status = 'used' AND c.used_merchant_id = $1 AND c.used_at >= $2 AND c.used_at < $3
          ORDER BY c.used_at DESC
          LIMIT 500",
    )
    .bind(user.merchant_id)
    .bind(start)
    .bind(start + Duration::days(1))
    .bind(date == today)
    .fetch_all(&ctx.pool)
    .await?;
    Ok(Redemptions {
        date,
        count: items.len() as i64,
        amount: items.iter().map(|i| i.amount).sum(),
        items,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pin_and_code_rules() {
        assert!(check_pin("12345").is_err());
        assert!(check_pin("12a456").is_err());
        assert!(check_pin("111111").is_err());
        assert!(check_pin("123456").is_err());
        assert!(check_pin("987654").is_err());
        assert!(check_pin("135790").is_ok());
        assert!(check_pin("120456").is_ok());
        assert_eq!(normalize_code(" 1234-5678 9012 "), "123456789012");
    }
}
