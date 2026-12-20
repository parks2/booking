//! 가맹점 알림: 이벤트별 채널(팝업·문자)·방해 금지·팝업 미확인 문자 전환, 알림 번호, 운영자 수동 안내
//! (08-partner-admin BR-110·111·112·114·115).
//!
//! 안내 한 건은 `partner_notices` 한 행이고, 문자는 확인된 알림 번호마다 `notifications` 한 행(M-17~22)이다.
//! 문자 문구는 안내 제목·본문을 발송 시점에 읽어 조립하므로 `notifications.variables`에는 안내 ID만 남는다.
use super::admin_auth::{audit, AdminUser, Role};
use super::paging::{counted, Counted, Page, PageParams};
use super::partner_auth::MerchantUser;
use super::{auth, notifications, Ctx, PResult, ProcessError};
use chrono::{DateTime, NaiveTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{Postgres, Transaction};
use std::net::IpAddr;
use uuid::Uuid;

pub const EVENTS: [&str; 6] = [
    "booking_new_approval",
    "booking_new_confirmed",
    "booking_cancelled",
    "checkin_tomorrow",
    "approval_due_soon",
    "admin_notice",
];

/// 가맹점당 알림 번호 최대 개수 (BR-115)
pub const MAX_CONTACTS: i64 = 3;
/// 같은 안내를 다시 보낼 때 확인을 묻는 시간 (BR-114)
const DUPLICATE_WINDOW_MIN: i32 = 10;
/// 승인 마감 몇 분 전에 다시 알리나 (M-21)
const DUE_SOON_MIN: i32 = 10;

/// 놓치면 고객 예약이 자동 취소되는 안내: 설정과 관계없이 문자도 보내고 방해 금지도 무시한다 (BR-111)
pub fn sms_forced(event: &str) -> bool {
    matches!(event, "booking_new_approval" | "approval_due_soon")
}

fn template(event: &str) -> &'static str {
    match event {
        "booking_new_approval" => "M-17",
        "booking_new_confirmed" => "M-18",
        "booking_cancelled" => "M-19",
        "checkin_tomorrow" => "M-20",
        "approval_due_soon" => "M-21",
        _ => "M-22",
    }
}

#[derive(Debug, Clone, sqlx::FromRow)]
struct Setting {
    popup: bool,
    sms: bool,
    escalate_after_min: Option<i16>,
    quiet_from: Option<NaiveTime>,
    quiet_to: Option<NaiveTime>,
}

fn default_setting(event: &str) -> Setting {
    Setting {
        popup: true,
        sms: sms_forced(event),
        escalate_after_min: None,
        quiet_from: None,
        quiet_to: None,
    }
}

async fn load_setting(
    exec: &mut sqlx::PgConnection,
    merchant_id: Uuid,
    event: &str,
) -> PResult<Setting> {
    let row: Option<Setting> = sqlx::query_as(
        "SELECT popup, sms, escalate_after_min, quiet_from, quiet_to FROM partner_notify_settings WHERE merchant_id = $1 AND event = $2",
    )
    .bind(merchant_id)
    .bind(event)
    .fetch_optional(exec)
    .await?;
    Ok(row.unwrap_or_else(|| default_setting(event)))
}

/// 방해 금지 시간이면 끝나는 시각 (승인 필요 건은 무시, BR-111)
fn not_before(event: &str, s: &Setting, now: DateTime<Utc>) -> Option<DateTime<Utc>> {
    if sms_forced(event) {
        return None;
    }
    match (s.quiet_from, s.quiet_to) {
        (Some(f), Some(t)) => domain::time::quiet_window_resume(now, f, t),
        _ => None,
    }
}

/// 확인된 알림 번호마다 문자 한 통. 첫 번째 알림 ID를 돌려준다
async fn send_sms(
    tx: &mut Transaction<'_, Postgres>,
    merchant_id: Uuid,
    notice_id: Uuid,
    event: &str,
    when: Option<DateTime<Utc>>,
) -> PResult<(usize, Option<Uuid>)> {
    let contacts: Vec<(Uuid,)> = sqlx::query_as(
        "SELECT id FROM partner_contacts WHERE merchant_id = $1 AND active AND verified_at IS NOT NULL AND phone_enc IS NOT NULL
         ORDER BY created_at",
    )
    .bind(merchant_id)
    .fetch_all(&mut **tx)
    .await?;
    let mut first = None;
    let mut count = 0;
    for (contact_id,) in contacts {
        if let Some(id) =
            notifications::enqueue_partner_sms(tx, template(event), notice_id, contact_id, when)
                .await?
        {
            first.get_or_insert(id);
            count += 1;
        }
    }
    Ok((count, first))
}

async fn has_contacts(tx: &mut Transaction<'_, Postgres>, merchant_id: Uuid) -> PResult<bool> {
    let (n,): (i64,) = sqlx::query_as(
        "SELECT count(*) FROM partner_contacts WHERE merchant_id = $1 AND active AND verified_at IS NOT NULL AND phone_enc IS NOT NULL",
    )
    .bind(merchant_id)
    .fetch_one(&mut **tx)
    .await?;
    Ok(n > 0)
}

pub struct Sent {
    pub notice_id: Uuid,
    pub sms_count: usize,
}

#[allow(clippy::too_many_arguments)]
async fn insert_notice(
    tx: &mut Transaction<'_, Postgres>,
    merchant_id: Uuid,
    booking_id: Option<Uuid>,
    event: &str,
    title: &str,
    body: &str,
    popup: bool,
    sms: bool,
    sent_by_admin: Option<Uuid>,
    when: Option<DateTime<Utc>>,
) -> PResult<Sent> {
    // 문자를 받을 번호가 없으면 팝업으로라도 남긴다
    let sms_on = sms && has_contacts(tx, merchant_id).await?;
    let popup_on = popup || !sms_on;
    let id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO partner_notices (id, merchant_id, booking_id, event, title, body, via_popup, via_sms, sent_by_admin)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
    )
    .bind(id)
    .bind(merchant_id)
    .bind(booking_id)
    .bind(event)
    .bind(title)
    .bind(body)
    .bind(popup_on)
    .bind(sms_on)
    .bind(sent_by_admin)
    .execute(&mut **tx)
    .await?;
    let mut sms_count = 0;
    if sms_on {
        let (count, first) = send_sms(tx, merchant_id, id, event, when).await?;
        sms_count = count;
        sqlx::query("UPDATE partner_notices SET sms_notification_id = $2 WHERE id = $1")
            .bind(id)
            .bind(first)
            .execute(&mut **tx)
            .await?;
    }
    Ok(Sent {
        notice_id: id,
        sms_count,
    })
}

/// 시스템 이벤트 안내: 가맹점 설정대로 팝업·문자 (BR-110·111)
pub async fn notify(
    tx: &mut Transaction<'_, Postgres>,
    merchant_id: Uuid,
    booking_id: Option<Uuid>,
    event: &str,
    title: &str,
    body: &str,
) -> PResult<Sent> {
    let s = load_setting(tx, merchant_id, event).await?;
    let sms = s.sms || sms_forced(event);
    let when = not_before(event, &s, Utc::now());
    insert_notice(
        tx,
        merchant_id,
        booking_id,
        event,
        title,
        body,
        s.popup,
        sms,
        None,
        when,
    )
    .await
}

#[derive(sqlx::FromRow)]
struct BookingBrief {
    merchant_id: Option<Uuid>,
    option_name: String,
    start_at: DateTime<Utc>,
    end_at: DateTime<Utc>,
    guest_name: Option<String>,
}

async fn booking_brief(
    exec: &mut sqlx::PgConnection,
    booking_id: Uuid,
) -> PResult<Option<BookingBrief>> {
    Ok(sqlx::query_as(
        "SELECT s.merchant_id, b.option_name, b.start_at, b.end_at, b.guest_name
         FROM bookings b JOIN suppliers s ON s.id = b.supplier_id WHERE b.id = $1",
    )
    .bind(booking_id)
    .fetch_optional(exec)
    .await?)
}

fn booking_line(b: &BookingBrief) -> String {
    format!(
        "{} {} {}님",
        b.option_name,
        super::bookings::period_text(b.start_at, b.end_at),
        super::direct::mask_name(b.guest_name.as_deref().unwrap_or(""))
    )
}

/// 직접 계약 예약이 취소됐을 때 가맹점에 알린다 (M-19). 가맹점과 연결되지 않은 공급사면 아무것도 안 한다
pub async fn booking_cancelled(
    tx: &mut Transaction<'_, Postgres>,
    booking_id: Uuid,
    why: &str,
) -> PResult<()> {
    let Some(b) = booking_brief(tx, booking_id).await? else {
        return Ok(());
    };
    let Some(merchant_id) = b.merchant_id else {
        return Ok(());
    };
    notify(
        tx,
        merchant_id,
        Some(booking_id),
        "booking_cancelled",
        "예약 취소",
        &format!("{} · {why}", booking_line(&b)),
    )
    .await?;
    Ok(())
}

// ---------------------------------------------------------------------
// 스케줄
// ---------------------------------------------------------------------

/// 스케줄 `partner_notices.escalate` (1분): 팝업만 켠 안내를 정한 시간 안에 아무도 확인하지 않으면 문자로 (BR-110)
pub async fn escalate(ctx: &Ctx) -> PResult<usize> {
    let due: Vec<(Uuid,)> = sqlx::query_as(
        "SELECT n.id FROM partner_notices n
           JOIN partner_notify_settings s ON s.merchant_id = n.merchant_id AND s.event = n.event
         WHERE n.via_popup AND NOT n.via_sms AND n.popup_acked_at IS NULL AND n.escalated_at IS NULL
           AND s.escalate_after_min IS NOT NULL
           AND n.created_at <= now() - make_interval(mins => s.escalate_after_min::int)
           AND n.created_at > now() - interval '1 day'
         ORDER BY n.created_at LIMIT 100",
    )
    .fetch_all(&ctx.pool)
    .await?;
    let mut done = 0;
    for (id,) in due {
        let mut tx = ctx.pool.begin().await?;
        let row: Option<(Uuid, String)> = sqlx::query_as(
            "SELECT merchant_id, event FROM partner_notices
             WHERE id = $1 AND popup_acked_at IS NULL AND escalated_at IS NULL FOR UPDATE SKIP LOCKED",
        )
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?;
        let Some((merchant_id, event)) = row else {
            continue;
        };
        let s = load_setting(&mut tx, merchant_id, &event).await?;
        let when = not_before(&event, &s, Utc::now());
        let (_, first) = send_sms(&mut tx, merchant_id, id, &event, when).await?;
        sqlx::query(
            "UPDATE partner_notices SET escalated_at = now(), sms_notification_id = COALESCE(sms_notification_id, $2) WHERE id = $1",
        )
        .bind(id)
        .bind(first)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        done += 1;
    }
    Ok(done)
}

/// 스케줄 `bookings.approval_due_soon` (1분): 승인 마감 10분 전 한 번 더 (M-21, 문자 강제 BR-111).
/// 승인 요청 안내가 나간 지 5분이 안 됐으면(승인 시간이 짧은 객실) 건너뛴다
pub async fn approval_due_soon(ctx: &Ctx) -> PResult<usize> {
    let due: Vec<(Uuid,)> = sqlx::query_as(
        "SELECT b.id FROM bookings b
         WHERE b.status = 'awaiting_approval' AND b.approval_due_at > now()
           AND b.approval_due_at <= now() + make_interval(mins => $1)
           AND EXISTS (SELECT 1 FROM partner_notices p WHERE p.booking_id = b.id AND p.event = 'booking_new_approval'
                         AND p.created_at <= now() - interval '5 minutes')
           AND NOT EXISTS (SELECT 1 FROM partner_notices p WHERE p.booking_id = b.id AND p.event = 'approval_due_soon')
         ORDER BY b.approval_due_at LIMIT 100",
    )
    .bind(DUE_SOON_MIN)
    .fetch_all(&ctx.pool)
    .await?;
    let mut done = 0;
    for (booking_id,) in due {
        let mut tx = ctx.pool.begin().await?;
        let row: Option<(DateTime<Utc>,)> = sqlx::query_as(
            "SELECT approval_due_at FROM bookings b WHERE id = $1 AND status = 'awaiting_approval' AND approval_due_at > now()
               AND NOT EXISTS (SELECT 1 FROM partner_notices p WHERE p.booking_id = b.id AND p.event = 'approval_due_soon')
             FOR UPDATE",
        )
        .bind(booking_id)
        .fetch_optional(&mut *tx)
        .await?;
        let Some((due_at,)) = row else { continue };
        let Some(b) = booking_brief(&mut tx, booking_id).await? else {
            continue;
        };
        let Some(merchant_id) = b.merchant_id else {
            continue;
        };
        let left = ((due_at - Utc::now()).num_seconds() as f64 / 60.0)
            .ceil()
            .max(1.0) as i64;
        notify(
            &mut tx,
            merchant_id,
            Some(booking_id),
            "approval_due_soon",
            "승인 마감 임박",
            &format!(
                "{} · {left}분 안에 승인하지 않으면 자동 취소돼요",
                booking_line(&b)
            ),
        )
        .await?;
        tx.commit().await?;
        done += 1;
    }
    Ok(done)
}

/// 스케줄 `partner.checkin_summary` (매일 18시 KST): 내일 체크인 요약을 가맹점마다 한 건 (M-20). 같은 날 두 번 돌아도 한 번만
pub async fn checkin_tomorrow(ctx: &Ctx, now: DateTime<Utc>) -> PResult<usize> {
    let today_start = domain::time::kst_day_start(now);
    let tomorrow = today_start + chrono::Duration::days(1);
    let rows: Vec<(Uuid, String, Option<String>)> = sqlx::query_as(
        "SELECT s.merchant_id, b.option_name, b.guest_name FROM bookings b JOIN suppliers s ON s.id = b.supplier_id
         WHERE b.status = 'confirmed' AND s.merchant_id IS NOT NULL AND b.start_at >= $1 AND b.start_at < $1 + interval '1 day'
           AND NOT EXISTS (SELECT 1 FROM partner_notices p WHERE p.merchant_id = s.merchant_id AND p.event = 'checkin_tomorrow'
                             AND p.created_at >= $2)
         ORDER BY s.merchant_id, b.start_at, b.booking_no",
    )
    .bind(tomorrow)
    .bind(today_start)
    .fetch_all(&ctx.pool)
    .await?;
    let mut groups: Vec<(Uuid, Vec<String>)> = Vec::new();
    for (m, option, guest) in rows {
        let line = format!(
            "{option} {}님",
            super::direct::mask_name(guest.as_deref().unwrap_or(""))
        );
        match groups.last_mut() {
            Some((last, lines)) if *last == m => lines.push(line),
            _ => groups.push((m, vec![line])),
        }
    }
    let date = domain::time::kst_date(tomorrow).format("%m.%d").to_string();
    let mut done = 0;
    for (merchant_id, lines) in groups {
        let mut tx = ctx.pool.begin().await?;
        // 가맹점마다 하루 한 번 (같은 가맹점 동시 실행 방지)
        sqlx::query("SELECT pg_advisory_xact_lock(hashtext('checkin-summary:' || $1::text))")
            .bind(merchant_id)
            .execute(&mut *tx)
            .await?;
        let (exists,): (bool,) = sqlx::query_as(
            "SELECT EXISTS (SELECT 1 FROM partner_notices WHERE merchant_id = $1 AND event = 'checkin_tomorrow' AND created_at >= $2)",
        )
        .bind(merchant_id)
        .bind(today_start)
        .fetch_one(&mut *tx)
        .await?;
        if exists {
            continue;
        }
        let shown: Vec<&str> = lines.iter().take(5).map(String::as_str).collect();
        let mut body = shown.join(", ");
        if lines.len() > shown.len() {
            body.push_str(&format!(" 외 {}건", lines.len() - shown.len()));
        }
        notify(
            &mut tx,
            merchant_id,
            None,
            "checkin_tomorrow",
            &format!("내일({date}) 체크인 {}건", lines.len()),
            &body,
        )
        .await?;
        tx.commit().await?;
        done += 1;
    }
    Ok(done)
}

// ---------------------------------------------------------------------
// 가맹점 API: 알림 설정 (대표)
// ---------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct EventSetting {
    /// booking_new_approval · booking_new_confirmed · booking_cancelled · checkin_tomorrow · approval_due_soon · admin_notice
    pub event: String,
    pub popup: bool,
    pub sms: bool,
    /// 팝업만 켰을 때, 몇 분 안에 아무도 확인하지 않으면 문자로 (1~60, 없으면 안 함)
    pub escalate_after_min: Option<i16>,
    /// 설정과 관계없이 문자도 나가는 이벤트 (BR-111) — 응답에만
    #[serde(default)]
    pub sms_forced: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct NotifySettings {
    pub events: Vec<EventSetting>,
    /// 문자 방해 금지 시작 (KST "HH:MM", 없으면 안 씀). 승인 필요·마감 임박 문자는 무시
    pub quiet_from: Option<String>,
    pub quiet_to: Option<String>,
    /// 확인된 알림 번호 수 (0이면 문자가 나가지 않음) — 응답에만
    #[serde(default)]
    pub contact_count: i64,
}

fn invalid(msg: &str) -> ProcessError {
    ProcessError::rule(422, "INVALID_SETTING", msg)
}

pub async fn get_settings(ctx: &Ctx, user: &MerchantUser) -> PResult<NotifySettings> {
    user.require_owner()?;
    user.require_ready()?;
    let rows: Vec<(String, bool, bool, Option<i16>, Option<NaiveTime>, Option<NaiveTime>)> =
        sqlx::query_as(
            "SELECT event, popup, sms, escalate_after_min, quiet_from, quiet_to FROM partner_notify_settings WHERE merchant_id = $1",
        )
        .bind(user.merchant_id)
        .fetch_all(&ctx.pool)
        .await?;
    let mut quiet = (None, None);
    let events = EVENTS
        .iter()
        .map(|e| {
            let s = rows
                .iter()
                .find(|r| r.0 == *e)
                .map(|r| {
                    if r.4.is_some() {
                        quiet = (r.4, r.5);
                    }
                    Setting {
                        popup: r.1,
                        sms: r.2,
                        escalate_after_min: r.3,
                        quiet_from: r.4,
                        quiet_to: r.5,
                    }
                })
                .unwrap_or_else(|| default_setting(e));
            EventSetting {
                event: e.to_string(),
                popup: s.popup,
                sms: s.sms || sms_forced(e),
                escalate_after_min: s.escalate_after_min,
                sms_forced: sms_forced(e),
            }
        })
        .collect();
    let (contact_count,): (i64,) = sqlx::query_as(
        "SELECT count(*) FROM partner_contacts WHERE merchant_id = $1 AND active AND verified_at IS NOT NULL",
    )
    .bind(user.merchant_id)
    .fetch_one(&ctx.pool)
    .await?;
    Ok(NotifySettings {
        events,
        quiet_from: quiet.0.map(|t| t.format("%H:%M").to_string()),
        quiet_to: quiet.1.map(|t| t.format("%H:%M").to_string()),
        contact_count,
    })
}

fn parse_hm(s: &str) -> PResult<NaiveTime> {
    NaiveTime::parse_from_str(s.trim(), "%H:%M")
        .map_err(|_| invalid("방해 금지 시간은 00:00 형식으로 적어 주세요"))
}

pub async fn update_settings(
    ctx: &Ctx,
    user: &MerchantUser,
    input: &NotifySettings,
) -> PResult<NotifySettings> {
    user.require_owner()?;
    user.require_ready()?;
    let quiet = match (
        input.quiet_from.as_deref().filter(|s| !s.trim().is_empty()),
        input.quiet_to.as_deref().filter(|s| !s.trim().is_empty()),
    ) {
        (None, None) => None,
        (Some(f), Some(t)) => {
            let (f, t) = (parse_hm(f)?, parse_hm(t)?);
            if f == t {
                return Err(invalid("방해 금지 시작과 끝이 같아요"));
            }
            Some((f, t))
        }
        _ => return Err(invalid("방해 금지 시작과 끝을 함께 정해 주세요")),
    };
    let mut seen = std::collections::HashSet::new();
    for e in &input.events {
        if !EVENTS.contains(&e.event.as_str()) || !seen.insert(e.event.as_str()) {
            return Err(invalid("알 수 없는 안내 종류예요"));
        }
        let sms = e.sms || sms_forced(&e.event);
        if !e.popup && !sms {
            return Err(invalid("안내마다 팝업이나 문자 중 하나는 켜 주세요"));
        }
        if let Some(m) = e.escalate_after_min {
            if !(1..=60).contains(&m) {
                return Err(invalid("문자 전환 시간은 1~60분이에요"));
            }
            if !e.popup || sms {
                return Err(invalid("문자 전환은 팝업만 켠 안내에만 쓸 수 있어요"));
            }
        }
    }
    let mut tx = ctx.pool.begin().await?;
    for ev in EVENTS {
        let e = input.events.iter().find(|x| x.event == ev);
        let (popup, sms, esc) = match e {
            Some(e) => (e.popup, e.sms || sms_forced(ev), e.escalate_after_min),
            None => {
                let s = load_setting(&mut tx, user.merchant_id, ev).await?;
                (s.popup, s.sms, s.escalate_after_min)
            }
        };
        sqlx::query(
            "INSERT INTO partner_notify_settings (merchant_id, event, popup, sms, escalate_after_min, quiet_from, quiet_to, updated_by, updated_at)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, now())
             ON CONFLICT (merchant_id, event) DO UPDATE SET popup = $3, sms = $4, escalate_after_min = $5, quiet_from = $6, quiet_to = $7,
                updated_by = $8, updated_at = now()",
        )
        .bind(user.merchant_id)
        .bind(ev)
        .bind(popup)
        .bind(sms)
        .bind(esc)
        .bind(quiet.map(|q| q.0))
        .bind(quiet.map(|q| q.1))
        .bind(user.id)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    get_settings(ctx, user).await
}

// ---------------------------------------------------------------------
// 가맹점 API: 알림 번호 (대표, BR-115)
// ---------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, sqlx::FromRow, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PartnerContact {
    pub id: Uuid,
    pub name: String,
    pub phone_masked: String,
    /// 인증번호를 확인했는지 (확인 전에는 문자가 나가지 않음)
    pub verified: bool,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct NewContact {
    /// 받는 분 이름·역할 (예: 대표 휴대폰, 프런트)
    pub name: String,
    pub phone: String,
}

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ContactStarted {
    pub id: Uuid,
    pub phone_masked: String,
    /// 인증번호 유효 시간(초)
    pub expires_in: i64,
    pub resend_after: i64,
}

pub async fn list_contacts(ctx: &Ctx, user: &MerchantUser) -> PResult<Vec<PartnerContact>> {
    user.require_owner()?;
    user.require_ready()?;
    Ok(sqlx::query_as(
        "SELECT id, name, phone_masked, verified_at IS NOT NULL AS verified, created_at FROM partner_contacts
         WHERE merchant_id = $1 AND active ORDER BY verified_at IS NULL, created_at",
    )
    .bind(user.merchant_id)
    .fetch_all(&ctx.pool)
    .await?)
}

async fn verified_count(tx: &mut Transaction<'_, Postgres>, merchant_id: Uuid) -> PResult<i64> {
    let (n,): (i64,) = sqlx::query_as(
        "SELECT count(*) FROM partner_contacts WHERE merchant_id = $1 AND active AND verified_at IS NOT NULL",
    )
    .bind(merchant_id)
    .fetch_one(&mut **tx)
    .await?;
    Ok(n)
}

fn limit_reached() -> ProcessError {
    ProcessError::rule(
        409,
        "CONTACT_LIMIT",
        "알림 번호는 3개까지 등록할 수 있어요. 쓰지 않는 번호를 먼저 지워 주세요",
    )
}

/// 번호를 받아 그 번호로 인증번호를 보낸다. 확인(`verify_contact`)해야 문자가 나간다. 같은 번호를 다시 넣으면 인증을 새로 보낸다
pub async fn start_contact(
    ctx: &Ctx,
    user: &MerchantUser,
    input: &NewContact,
    ip: Option<IpAddr>,
) -> PResult<ContactStarted> {
    user.require_owner()?;
    user.require_ready()?;
    let name = input.name.trim();
    if name.is_empty() || name.chars().count() > 30 {
        return Err(ProcessError::rule(
            422,
            "INVALID_NAME",
            "이름은 1~30자로 적어 주세요",
        ));
    }
    let phone = domain::phone::Phone::parse(&input.phone)
        .map_err(|e| ProcessError::rule(422, "INVALID_PHONE", e.to_string()))?;
    let hash = ctx.crypto.hash(phone.as_str());
    {
        let mut tx = ctx.pool.begin().await?;
        let existing: Option<(bool,)> = sqlx::query_as(
            "SELECT active AND verified_at IS NOT NULL FROM partner_contacts WHERE merchant_id = $1 AND phone_hash = $2",
        )
        .bind(user.merchant_id)
        .bind(&hash)
        .fetch_optional(&mut *tx)
        .await?;
        if matches!(existing, Some((true,))) {
            return Err(ProcessError::rule(
                409,
                "CONTACT_EXISTS",
                "이미 등록된 번호예요",
            ));
        }
        if verified_count(&mut tx, user.merchant_id).await? >= MAX_CONTACTS {
            return Err(limit_reached());
        }
    }
    let sent = auth::send_otp_from(ctx, &phone, auth::Purpose::PartnerContact, ip).await?;
    let id: (Uuid,) = sqlx::query_as(
        "INSERT INTO partner_contacts (id, merchant_id, name, phone_enc, phone_hash, phone_masked, active, verification_id, verified_at, created_by)
         VALUES ($1, $2, $3, $4, $5, $6, true, $7, NULL, $8)
         ON CONFLICT (merchant_id, phone_hash) DO UPDATE SET name = $3, phone_enc = $4, phone_masked = $6, active = true,
            verification_id = $7, verified_at = NULL, created_by = $8, updated_at = now()
         RETURNING id",
    )
    .bind(Uuid::now_v7())
    .bind(user.merchant_id)
    .bind(name)
    .bind(ctx.crypto.encrypt_str(phone.as_str()))
    .bind(&hash)
    .bind(phone.masked())
    .bind(sent.verification_id)
    .bind(user.id)
    .fetch_one(&ctx.pool)
    .await?;
    Ok(ContactStarted {
        id: id.0,
        phone_masked: phone.masked(),
        expires_in: auth::OTP_TTL_SECS,
        resend_after: auth::RESEND_AFTER_SECS,
    })
}

fn contact_not_found() -> ProcessError {
    ProcessError::rule(404, "NOT_FOUND", "알림 번호를 찾을 수 없어요")
}

/// 받은 인증번호 확인 → 그때부터 이 번호로 가맹점 안내 문자가 나간다
pub async fn verify_contact(
    ctx: &Ctx,
    user: &MerchantUser,
    contact_id: Uuid,
    code: &str,
) -> PResult<PartnerContact> {
    user.require_owner()?;
    user.require_ready()?;
    let row: Option<(Option<Uuid>, Vec<u8>, bool)> = sqlx::query_as(
        "SELECT verification_id, phone_hash, verified_at IS NOT NULL FROM partner_contacts
         WHERE id = $1 AND merchant_id = $2 AND active",
    )
    .bind(contact_id)
    .bind(user.merchant_id)
    .fetch_optional(&ctx.pool)
    .await?;
    let Some((Some(verification_id), phone_hash, verified)) = row else {
        return Err(contact_not_found());
    };
    if verified {
        return Err(ProcessError::rule(
            409,
            "ALREADY_VERIFIED",
            "이미 확인된 번호예요",
        ));
    }
    let v = auth::verify_otp(ctx, verification_id, code).await?;
    if v.purpose != auth::Purpose::PartnerContact || v.phone_hash != phone_hash {
        return Err(ProcessError::rule(
            400,
            "OTP_INVALID",
            "인증번호가 맞지 않아요",
        ));
    }
    let mut tx = ctx.pool.begin().await?;
    // 가맹점 단위로 차례로: 동시에 확인해도 3개를 넘지 않게
    sqlx::query("SELECT pg_advisory_xact_lock(hashtext('partner-contacts:' || $1::text))")
        .bind(user.merchant_id)
        .execute(&mut *tx)
        .await?;
    if verified_count(&mut tx, user.merchant_id).await? >= MAX_CONTACTS {
        return Err(limit_reached());
    }
    let c: Option<PartnerContact> = sqlx::query_as(
        "UPDATE partner_contacts SET verified_at = now(), verification_id = NULL, updated_at = now()
         WHERE id = $1 AND merchant_id = $2 AND active AND verification_id = $3 AND verified_at IS NULL
         RETURNING id, name, phone_masked, true AS verified, created_at",
    )
    .bind(contact_id)
    .bind(user.merchant_id)
    .bind(verification_id)
    .fetch_optional(&mut *tx)
    .await?;
    let c = c.ok_or_else(contact_not_found)?;
    tx.commit().await?;
    Ok(c)
}

/// 알림 번호 지우기: 바로 문자 대상에서 빠지고 번호 원문은 지운다 (해시·마스킹만 남김)
pub async fn remove_contact(ctx: &Ctx, user: &MerchantUser, contact_id: Uuid) -> PResult<()> {
    user.require_owner()?;
    user.require_ready()?;
    let n = sqlx::query(
        "UPDATE partner_contacts SET active = false, phone_enc = NULL, verification_id = NULL, updated_at = now()
         WHERE id = $1 AND merchant_id = $2 AND active",
    )
    .bind(contact_id)
    .bind(user.merchant_id)
    .execute(&ctx.pool)
    .await?
    .rows_affected();
    if n == 0 {
        return Err(contact_not_found());
    }
    Ok(())
}

// ---------------------------------------------------------------------
// 운영 어드민: 수동 안내 (BR-114)
// ---------------------------------------------------------------------

const ADMIN_NOTICE_ROLES: &[Role] = &[Role::Ops, Role::Cs];
pub const ADMIN_NOTICE_TITLE: &str = "운영팀 안내";

#[derive(Debug, Clone, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AdminNoticeInput {
    /// 관련 예약 (그 가맹점 예약이어야 함)
    pub booking_no: Option<String>,
    /// 안내 내용 (2~200자, 고정 제목 "운영팀 안내" 아래에 붙음)
    pub memo: String,
    pub popup: bool,
    pub sms: bool,
    /// 10분 안에 같은 안내를 보냈어도 보낸다 (`DUPLICATE_NOTICE` 확인 후)
    #[serde(default)]
    pub force: bool,
}

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AdminNoticeSent {
    pub id: Uuid,
    pub via_popup: bool,
    pub via_sms: bool,
    /// 문자를 보낸 알림 번호 수 (0이면 확인된 번호가 없어 팝업만)
    pub sms_count: i64,
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AdminPartnerNotice {
    pub id: Uuid,
    pub event: String,
    pub title: String,
    pub body: String,
    pub booking_no: Option<String>,
    pub via_popup: bool,
    pub via_sms: bool,
    /// 팝업 미확인으로 문자 전환한 시각
    pub escalated_at: Option<DateTime<Utc>>,
    pub acked_at: Option<DateTime<Utc>>,
    pub acked_by_name: Option<String>,
    /// 보낸 운영자 (수동 안내만)
    pub sent_by_email: Option<String>,
    /// 이 안내로 나간 문자 수
    pub sms_count: i64,
    pub created_at: DateTime<Utc>,
}

pub async fn send_admin_notice(
    ctx: &Ctx,
    admin: &AdminUser,
    merchant_id: Uuid,
    input: &AdminNoticeInput,
) -> PResult<AdminNoticeSent> {
    admin.require(ADMIN_NOTICE_ROLES)?;
    let memo = input.memo.trim();
    let len = memo.chars().count();
    if !(2..=200).contains(&len) {
        return Err(ProcessError::rule(
            422,
            "INVALID_MEMO",
            "안내 내용을 2~200자로 적어 주세요",
        ));
    }
    if !input.popup && !input.sms {
        return Err(ProcessError::rule(
            422,
            "INVALID_CHANNEL",
            "팝업이나 문자 중 하나는 골라 주세요",
        ));
    }
    let mut tx = ctx.pool.begin().await?;
    let exists: Option<(Uuid,)> =
        sqlx::query_as("SELECT id FROM merchants WHERE id = $1 FOR UPDATE")
            .bind(merchant_id)
            .fetch_optional(&mut *tx)
            .await?;
    if exists.is_none() {
        return Err(ProcessError::rule(
            404,
            "NOT_FOUND",
            "가맹점을 찾을 수 없어요",
        ));
    }
    let booking_id = match input
        .booking_no
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        None => None,
        Some(no) => {
            let b: Option<(Uuid,)> = sqlx::query_as(
                "SELECT b.id FROM bookings b JOIN suppliers s ON s.id = b.supplier_id WHERE b.booking_no = $1 AND s.merchant_id = $2",
            )
            .bind(no)
            .bind(merchant_id)
            .fetch_optional(&mut *tx)
            .await?;
            Some(
                b.ok_or_else(|| {
                    ProcessError::rule(422, "INVALID_BOOKING", "이 가맹점의 예약번호가 아니에요")
                })?
                .0,
            )
        }
    };
    if !input.force {
        let (dup,): (bool,) = sqlx::query_as(
            "SELECT EXISTS (SELECT 1 FROM partner_notices WHERE merchant_id = $1 AND event = 'admin_notice'
                AND booking_id IS NOT DISTINCT FROM $2 AND body = $3 AND created_at > now() - make_interval(mins => $4))",
        )
        .bind(merchant_id)
        .bind(booking_id)
        .bind(memo)
        .bind(DUPLICATE_WINDOW_MIN)
        .fetch_one(&mut *tx)
        .await?;
        if dup {
            return Err(ProcessError::rule(
                409,
                "DUPLICATE_NOTICE",
                "10분 안에 같은 안내를 보냈어요. 그래도 보낼까요?",
            ));
        }
    }
    let s = load_setting(&mut tx, merchant_id, "admin_notice").await?;
    let when = not_before("admin_notice", &s, Utc::now());
    let sent = insert_notice(
        &mut tx,
        merchant_id,
        booking_id,
        "admin_notice",
        ADMIN_NOTICE_TITLE,
        memo,
        input.popup,
        input.sms,
        Some(admin.id),
        when,
    )
    .await?;
    let (via_popup, via_sms): (bool, bool) =
        sqlx::query_as("SELECT via_popup, via_sms FROM partner_notices WHERE id = $1")
            .bind(sent.notice_id)
            .fetch_one(&mut *tx)
            .await?;
    tx.commit().await?;
    audit(
        ctx,
        admin.id,
        "merchant.partner_notice",
        "merchant",
        &merchant_id.to_string(),
        serde_json::json!({
            "noticeId": sent.notice_id,
            "bookingNo": input.booking_no,
            "popup": via_popup,
            "sms": sent.sms_count,
            "force": input.force,
        }),
    )
    .await?;
    Ok(AdminNoticeSent {
        id: sent.notice_id,
        via_popup,
        via_sms,
        sms_count: sent.sms_count as i64,
    })
}

/// 가맹점에 보낸 안내 기록 (시스템·운영자 모두, 최근부터)
pub async fn admin_list_notices(
    ctx: &Ctx,
    admin: &AdminUser,
    merchant_id: Uuid,
    page: &PageParams,
) -> PResult<Page<AdminPartnerNotice>> {
    admin.require(&[Role::Ops, Role::Cs, Role::Viewer])?;
    let sql = counted(
        "SELECT n.id, n.event, n.title, n.body, b.booking_no, n.via_popup, n.via_sms, n.escalated_at,
                n.popup_acked_at AS acked_at, u.name AS acked_by_name, a.email AS sent_by_email,
                (SELECT count(*) FROM notifications x WHERE x.variables->>'partnerNoticeId' = n.id::text) AS sms_count,
                n.created_at
         FROM partner_notices n LEFT JOIN bookings b ON b.id = n.booking_id
           LEFT JOIN merchant_users u ON u.id = n.acked_by LEFT JOIN admin_users a ON a.id = n.sent_by_admin
         WHERE n.merchant_id = $1
         ORDER BY n.created_at DESC LIMIT $2 OFFSET $3",
        "FROM partner_notices n",
    );
    let rows: Vec<Counted<AdminPartnerNotice>> = sqlx::query_as(&sql)
        .bind(merchant_id)
        .bind(page.size())
        .bind(page.offset())
        .fetch_all(&ctx.pool)
        .await?;
    Ok(page.wrap(rows, |r| r))
}
