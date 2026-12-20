//! 직접 계약 숙소 (08-partner-admin.md BR-100~103). 재고가 우리 DB(`room_rates`)에 있어서
//! 외부 어댑터가 아니라 여기서 검색·견적·예약(재고 차감)·취소(재고 복구)를 한다.
//! 재고 차감과 예약 상태 변경은 한 트랜잭션이다 → 재실행해도 두 번 차감하지 않는다.
use super::{bookings, Ctx, PResult, ProcessError};
use chrono::{DateTime, NaiveDate, NaiveTime, Utc};
use domain::booking::{kst_at, policy_from_days_before, stay_dates, PolicyRule};
use sqlx::{PgPool, Postgres, Transaction};
use uuid::Uuid;

/// 직접 계약 견적 (`booking_quotes`에 그대로 들어간다)
#[derive(Debug, Clone)]
pub struct DirectQuote {
    pub offer_ref: String,
    pub item_name: String,
    pub option_name: String,
    pub start_at: DateTime<Utc>,
    pub end_at: DateTime<Utc>,
    pub amount: i64,
    pub cancel_policy: Vec<PolicyRule>,
}

pub fn offer_ref(room_type_id: Uuid) -> String {
    format!("room:{room_type_id}")
}

pub fn parse_offer_ref(s: &str) -> Option<Uuid> {
    s.strip_prefix("room:")
        .and_then(|id| Uuid::parse_str(id).ok())
}

#[derive(sqlx::FromRow)]
struct RoomRow {
    id: Uuid,
    merchant_name: String,
    name: String,
    check_in_time: NaiveTime,
    check_out_time: NaiveTime,
    cancel_policy: serde_json::Value,
    total: i64,
}

/// 날짜마다 판매 중이고 남은 객실이 있는 객실 타입만, 숙박 요금 합계로
async fn rooms(
    pool: &PgPool,
    supplier_id: Uuid,
    room_type_id: Option<Uuid>,
    check_in: NaiveDate,
    check_out: NaiveDate,
    guests: i16,
) -> PResult<Vec<RoomRow>> {
    let nights = stay_dates(check_in, check_out).len() as i64;
    if nights == 0 {
        return Ok(vec![]);
    }
    Ok(sqlx::query_as(
        "SELECT rt.id, m.name AS merchant_name, rt.name, rt.check_in_time, rt.check_out_time, rt.cancel_policy,
                sum(rr.price)::bigint AS total
         FROM room_types rt
         JOIN suppliers s ON s.id = rt.supplier_id
         JOIN merchants m ON m.id = s.merchant_id
         JOIN room_rates rr ON rr.room_type_id = rt.id AND rr.stay_date >= $2 AND rr.stay_date < $3
                           AND NOT rr.closed AND rr.sold < rr.allotment
         WHERE rt.supplier_id = $1 AND rt.active AND rt.max_guests >= $4 AND ($5::uuid IS NULL OR rt.id = $5)
           AND m.status = 'active'
         GROUP BY rt.id, m.name
         HAVING count(*) = $6
         ORDER BY total",
    )
    .bind(supplier_id)
    .bind(check_in)
    .bind(check_out)
    .bind(guests)
    .bind(room_type_id)
    .bind(nights)
    .fetch_all(pool)
    .await?)
}

fn to_quote(r: RoomRow, check_in: NaiveDate, check_out: NaiveDate) -> DirectQuote {
    let start_at = kst_at(check_in, r.check_in_time);
    let days: Vec<(i64, i32)> = r
        .cancel_policy
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|x| {
                    Some((
                        x.get("until_days_before")?.as_i64()?,
                        x.get("refund_bps")?.as_i64()? as i32,
                    ))
                })
                .collect()
        })
        .unwrap_or_default();
    DirectQuote {
        offer_ref: offer_ref(r.id),
        item_name: r.merchant_name,
        option_name: r.name,
        start_at,
        end_at: kst_at(check_out, r.check_out_time),
        amount: r.total,
        cancel_policy: policy_from_days_before(start_at, &days),
    }
}

pub async fn search(
    pool: &PgPool,
    supplier_id: Uuid,
    check_in: NaiveDate,
    check_out: NaiveDate,
    guests: i16,
) -> PResult<Vec<DirectQuote>> {
    Ok(rooms(pool, supplier_id, None, check_in, check_out, guests)
        .await?
        .into_iter()
        .map(|r| to_quote(r, check_in, check_out))
        .collect())
}

pub async fn quote(
    pool: &PgPool,
    supplier_id: Uuid,
    offer: &str,
    check_in: NaiveDate,
    check_out: NaiveDate,
    guests: i16,
) -> PResult<DirectQuote> {
    let room = parse_offer_ref(offer)
        .ok_or_else(|| ProcessError::rule(404, "NOT_FOUND", "객실을 찾을 수 없어요"))?;
    rooms(pool, supplier_id, Some(room), check_in, check_out, guests)
        .await?
        .into_iter()
        .next()
        .map(|r| to_quote(r, check_in, check_out))
        .ok_or_else(|| ProcessError::rule(409, "SOLD_OUT", "남은 객실이 없어요"))
}

#[derive(sqlx::FromRow)]
struct BookRow {
    status: String,
    room_type_id: Option<Uuid>,
    start_at: DateTime<Utc>,
    end_at: DateTime<Utc>,
    booking_no: String,
    confirm_mode: String,
    approval_minutes: Option<i16>,
    merchant_id: Uuid,
    option_name: String,
    guest_name: Option<String>,
}

fn nights_of(start_at: DateTime<Utc>, end_at: DateTime<Utc>) -> Vec<NaiveDate> {
    stay_dates(
        domain::time::kst_date(start_at),
        domain::time::kst_date(end_at),
    )
}

/// outbox `booking.create`의 직접 계약 경로: 날짜 순서로 재고 행을 잠그고 차감 → 즉시 확정 또는 승인 대기 (BR-102·103)
pub async fn book(ctx: &Ctx, booking_id: Uuid) -> PResult<()> {
    let mut tx = ctx.pool.begin().await?;
    let row: Option<BookRow> = sqlx::query_as(
        "SELECT b.status, b.room_type_id, b.start_at, b.end_at, b.booking_no, rt.confirm_mode, rt.approval_minutes,
                s.merchant_id, b.option_name, b.guest_name
         FROM bookings b JOIN suppliers s ON s.id = b.supplier_id JOIN room_types rt ON rt.id = b.room_type_id
         WHERE b.id = $1 FOR UPDATE OF b",
    )
    .bind(booking_id)
    .fetch_optional(&mut *tx)
    .await?;
    let Some(b) = row else { return Ok(()) };
    if b.status != "booking" {
        return Ok(());
    }
    let room = b.room_type_id.expect("직접 계약 예약은 객실 타입이 있다");
    let dates = nights_of(b.start_at, b.end_at);
    let rates: Vec<(NaiveDate, bool, i16, i16)> = sqlx::query_as(
        "SELECT stay_date, closed, sold, allotment FROM room_rates
         WHERE room_type_id = $1 AND stay_date = ANY($2) ORDER BY stay_date FOR UPDATE",
    )
    .bind(room)
    .bind(&dates)
    .fetch_all(&mut *tx)
    .await?;
    let available = rates.len() == dates.len()
        && rates
            .iter()
            .all(|(_, closed, sold, allot)| !closed && sold < allot);
    if !available {
        tx.rollback().await?;
        return bookings::fail(ctx, booking_id, "sold_out", "system").await;
    }
    sqlx::query(
        "UPDATE room_rates SET sold = sold + 1 WHERE room_type_id = $1 AND stay_date = ANY($2)",
    )
    .bind(room)
    .bind(&dates)
    .execute(&mut *tx)
    .await?;
    let guest = mask_name(b.guest_name.as_deref().unwrap_or(""));
    let period = bookings::period_text(b.start_at, b.end_at);
    if b.confirm_mode == "approval" {
        let minutes = b.approval_minutes.unwrap_or(30) as i64;
        sqlx::query(
            "UPDATE bookings SET status = 'awaiting_approval', approval_due_at = now() + make_interval(mins => $2) WHERE id = $1",
        )
        .bind(booking_id)
        .bind(minutes as i32)
        .execute(&mut *tx)
        .await?;
        bookings::event(
            &mut tx,
            booking_id,
            Some("booking"),
            "awaiting_approval",
            "system",
            "approval_requested",
        )
        .await?;
        partner_notice(
            &mut tx,
            b.merchant_id,
            booking_id,
            "booking_new_approval",
            "새 예약 승인 요청",
            &format!(
                "{} {} {guest}님 · {minutes}분 안에 승인해 주세요",
                b.option_name, period
            ),
        )
        .await?;
        tx.commit().await?;
        return Ok(());
    }
    partner_notice(
        &mut tx,
        b.merchant_id,
        booking_id,
        "booking_new_confirmed",
        "새 예약",
        &format!("{} {} {guest}님", b.option_name, period),
    )
    .await?;
    bookings::confirm_in_tx(&mut tx, ctx, booking_id, &b.booking_no, "system").await?;
    tx.commit().await?;
    Ok(())
}

/// 재고 복구 (취소·거절·자동 거절, BR-102)
pub async fn release(tx: &mut Transaction<'_, Postgres>, booking_id: Uuid) -> PResult<()> {
    let row: Option<(Option<Uuid>, DateTime<Utc>, DateTime<Utc>)> =
        sqlx::query_as("SELECT room_type_id, start_at, end_at FROM bookings WHERE id = $1")
            .bind(booking_id)
            .fetch_optional(&mut **tx)
            .await?;
    if let Some((Some(room), start, end)) = row {
        sqlx::query(
            "UPDATE room_rates SET sold = sold - 1 WHERE room_type_id = $1 AND stay_date = ANY($2) AND sold > 0",
        )
        .bind(room)
        .bind(nights_of(start, end))
        .execute(&mut **tx)
        .await?;
    }
    Ok(())
}

/// 가맹점 승인 (BR-103, owner만 — 권한 확인은 가맹점 API에서)
pub async fn approve(ctx: &Ctx, booking_id: Uuid) -> PResult<()> {
    let mut tx = ctx.pool.begin().await?;
    let row: Option<(String, String)> =
        sqlx::query_as("SELECT status, booking_no FROM bookings WHERE id = $1 FOR UPDATE")
            .bind(booking_id)
            .fetch_optional(&mut *tx)
            .await?;
    match row {
        Some((status, no)) if status == "awaiting_approval" => {
            bookings::confirm_in_tx(&mut tx, ctx, booking_id, &no, "supplier").await?;
            tx.commit().await?;
            Ok(())
        }
        Some(_) => Err(ProcessError::rule(
            409,
            "INVALID_STATE",
            "승인할 수 있는 예약이 아니에요",
        )),
        None => Err(ProcessError::rule(
            404,
            "NOT_FOUND",
            "예약을 찾을 수 없어요",
        )),
    }
}

/// 가맹점 거절 → 재고 복구 + 전액 환불 (BR-103)
pub async fn reject(ctx: &Ctx, booking_id: Uuid) -> PResult<()> {
    reject_with(ctx, booking_id, "merchant_rejected").await
}

/// 거절 사유를 이력에 남기며 거절 (`merchant_rejected:full` 등)
pub async fn reject_with(ctx: &Ctx, booking_id: Uuid, reason: &str) -> PResult<()> {
    let status: Option<(String,)> = sqlx::query_as("SELECT status FROM bookings WHERE id = $1")
        .bind(booking_id)
        .fetch_optional(&ctx.pool)
        .await?;
    match status {
        Some((s,)) if s == "awaiting_approval" => {
            bookings::fail(ctx, booking_id, reason, "supplier").await
        }
        Some(_) => Err(ProcessError::rule(
            409,
            "INVALID_STATE",
            "거절할 수 있는 예약이 아니에요",
        )),
        None => Err(ProcessError::rule(
            404,
            "NOT_FOUND",
            "예약을 찾을 수 없어요",
        )),
    }
}

async fn partner_notice(
    tx: &mut Transaction<'_, Postgres>,
    merchant_id: Uuid,
    booking_id: Uuid,
    event: &str,
    title: &str,
    body: &str,
) -> PResult<()> {
    // 지금은 팝업 기록만 남긴다. 채널 설정(BR-110)에 따른 문자 발송·미확인 전환은 가맹점 어드민 구간에서 붙인다
    sqlx::query(
        "INSERT INTO partner_notices (id, merchant_id, booking_id, event, title, body, via_popup, via_sms)
         VALUES ($1, $2, $3, $4, $5, $6, true, false)",
    )
    .bind(Uuid::now_v7())
    .bind(merchant_id)
    .bind(booking_id)
    .bind(event)
    .bind(title)
    .bind(body)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// 가맹점 안내에는 투숙객 이름을 가린다 (김민지 → 김*지)
pub fn mask_name(name: &str) -> String {
    let c: Vec<char> = name.chars().collect();
    match c.len() {
        0 => String::new(),
        1 => "*".into(),
        2 => format!("{}*", c[0]),
        n => format!("{}{}{}", c[0], "*".repeat(n - 2), c[n - 1]),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn masks_names() {
        assert_eq!(super::mask_name("김민지"), "김*지");
        assert_eq!(super::mask_name("이정"), "이*");
        assert_eq!(super::mask_name("남궁민수"), "남**수");
    }
}
