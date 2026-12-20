//! 가맹점 예약 처리와 객실 재고 (08-partner-admin BR-102·103·104·107·108·109, 05-api §3·08 §4.1).
//! - 가맹점은 자기 직접 계약 숙소(`suppliers.merchant_id`)의 예약만 본다. 그 밖은 404.
//! - 승인·거절과 재고 변경은 대표(owner)만. 직원은 조회·체크인·노쇼 신고.
//! - 투숙객 연락처 원문은 체크인 3일 전 ~ 체크아웃 다음 날에만, 열 때마다 `merchant_access_logs`에 남긴다.
//!   이름도 그 기간 밖에서는 가린다.
//! - 체크인은 체크인 날부터 체크아웃 전날까지. 노쇼 신고는 체크인 시각부터 다음 날 12시(KST)까지,
//!   운영자가 확인하면 `no_show`(정산 포함, BR-105), 아니라고 하면 평소처럼 이용 완료된다.
//!   확인 대기 중에는 이용 완료 배치가 건너뛴다.
use super::admin_auth::{audit, AdminUser, Role};
use super::bookings;
use super::direct::{self, mask_name};
use super::paging::{counted, Counted, Page, PageParams};
use super::partner_auth::MerchantUser;
use super::{Ctx, PResult, ProcessError};
use chrono::{DateTime, Duration, FixedOffset, NaiveDate, NaiveTime, TimeZone, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// 연락처 원문을 보여 주는 기간: 체크인 이 날수 전부터
pub const PHONE_DAYS_BEFORE: i64 = 3;
/// 재고는 한 번에 이만큼 날짜까지 바꿀 수 있다
pub const MAX_CALENDAR_CHANGES: usize = 62;

fn kst() -> FixedOffset {
    FixedOffset::east_opt(9 * 3600).expect("KST")
}

pub fn today_kst() -> NaiveDate {
    Utc::now().with_timezone(&kst()).date_naive()
}

fn kst_at(d: NaiveDate, h: u32) -> DateTime<Utc> {
    kst()
        .from_local_datetime(&d.and_time(NaiveTime::from_hms_opt(h, 0, 0).expect("time")))
        .single()
        .expect("KST 고정")
        .with_timezone(&Utc)
}

fn not_found() -> ProcessError {
    ProcessError::rule(404, "NOT_FOUND", "예약을 찾을 수 없어요")
}

fn state(msg: &str) -> ProcessError {
    ProcessError::rule(409, "INVALID_STATE", msg)
}

/// 가맹점 화면에 보이는 상태 (결제 전·공급사 처리 중은 숨김)
const VISIBLE: &str = "('awaiting_approval','confirmed','cancel_requested','cancelled','cancelled_by_supplier','failed','completed','no_show')";

#[derive(Debug, sqlx::FromRow)]
struct Row {
    id: Uuid,
    booking_no: String,
    item_name: String,
    option_name: String,
    status: String,
    start_at: DateTime<Utc>,
    end_at: DateTime<Utc>,
    guests: i16,
    amount: i64,
    guest_name: Option<String>,
    guest_phone_masked: String,
    guest_pii_purged_at: Option<DateTime<Utc>>,
    approval_due_at: Option<DateTime<Utc>>,
    checked_in_at: Option<DateTime<Utc>>,
    no_show_reported_at: Option<DateTime<Utc>>,
    no_show_decision: Option<String>,
    created_at: DateTime<Utc>,
}

const COLS: &str = "b.id, b.booking_no, b.item_name, b.option_name, b.status, b.start_at, b.end_at, b.guests, b.amount,
       b.guest_name, b.guest_phone_masked, b.guest_pii_purged_at, b.approval_due_at, b.checked_in_at,
       b.no_show_reported_at, b.no_show_decision, b.created_at";

impl Row {
    fn check_in(&self) -> NaiveDate {
        self.start_at.with_timezone(&kst()).date_naive()
    }
    fn check_out(&self) -> NaiveDate {
        self.end_at.with_timezone(&kst()).date_naive()
    }
    /// 연락처 원문을 볼 수 있는 기간인지 (BR-109)
    fn contact_open(&self, now: DateTime<Utc>) -> bool {
        self.guest_pii_purged_at.is_none()
            && now >= kst_at(self.check_in() - Duration::days(PHONE_DAYS_BEFORE), 0)
            && now < kst_at(self.check_out() + Duration::days(2), 0)
    }
    fn can_check_in(&self, today: NaiveDate) -> bool {
        self.status == "confirmed"
            && self.checked_in_at.is_none()
            && self.no_show_reported_at.is_none()
            && today >= self.check_in()
            && today < self.check_out()
    }
    fn no_show_deadline(&self) -> DateTime<Utc> {
        kst_at(self.check_in() + Duration::days(1), 12)
    }
    fn can_report_no_show(&self, now: DateTime<Utc>) -> bool {
        self.status == "confirmed"
            && self.checked_in_at.is_none()
            && self.no_show_reported_at.is_none()
            && now >= self.start_at
            && now < self.no_show_deadline()
    }
    fn summary(&self, now: DateTime<Utc>) -> PartnerBooking {
        let name = self.guest_name.clone().unwrap_or_default();
        PartnerBooking {
            booking_no: self.booking_no.clone(),
            item_name: self.item_name.clone(),
            room_name: self.option_name.clone(),
            status: self.status.clone(),
            check_in: self.check_in(),
            check_out: self.check_out(),
            nights: (self.check_out() - self.check_in()).num_days(),
            guests: self.guests,
            amount: self.amount,
            guest_name: if self.contact_open(now) {
                name
            } else {
                mask_name(&name)
            },
            approval_due_at: self.approval_due_at,
            checked_in_at: self.checked_in_at,
            no_show: no_show_state(self),
            created_at: self.created_at,
        }
    }
}

fn no_show_state(r: &Row) -> Option<String> {
    match (&r.no_show_reported_at, r.no_show_decision.as_deref()) {
        (None, _) => None,
        (Some(_), None) => Some("reported".into()),
        (Some(_), Some(d)) => Some(d.into()),
    }
}

/// 예약 목록 한 줄
#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PartnerBooking {
    pub booking_no: String,
    /// 숙소 이름
    pub item_name: String,
    /// 객실 이름
    pub room_name: String,
    pub status: String,
    pub check_in: NaiveDate,
    pub check_out: NaiveDate,
    pub nights: i64,
    pub guests: i16,
    pub amount: i64,
    /// 체크인 3일 전 ~ 체크아웃 다음 날에는 원문, 그 밖에는 가림
    pub guest_name: String,
    pub approval_due_at: Option<DateTime<Utc>>,
    pub checked_in_at: Option<DateTime<Utc>>,
    /// 노쇼: reported(운영자 확인 대기) · confirmed · rejected
    pub no_show: Option<String>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Default, Clone, Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub struct BookingFilter {
    /// 체크인 날짜 범위 (KST, 포함)
    pub from: Option<NaiveDate>,
    pub to: Option<NaiveDate>,
    /// awaiting_approval · confirmed · completed · no_show · cancelled(취소·거절 모두)
    pub status: Option<String>,
}

pub async fn list(
    ctx: &Ctx,
    user: &MerchantUser,
    f: &BookingFilter,
    page: &PageParams,
) -> PResult<Page<PartnerBooking>> {
    user.require_ready()?;
    let status: Option<Vec<&str>> = match f.status.as_deref() {
        None | Some("") => None,
        Some("awaiting_approval") => Some(vec!["awaiting_approval"]),
        Some("confirmed") => Some(vec!["confirmed"]),
        Some("completed") => Some(vec!["completed"]),
        Some("no_show") => Some(vec!["no_show"]),
        Some("cancelled") => Some(vec![
            "cancel_requested",
            "cancelled",
            "cancelled_by_supplier",
            "failed",
        ]),
        Some(_) => {
            return Err(ProcessError::rule(
                422,
                "INVALID_STATUS",
                "상태 값을 확인해 주세요",
            ))
        }
    };
    let sql = counted(
        &format!(
            "SELECT {COLS} FROM bookings b JOIN suppliers s ON s.id = b.supplier_id
             WHERE s.merchant_id = $1 AND b.status IN {VISIBLE}
               AND ($2::date IS NULL OR (b.start_at AT TIME ZONE 'Asia/Seoul')::date >= $2)
               AND ($3::date IS NULL OR (b.start_at AT TIME ZONE 'Asia/Seoul')::date <= $3)
               AND ($4::text[] IS NULL OR b.status = ANY($4))
             ORDER BY (b.status = 'awaiting_approval') DESC, b.start_at, b.booking_no
             LIMIT $5 OFFSET $6"
        ),
        "FROM bookings b",
    );
    let rows: Vec<Counted<Row>> = sqlx::query_as(&sql)
        .bind(user.merchant_id)
        .bind(f.from)
        .bind(f.to)
        .bind(status)
        .bind(page.size())
        .bind(page.offset())
        .fetch_all(&ctx.pool)
        .await?;
    let now = Utc::now();
    Ok(page.wrap(rows, |r| r.summary(now)))
}

async fn row(ctx: &Ctx, user: &MerchantUser, booking_no: &str) -> PResult<Row> {
    user.require_ready()?;
    sqlx::query_as(&format!(
        "SELECT {COLS} FROM bookings b JOIN suppliers s ON s.id = b.supplier_id
         WHERE b.booking_no = $1 AND s.merchant_id = $2 AND b.status IN {VISIBLE}"
    ))
    .bind(booking_no)
    .bind(user.merchant_id)
    .fetch_optional(&ctx.pool)
    .await?
    .ok_or_else(not_found)
}

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct BookingHistory {
    pub to_status: String,
    pub reason: Option<String>,
    pub actor_type: String,
    pub at: DateTime<Utc>,
}

/// 예약 상세: 할 수 있는 일과 이력
#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PartnerBookingDetail {
    #[serde(flatten)]
    pub booking: PartnerBooking,
    /// 가린 연락처 (원문은 `reveal-phone`)
    pub guest_phone_masked: String,
    /// 지금 연락처 원문을 볼 수 있는지
    pub phone_revealable: bool,
    pub can_approve: bool,
    pub can_reject: bool,
    pub can_check_in: bool,
    pub can_report_no_show: bool,
    /// 노쇼 신고 마감 (체크인 다음 날 12시 KST)
    pub no_show_deadline: DateTime<Utc>,
    pub history: Vec<BookingHistory>,
}

pub async fn detail(
    ctx: &Ctx,
    user: &MerchantUser,
    booking_no: &str,
) -> PResult<PartnerBookingDetail> {
    let r = row(ctx, user, booking_no).await?;
    let history: Vec<(String, Option<String>, String, DateTime<Utc>)> = sqlx::query_as(
        "SELECT to_status, reason, actor_type, created_at FROM booking_events
         WHERE booking_id = $1 AND to_status NOT IN ('pending_payment','booking') ORDER BY id",
    )
    .bind(r.id)
    .fetch_all(&ctx.pool)
    .await?;
    let now = Utc::now();
    let pending = r.status == "awaiting_approval" && r.approval_due_at.is_some_and(|d| d > now);
    Ok(PartnerBookingDetail {
        guest_phone_masked: r.guest_phone_masked.clone(),
        phone_revealable: r.contact_open(now),
        can_approve: pending && user.is_owner(),
        can_reject: pending && user.is_owner(),
        can_check_in: r.can_check_in(today_kst()),
        can_report_no_show: r.can_report_no_show(now),
        no_show_deadline: r.no_show_deadline(),
        history: history
            .into_iter()
            .map(|(to_status, reason, actor_type, at)| BookingHistory {
                to_status,
                reason,
                actor_type,
                at,
            })
            .collect(),
        booking: r.summary(now),
    })
}

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct RevealedPhone {
    pub phone: String,
}

/// 투숙객 연락처 원문 (BR-109). 기간 밖이면 403 `CONTACT_CLOSED`. 열 때마다 기록
pub async fn reveal_phone(
    ctx: &Ctx,
    user: &MerchantUser,
    booking_no: &str,
    ip: Option<std::net::IpAddr>,
) -> PResult<RevealedPhone> {
    let r = row(ctx, user, booking_no).await?;
    if !r.contact_open(Utc::now()) {
        return Err(ProcessError::rule(
            403,
            "CONTACT_CLOSED",
            "연락처는 체크인 3일 전부터 체크아웃 다음 날까지만 볼 수 있어요",
        ));
    }
    let (enc,): (Option<Vec<u8>>,) =
        sqlx::query_as("SELECT guest_phone_enc FROM bookings WHERE id = $1")
            .bind(r.id)
            .fetch_one(&ctx.pool)
            .await?;
    let enc =
        enc.ok_or_else(|| ProcessError::rule(403, "CONTACT_CLOSED", "연락처가 이미 파기됐어요"))?;
    let phone = ctx
        .crypto
        .decrypt_str(&enc)
        .map_err(|e| ProcessError::Other(e.into()))?;
    sqlx::query(
        "INSERT INTO merchant_access_logs (merchant_user_id, merchant_id, action, booking_id, ip)
         VALUES ($1, $2, 'booking_phone_reveal', $3, $4::inet)",
    )
    .bind(user.id)
    .bind(user.merchant_id)
    .bind(r.id)
    .bind(ip.map(|ip| ip.to_string()))
    .execute(&ctx.pool)
    .await?;
    // 01012345678 → 010-1234-5678 (전화 걸기 쉽게)
    let phone = match phone.len() {
        11 => format!("{}-{}-{}", &phone[..3], &phone[3..7], &phone[7..]),
        10 => format!("{}-{}-{}", &phone[..3], &phone[3..6], &phone[6..]),
        _ => phone,
    };
    Ok(RevealedPhone { phone })
}

/// 승인 (owner). 마감이 지났으면 409 `APPROVAL_EXPIRED`
pub async fn approve(ctx: &Ctx, user: &MerchantUser, booking_no: &str) -> PResult<()> {
    user.require_owner()?;
    let r = row(ctx, user, booking_no).await?;
    if r.status != "awaiting_approval" {
        return Err(state("승인할 수 있는 예약이 아니에요"));
    }
    if r.approval_due_at.is_some_and(|d| d <= Utc::now()) {
        return Err(ProcessError::rule(
            409,
            "APPROVAL_EXPIRED",
            "승인 마감이 지나 자동으로 거절됐어요",
        ));
    }
    direct::approve(ctx, r.id).await
}

#[derive(Debug, Clone, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct RejectRequest {
    /// full(객실 없음) · facility(시설 문제) · other
    pub reason: String,
    /// 메모 (200자, other면 필수)
    pub memo: Option<String>,
}

/// 거절 (owner) → 재고 복구, 전액 환불 (BR-103)
pub async fn reject(
    ctx: &Ctx,
    user: &MerchantUser,
    booking_no: &str,
    req: &RejectRequest,
) -> PResult<()> {
    user.require_owner()?;
    let memo = req.memo.as_deref().map(str::trim).unwrap_or("");
    if !matches!(req.reason.as_str(), "full" | "facility" | "other")
        || memo.chars().count() > 200
        || (req.reason == "other" && memo.is_empty())
    {
        return Err(ProcessError::rule(
            422,
            "INVALID_REASON",
            "거절 사유를 골라 주세요 (기타는 메모 필수, 200자까지)",
        ));
    }
    let r = row(ctx, user, booking_no).await?;
    if r.status != "awaiting_approval" {
        return Err(state("거절할 수 있는 예약이 아니에요"));
    }
    direct::reject_with(ctx, r.id, &format!("merchant_rejected:{}", req.reason)).await
}

/// 체크인 처리 (직원도). 체크인 날 ~ 체크아웃 전날
pub async fn check_in(
    ctx: &Ctx,
    user: &MerchantUser,
    booking_no: &str,
) -> PResult<PartnerBookingDetail> {
    let r = row(ctx, user, booking_no).await?;
    if !r.can_check_in(today_kst()) {
        return Err(state(
            "체크인할 수 없어요 (확정된 예약을 체크인 날부터 체크아웃 전날까지 처리해요)",
        ));
    }
    let mut tx = ctx.pool.begin().await?;
    let n = sqlx::query(
        "UPDATE bookings SET checked_in_at = now(), checked_in_by = $2
         WHERE id = $1 AND status = 'confirmed' AND checked_in_at IS NULL AND no_show_reported_at IS NULL",
    )
    .bind(r.id)
    .bind(user.id)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if n == 0 {
        return Err(state("방금 상태가 바뀌었어요. 다시 열어 주세요"));
    }
    merchant_event(&mut tx, r.id, user, "checked_in").await?;
    tx.commit().await?;
    detail(ctx, user, booking_no).await
}

/// 노쇼 신고 (직원도). 체크인 시각 ~ 다음 날 12시. 운영자 확인 대기
pub async fn report_no_show(
    ctx: &Ctx,
    user: &MerchantUser,
    booking_no: &str,
) -> PResult<PartnerBookingDetail> {
    let r = row(ctx, user, booking_no).await?;
    if !r.can_report_no_show(Utc::now()) {
        return Err(state(
            "노쇼 신고는 체크인하지 않은 확정 예약을 체크인 시각부터 다음 날 12시까지 할 수 있어요",
        ));
    }
    let mut tx = ctx.pool.begin().await?;
    let n = sqlx::query(
        "UPDATE bookings SET no_show_reported_at = now(), no_show_reported_by = $2
         WHERE id = $1 AND status = 'confirmed' AND checked_in_at IS NULL AND no_show_reported_at IS NULL",
    )
    .bind(r.id)
    .bind(user.id)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if n == 0 {
        return Err(state("방금 상태가 바뀌었어요. 다시 열어 주세요"));
    }
    merchant_event(&mut tx, r.id, user, "no_show_reported").await?;
    tx.commit().await?;
    detail(ctx, user, booking_no).await
}

async fn merchant_event(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    booking_id: Uuid,
    user: &MerchantUser,
    reason: &str,
) -> PResult<()> {
    sqlx::query(
        "INSERT INTO booking_events (booking_id, from_status, to_status, actor_type, actor_id, reason)
         VALUES ($1, 'confirmed', 'confirmed', 'merchant', $2, $3)",
    )
    .bind(booking_id)
    .bind(user.id)
    .bind(reason)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

// ---------------------------------------------------------------- 오늘 요약

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct BookingToday {
    /// 승인 대기 건수와 가장 가까운 마감
    pub awaiting: i64,
    pub next_due_at: Option<DateTime<Utc>>,
    /// 오늘 체크인 예정(확정) 건수와 그중 처리한 수
    pub check_ins: i64,
    pub checked_in: i64,
    /// 이 가맹점에 직접 계약 숙소가 있는지 (없으면 예약 메뉴를 숨긴다)
    pub has_stay: bool,
}

pub async fn today(ctx: &Ctx, user: &MerchantUser) -> PResult<BookingToday> {
    user.require_ready()?;
    let (awaiting, next_due_at, check_ins, checked_in, has_stay): (
        i64,
        Option<DateTime<Utc>>,
        i64,
        i64,
        bool,
    ) = sqlx::query_as(
        "SELECT count(*) FILTER (WHERE b.status = 'awaiting_approval'),
                min(b.approval_due_at) FILTER (WHERE b.status = 'awaiting_approval'),
                count(*) FILTER (WHERE b.status = 'confirmed' AND (b.start_at AT TIME ZONE 'Asia/Seoul')::date = $2),
                count(*) FILTER (WHERE b.status = 'confirmed' AND (b.start_at AT TIME ZONE 'Asia/Seoul')::date = $2 AND b.checked_in_at IS NOT NULL),
                EXISTS (SELECT 1 FROM suppliers x WHERE x.merchant_id = $1 AND x.mode = 'direct')
         FROM bookings b JOIN suppliers s ON s.id = b.supplier_id
         WHERE s.merchant_id = $1 AND b.status IN ('awaiting_approval','confirmed')",
    )
    .bind(user.merchant_id)
    .bind(today_kst())
    .fetch_one(&ctx.pool)
    .await?;
    Ok(BookingToday {
        awaiting,
        next_due_at,
        check_ins,
        checked_in,
        has_stay,
    })
}

// ---------------------------------------------------------------- 객실 재고 (BR-102)

#[derive(Debug, Clone, Serialize, sqlx::FromRow, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PartnerRoom {
    pub id: Uuid,
    pub name: String,
    /// instant · approval
    pub confirm_mode: String,
    pub approval_minutes: Option<i16>,
    pub active: bool,
}

pub async fn rooms(ctx: &Ctx, user: &MerchantUser) -> PResult<Vec<PartnerRoom>> {
    user.require_ready()?;
    Ok(sqlx::query_as(
        "SELECT r.id, r.name, r.confirm_mode, r.approval_minutes, r.active
         FROM room_types r JOIN suppliers s ON s.id = r.supplier_id
         WHERE s.merchant_id = $1 AND s.mode = 'direct' ORDER BY r.name",
    )
    .bind(user.merchant_id)
    .fetch_all(&ctx.pool)
    .await?)
}

async fn own_room(ctx: &Ctx, user: &MerchantUser, room: Uuid) -> PResult<()> {
    user.require_ready()?;
    let ok: Option<(i32,)> = sqlx::query_as(
        "SELECT 1 FROM room_types r JOIN suppliers s ON s.id = r.supplier_id WHERE r.id = $1 AND s.merchant_id = $2",
    )
    .bind(room)
    .bind(user.merchant_id)
    .fetch_optional(&ctx.pool)
    .await?;
    ok.map(|_| ())
        .ok_or_else(|| ProcessError::rule(404, "NOT_FOUND", "객실을 찾을 수 없어요"))
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CalendarDay {
    pub date: NaiveDate,
    /// 요금은 운영자가 정한다 (읽기 전용)
    pub price: i64,
    pub allotment: i16,
    pub sold: i16,
    pub closed: bool,
}

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct RoomCalendar {
    pub room: PartnerRoom,
    /// YYYY-MM
    pub month: String,
    /// 오늘(KST) 전 날짜는 바꿀 수 없다
    pub today: NaiveDate,
    pub days: Vec<CalendarDay>,
}

fn month_range(month: &str) -> PResult<(NaiveDate, NaiveDate)> {
    let bad = || ProcessError::rule(422, "INVALID_MONTH", "달은 YYYY-MM 형식이에요");
    let start = NaiveDate::parse_from_str(&format!("{month}-01"), "%Y-%m-%d").map_err(|_| bad())?;
    let next = start
        .checked_add_months(chrono::Months::new(1))
        .ok_or_else(bad)?;
    Ok((start, next))
}

pub async fn calendar(
    ctx: &Ctx,
    user: &MerchantUser,
    room: Uuid,
    month: &str,
) -> PResult<RoomCalendar> {
    own_room(ctx, user, room).await?;
    let (start, next) = month_range(month)?;
    let days: Vec<CalendarDay> = sqlx::query_as(
        "SELECT stay_date AS date, price, allotment, sold, closed FROM room_rates
         WHERE room_type_id = $1 AND stay_date >= $2 AND stay_date < $3 ORDER BY stay_date",
    )
    .bind(room)
    .bind(start)
    .bind(next)
    .fetch_all(&ctx.pool)
    .await?;
    let room = rooms(ctx, user)
        .await?
        .into_iter()
        .find(|r| r.id == room)
        .ok_or_else(not_found)?;
    Ok(RoomCalendar {
        room,
        month: start.format("%Y-%m").to_string(),
        today: today_kst(),
        days,
    })
}

#[derive(Debug, Clone, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CalendarChange {
    pub date: NaiveDate,
    /// 판매할 객실 수 (이미 팔린 수보다 적게 줄일 수 없다)
    pub allotment: Option<i16>,
    /// 판매 중지
    pub closed: Option<bool>,
}

#[derive(Debug, Clone, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CalendarUpdate {
    pub changes: Vec<CalendarChange>,
}

/// 재고 수·판매 중지 바꾸기 (owner). 날짜 순서로 잠그고(예약과 같은 순서) 한 번에 반영한다
pub async fn update_calendar(
    ctx: &Ctx,
    user: &MerchantUser,
    room: Uuid,
    req: &CalendarUpdate,
) -> PResult<Vec<CalendarDay>> {
    user.require_owner()?;
    own_room(ctx, user, room).await?;
    let invalid = |m: &str| Err(ProcessError::rule(422, "INVALID_CHANGE", m));
    if req.changes.is_empty() || req.changes.len() > MAX_CALENDAR_CHANGES {
        return invalid("한 번에 1~62일을 바꿀 수 있어요");
    }
    let mut changes = req.changes.clone();
    changes.sort_by_key(|c| c.date);
    if changes.windows(2).any(|w| w[0].date == w[1].date) {
        return invalid("같은 날짜가 두 번 있어요");
    }
    let today = today_kst();
    for c in &changes {
        if c.date < today {
            return invalid("지난 날짜는 바꿀 수 없어요");
        }
        if c.allotment.is_none() && c.closed.is_none() {
            return invalid("바꿀 값이 없어요");
        }
        if c.allotment.is_some_and(|a| !(0..=999).contains(&a)) {
            return invalid("객실 수는 0~999예요");
        }
    }
    let dates: Vec<NaiveDate> = changes.iter().map(|c| c.date).collect();
    let mut tx = ctx.pool.begin().await?;
    let locked: Vec<(NaiveDate, i16)> = sqlx::query_as(
        "SELECT stay_date, sold FROM room_rates WHERE room_type_id = $1 AND stay_date = ANY($2)
         ORDER BY stay_date FOR UPDATE",
    )
    .bind(room)
    .bind(&dates)
    .fetch_all(&mut *tx)
    .await?;
    if locked.len() != dates.len() {
        return invalid("요금이 정해지지 않은 날짜가 있어요. 운영팀에 요청해 주세요");
    }
    for (c, (_, sold)) in changes.iter().zip(&locked) {
        if c.allotment.is_some_and(|a| a < *sold) {
            return Err(ProcessError::rule(
                422,
                "BELOW_SOLD",
                format!(
                    "{}은 이미 {}실이 팔려 그보다 적게 줄일 수 없어요",
                    c.date.format("%m월 %d일"),
                    sold
                ),
            ));
        }
        sqlx::query(
            "UPDATE room_rates SET allotment = COALESCE($3, allotment), closed = COALESCE($4, closed),
                    updated_by_type = 'merchant', updated_at = now()
             WHERE room_type_id = $1 AND stay_date = $2",
        )
        .bind(room)
        .bind(c.date)
        .bind(c.allotment)
        .bind(c.closed)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(sqlx::query_as(
        "SELECT stay_date AS date, price, allotment, sold, closed FROM room_rates
         WHERE room_type_id = $1 AND stay_date = ANY($2) ORDER BY stay_date",
    )
    .bind(room)
    .bind(&dates)
    .fetch_all(&ctx.pool)
    .await?)
}

// ---------------------------------------------------------------- 운영자 노쇼 확인

#[derive(Debug, Clone, Serialize, sqlx::FromRow, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct NoShowReport {
    pub booking_no: String,
    pub merchant_name: String,
    pub item_name: String,
    pub room_name: String,
    pub start_at: DateTime<Utc>,
    pub end_at: DateTime<Utc>,
    pub amount: i64,
    pub reported_at: DateTime<Utc>,
    pub reported_by_name: String,
}

const NO_SHOW_ROLES: &[Role] = &[Role::Ops, Role::Cs];

/// 확인 대기 노쇼 신고 (오래된 것부터)
pub async fn no_show_reports(
    ctx: &Ctx,
    admin: &AdminUser,
    page: &PageParams,
) -> PResult<Page<NoShowReport>> {
    admin.require(&[Role::Ops, Role::Cs, Role::Finance, Role::Viewer])?;
    let sql = counted(
        "SELECT b.booking_no, m.name AS merchant_name, b.item_name, b.option_name AS room_name, b.start_at, b.end_at,
                b.amount, b.no_show_reported_at AS reported_at, u.name AS reported_by_name
         FROM bookings b JOIN suppliers s ON s.id = b.supplier_id JOIN merchants m ON m.id = s.merchant_id
              JOIN merchant_users u ON u.id = b.no_show_reported_by
         WHERE b.no_show_reported_at IS NOT NULL AND b.no_show_decision IS NULL AND b.status = 'confirmed'
         ORDER BY b.no_show_reported_at LIMIT $1 OFFSET $2",
        "FROM bookings b",
    );
    let rows: Vec<Counted<NoShowReport>> = sqlx::query_as(&sql)
        .bind(page.size())
        .bind(page.offset())
        .fetch_all(&ctx.pool)
        .await?;
    Ok(page.wrap(rows, |r| r))
}

/// 노쇼 확인(`confirmed` → 예약 no_show, 정산 포함) 또는 아님(`rejected` → 평소처럼 이용 완료)
pub async fn decide_no_show(
    ctx: &Ctx,
    admin: &AdminUser,
    booking_no: &str,
    confirm: bool,
    memo: &str,
) -> PResult<()> {
    admin.require(NO_SHOW_ROLES)?;
    let memo = memo.trim();
    if memo.chars().count() < 2 || memo.chars().count() > 200 {
        return Err(ProcessError::rule(
            422,
            "INVALID_REASON",
            "확인 내용을 2~200자로 적어 주세요",
        ));
    }
    let mut tx = ctx.pool.begin().await?;
    let row: Option<(Uuid, String, Option<DateTime<Utc>>, Option<String>)> = sqlx::query_as(
        "SELECT id, status, no_show_reported_at, no_show_decision FROM bookings WHERE booking_no = $1 FOR UPDATE",
    )
    .bind(booking_no)
    .fetch_optional(&mut *tx)
    .await?;
    let Some((id, status, reported, decision)) = row else {
        return Err(not_found());
    };
    if reported.is_none() || decision.is_some() || status != "confirmed" {
        return Err(state("확인할 노쇼 신고가 없어요"));
    }
    sqlx::query(
        "UPDATE bookings SET no_show_decision = $2, no_show_decided_at = now(), no_show_decided_by = $3,
                status = CASE WHEN $2 = 'confirmed' THEN 'no_show' ELSE status END
         WHERE id = $1",
    )
    .bind(id)
    .bind(if confirm { "confirmed" } else { "rejected" })
    .bind(admin.id)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "INSERT INTO booking_events (booking_id, from_status, to_status, actor_type, actor_id, reason)
         VALUES ($1, 'confirmed', $2, 'admin', $3, $4)",
    )
    .bind(id)
    .bind(if confirm { "no_show" } else { "confirmed" })
    .bind(admin.id)
    .bind(if confirm {
        "no_show_confirmed"
    } else {
        "no_show_rejected"
    })
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    audit(
        ctx,
        admin.id,
        if confirm {
            "booking.no_show_confirm"
        } else {
            "booking.no_show_reject"
        },
        "booking",
        booking_no,
        serde_json::json!({ "memo": memo }),
    )
    .await?;
    // 노쇼가 아니면 체크아웃이 지난 예약은 바로 이용 완료로
    if !confirm {
        bookings::complete_finished(ctx).await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn month_and_kst() {
        assert_eq!(
            month_range("2026-12").unwrap(),
            (
                NaiveDate::from_ymd_opt(2026, 12, 1).unwrap(),
                NaiveDate::from_ymd_opt(2027, 1, 1).unwrap()
            )
        );
        assert!(month_range("2026-13").is_err());
        let d = NaiveDate::from_ymd_opt(2026, 12, 20).unwrap();
        assert_eq!(kst_at(d, 12).to_rfc3339(), "2026-12-20T03:00:00+00:00");
    }
}
