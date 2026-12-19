//! 운영 어드민 주문·쿠폰 조회와 재발송 (F-801·802, 05-api §4 주문·쿠폰·발송).
//! 개인정보는 가려서 보여 준다. 쿠폰번호 원문은 사유를 적어야 보이고 감사 로그에 남는다(BR-54).
//! 운영자 재발송은 발급 때 고정된 발송 방식(BR-25d)으로 같은 번호·같은 링크를 다시 보낸다.
//! 셀프 재발송 횟수(BR-29)와 따로 센다 — 쿠폰당 하루 3번까지.
use super::admin_auth::{audit, AdminUser, Role};
use super::notifications;
use super::paging::{counted, Counted, Page, PageParams};
use super::{Ctx, PResult, ProcessError};
use chrono::{DateTime, NaiveDate, Utc};
use serde::Serialize;
use serde_json::json;
use uuid::Uuid;

/// 운영자 재발송: 쿠폰당 24시간에 이 횟수까지
pub const ADMIN_RESEND_PER_DAY: i64 = 3;

const READERS: &[Role] = &[Role::Ops, Role::Cs, Role::Viewer, Role::Finance];
const CS: &[Role] = &[Role::Ops, Role::Cs];

/// 이름 가리기: 김민지 → 김*지, 김민 → 김*
pub fn mask_name(name: &str) -> String {
    let cs: Vec<char> = name.trim().chars().collect();
    match cs.len() {
        0 => String::new(),
        1 => "*".into(),
        2 => format!("{}*", cs[0]),
        n => format!("{}{}{}", cs[0], "*".repeat(n - 2), cs[n - 1]),
    }
}

/// 쿠폰번호 가리기: 끝 4자리만
pub fn mask_code(code: &str) -> String {
    let cs: Vec<char> = code.chars().filter(|c| c.is_alphanumeric()).collect();
    let keep = cs.len().min(4);
    let tail: String = cs[cs.len() - keep..].iter().collect();
    format!("{}{tail}", "*".repeat(cs.len() - keep))
}

fn not_found(what: &str) -> ProcessError {
    ProcessError::rule(404, "NOT_FOUND", format!("{what}을 찾을 수 없어요"))
}

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = AdminOrderSummary)]
pub struct OrderSummary {
    pub order_no: String,
    /// pending_payment · paid · partially_refunded · refunded · payment_failed · expired
    pub status: String,
    /// self · gift
    pub purpose: String,
    pub buyer_name: Option<String>,
    pub buyer_phone_masked: String,
    pub total: i64,
    pub refunded_total: i64,
    /// 첫 품목 이름
    pub item_name: String,
    pub coupon_count: i64,
    pub created_at: DateTime<Utc>,
    pub paid_at: Option<DateTime<Utc>>,
}

#[derive(sqlx::FromRow)]
struct OrderRow {
    id: Uuid,
    order_no: String,
    status: String,
    purpose: String,
    buyer_name: Option<String>,
    buyer_phone_masked: String,
    subtotal: i64,
    discount: i64,
    total: i64,
    refunded_total: i64,
    payment_due_at: DateTime<Utc>,
    item_name: Option<String>,
    coupon_count: i64,
    created_at: DateTime<Utc>,
    paid_at: Option<DateTime<Utc>>,
}

impl OrderRow {
    fn summary(&self) -> OrderSummary {
        OrderSummary {
            order_no: self.order_no.clone(),
            status: self.status.clone(),
            purpose: self.purpose.clone(),
            buyer_name: self.buyer_name.as_deref().map(mask_name),
            buyer_phone_masked: self.buyer_phone_masked.clone(),
            total: self.total,
            refunded_total: self.refunded_total,
            item_name: self.item_name.clone().unwrap_or_default(),
            coupon_count: self.coupon_count,
            created_at: self.created_at,
            paid_at: self.paid_at,
        }
    }
}

const ORDER_SELECT: &str = "SELECT o.id, o.order_no, o.status, o.purpose, o.buyer_name, o.buyer_phone_masked, o.subtotal, o.discount,
        o.total, o.refunded_total, o.payment_due_at, o.created_at, o.paid_at,
        (SELECT oi.product_name FROM order_items oi WHERE oi.order_id = o.id ORDER BY oi.id LIMIT 1) AS item_name,
        (SELECT count(*) FROM coupons c JOIN order_items oi ON oi.id = c.order_item_id WHERE oi.order_id = o.id) AS coupon_count
 FROM orders o";

/// 숫자만 (휴대폰 번호 검색용)
fn digits(s: &str) -> String {
    s.chars().filter(char::is_ascii_digit).collect()
}

/// 주문 검색: 주문번호(정확히), 휴대폰 번호(구매자·받는 분), 구매자 이름(정확히). 최근 순, 쪽 나눔
pub async fn search_orders(
    ctx: &Ctx,
    admin: &AdminUser,
    q: &str,
    status: Option<&str>,
    page: &PageParams,
) -> PResult<Page<OrderSummary>> {
    admin.require(READERS)?;
    let q = q.trim();
    let phone = domain::phone::Phone::parse(q).ok();
    let select = counted(ORDER_SELECT, "FROM orders o");
    let (size, offset) = (page.size(), page.offset());
    let rows: Vec<Counted<OrderRow>> = if q.is_empty() {
        sqlx::query_as(&format!(
            "{select} WHERE ($1::text IS NULL OR o.status = $1) ORDER BY o.created_at DESC, o.id LIMIT $2 OFFSET $3"
        ))
        .bind(status)
        .bind(size)
        .bind(offset)
        .fetch_all(&ctx.pool)
        .await?
    } else if let Some(p) = &phone {
        let h = ctx.crypto.hash(p.as_str());
        sqlx::query_as(&format!(
            "{select} WHERE (o.buyer_phone_hash = $1
                OR EXISTS (SELECT 1 FROM order_recipients r WHERE r.order_id = o.id AND r.phone_hash = $1))
               AND ($2::text IS NULL OR o.status = $2)
             ORDER BY o.created_at DESC, o.id LIMIT $3 OFFSET $4"
        ))
        .bind(h)
        .bind(status)
        .bind(size)
        .bind(offset)
        .fetch_all(&ctx.pool)
        .await?
    } else {
        sqlx::query_as(&format!(
            "{select} WHERE (o.order_no = upper($1) OR o.buyer_name = $1)
               AND ($2::text IS NULL OR o.status = $2)
             ORDER BY o.created_at DESC, o.id LIMIT $3 OFFSET $4"
        ))
        .bind(q)
        .bind(status)
        .bind(size)
        .bind(offset)
        .fetch_all(&ctx.pool)
        .await?
    };
    // 검색은 개인정보 조회 → 검색어 종류만 남긴다 (번호 원문은 남기지 않음)
    if !q.is_empty() {
        let kind = if phone.is_some() {
            "phone"
        } else if digits(q).len() >= 6 {
            "order_no"
        } else {
            "name_or_no"
        };
        audit(
            ctx,
            admin.id,
            "order.search",
            "order",
            "-",
            json!({ "by": kind, "results": rows.first().map(|r| r.total).unwrap_or(0) }),
        )
        .await?;
    }
    Ok(page.wrap(rows, |r| r.summary()))
}

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = AdminPaymentView)]
pub struct PaymentView {
    pub provider: String,
    pub method: Option<String>,
    pub status: String,
    pub amount: i64,
    pub cancelled_amount: i64,
    pub approved_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = AdminOrderItemView)]
pub struct OrderItemView {
    /// coupon · stay · car
    pub item_type: String,
    pub product_name: String,
    pub unit_price: i64,
    pub quantity: i32,
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = AdminNotificationView)]
pub struct NotificationView {
    pub id: Uuid,
    pub template_code: String,
    /// queued · sending · accepted · delivered · failed
    pub status: String,
    /// 실제로 간 채널 (alimtalk · lms · sms · mms)
    pub channel_used: Option<String>,
    pub fail_code: Option<String>,
    pub to_masked: String,
    pub coupon_id: Option<Uuid>,
    pub order_no: Option<String>,
    pub created_at: DateTime<Utc>,
    pub delivered_at: Option<DateTime<Utc>>,
}

const NOTI_SELECT: &str = "SELECT n.id, n.template_code, n.status, n.channel_used, n.fail_code, n.to_phone_masked AS to_masked,
        n.coupon_id, o.order_no, n.created_at, n.delivered_at
 FROM notifications n LEFT JOIN orders o ON o.id = n.order_id";

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = AdminOrderDetail)]
pub struct OrderDetail {
    #[serde(flatten)]
    pub summary: OrderSummary,
    pub subtotal: i64,
    pub discount: i64,
    pub payment_due_at: DateTime<Utc>,
    pub payment: Option<PaymentView>,
    pub items: Vec<OrderItemView>,
    pub coupons: Vec<CouponSummary>,
    pub notifications: Vec<NotificationView>,
    /// 선물 카드 보내는 사람 (메시지 내용은 보이지 않는다)
    pub card_sender: Option<String>,
}

pub async fn order_detail(ctx: &Ctx, admin: &AdminUser, order_no: &str) -> PResult<OrderDetail> {
    admin.require(READERS)?;
    let o: OrderRow = sqlx::query_as(&format!("{ORDER_SELECT} WHERE o.order_no = upper($1)"))
        .bind(order_no.trim())
        .fetch_optional(&ctx.pool)
        .await?
        .ok_or_else(|| not_found("주문"))?;
    let payment: Option<(String, Option<String>, String, i64, i64, Option<DateTime<Utc>>)> = sqlx::query_as(
        "SELECT provider, method, status, amount, cancelled_amount, approved_at FROM payments WHERE order_id = $1",
    )
    .bind(o.id)
    .fetch_optional(&ctx.pool)
    .await?;
    let items: Vec<OrderItemView> = sqlx::query_as(
        "SELECT item_type, product_name, unit_price, quantity FROM order_items WHERE order_id = $1 ORDER BY id",
    )
    .bind(o.id)
    .fetch_all(&ctx.pool)
    .await?;
    let coupons = coupon_rows(ctx, "oi.order_id = $1", CouponArg::Id(o.id)).await?;
    let notifications: Vec<NotificationView> = sqlx::query_as(&format!(
        "{NOTI_SELECT} WHERE n.order_id = $1 ORDER BY n.created_at"
    ))
    .bind(o.id)
    .fetch_all(&ctx.pool)
    .await?;
    let card_sender: Option<(String,)> =
        sqlx::query_as("SELECT sender_name FROM message_cards WHERE order_id = $1")
            .bind(o.id)
            .fetch_optional(&ctx.pool)
            .await?;
    audit(ctx, admin.id, "order.view", "order", &o.order_no, json!({})).await?;
    Ok(OrderDetail {
        summary: o.summary(),
        subtotal: o.subtotal,
        discount: o.discount,
        payment_due_at: o.payment_due_at,
        payment: payment.map(
            |(provider, method, status, amount, cancelled_amount, approved_at)| PaymentView {
                provider,
                method,
                status,
                amount,
                cancelled_amount,
                approved_at,
            },
        ),
        items,
        coupons,
        notifications,
        card_sender: card_sender.map(|(s,)| s),
    })
}

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = AdminCouponSummary)]
pub struct CouponSummary {
    pub id: Uuid,
    pub order_no: String,
    pub product_id: Uuid,
    pub product_name: String,
    /// issuing · active · used · expired · cancelled · refund_pending · refunded · issue_failed
    pub status: String,
    /// 발급 때 고정된 발송 방식 (BR-25d)
    pub delivery_mode: String,
    pub recipient_name: Option<String>,
    pub recipient_phone_masked: String,
    /// 끝 4자리만 보이는 쿠폰번호
    pub code_masked: Option<String>,
    pub valid_until: NaiveDate,
    pub issued_at: Option<DateTime<Utc>>,
    pub delivered_at: Option<DateTime<Utc>>,
    pub used_at: Option<DateTime<Utc>>,
    /// 받는 분 셀프 재발송 횟수 (누적 5회까지)
    pub resend_count: i32,
    /// 최근 24시간 운영자 재발송 횟수
    pub admin_resends_today: i64,
    /// 링크 version. 재발급할 때마다 1씩 오른다 (BR-24)
    pub token_version: i16,
    /// 마지막 재발급 사유: reissued · leak_suspected
    pub token_revoked_reason: Option<String>,
}

#[derive(sqlx::FromRow)]
struct CouponRow {
    id: Uuid,
    order_no: String,
    product_id: Uuid,
    product_name: String,
    status: String,
    delivery_mode: String,
    recipient_name: Option<String>,
    recipient_phone_masked: String,
    code_enc: Option<Vec<u8>>,
    valid_until: NaiveDate,
    issued_at: Option<DateTime<Utc>>,
    delivered_at: Option<DateTime<Utc>>,
    used_at: Option<DateTime<Utc>>,
    resend_count: i32,
    admin_resends_today: i64,
    token_version: i16,
    token_revoked_reason: Option<String>,
}

enum CouponArg {
    Id(Uuid),
    Hash(Vec<u8>),
    Hashes(Vec<Vec<u8>>),
}

async fn coupon_rows(ctx: &Ctx, cond: &str, arg: CouponArg) -> PResult<Vec<CouponSummary>> {
    let sql = format!(
        "SELECT c.id, o.order_no, c.product_id, oi.product_name, c.status, c.delivery_mode, r.name AS recipient_name,
                r.phone_masked AS recipient_phone_masked, c.code_enc, c.valid_until, c.issued_at, c.delivered_at, c.used_at,
                c.resend_count,
                (SELECT count(*) FROM coupon_events e WHERE e.coupon_id = c.id AND e.reason = 'admin_resend'
                   AND e.created_at > now() - interval '24 hours') AS admin_resends_today,
                c.token_version, c.token_revoked_reason
         FROM coupons c JOIN order_items oi ON oi.id = c.order_item_id JOIN orders o ON o.id = oi.order_id
         JOIN order_recipients r ON r.id = c.recipient_id
         WHERE {cond} ORDER BY c.created_at DESC, c.id LIMIT 200"
    );
    let q = sqlx::query_as::<_, CouponRow>(&sql);
    let rows = match arg {
        CouponArg::Id(id) => q.bind(id),
        CouponArg::Hash(h) => q.bind(h),
        CouponArg::Hashes(hs) => q.bind(hs),
    }
    .fetch_all(&ctx.pool)
    .await?;
    Ok(rows
        .into_iter()
        .map(|r| CouponSummary {
            code_masked: r
                .code_enc
                .as_deref()
                .and_then(|e| ctx.crypto.decrypt_str(e).ok())
                .map(|c| mask_code(&c)),
            recipient_name: r.recipient_name.as_deref().map(mask_name),
            id: r.id,
            order_no: r.order_no,
            product_id: r.product_id,
            product_name: r.product_name,
            status: r.status,
            delivery_mode: r.delivery_mode,
            recipient_phone_masked: r.recipient_phone_masked,
            valid_until: r.valid_until,
            issued_at: r.issued_at,
            delivered_at: r.delivered_at,
            used_at: r.used_at,
            resend_count: r.resend_count,
            admin_resends_today: r.admin_resends_today,
            token_version: r.token_version,
            token_revoked_reason: r.token_revoked_reason,
        })
        .collect())
}

/// 쿠폰 검색: 받는 분 휴대폰 번호 또는 쿠폰번호(띄어쓰기·하이픈 무시)
pub async fn search_coupons(
    ctx: &Ctx,
    admin: &AdminUser,
    phone: Option<&str>,
    code: Option<&str>,
) -> PResult<Vec<CouponSummary>> {
    admin.require(READERS)?;
    let phone = phone.map(str::trim).filter(|s| !s.is_empty());
    let code = code.map(str::trim).filter(|s| !s.is_empty());
    let rows = match (phone, code) {
        (Some(p), _) => {
            let p = domain::phone::Phone::parse(p).map_err(|_| {
                ProcessError::rule(422, "INVALID_PHONE", "휴대폰 번호를 확인해 주세요")
            })?;
            coupon_rows(
                ctx,
                "r.phone_hash = $1",
                CouponArg::Hash(ctx.crypto.hash(p.as_str())),
            )
            .await?
        }
        (None, Some(c)) => {
            // 발급 때 저장한 모양 그대로 해시 → 입력 그대로·기호 뺀 모양 둘 다 찾는다
            let plain: String = c.chars().filter(|ch| ch.is_alphanumeric()).collect();
            let hashes = vec![ctx.crypto.hash(c), ctx.crypto.hash(&plain)];
            coupon_rows(ctx, "c.code_hash = ANY($1)", CouponArg::Hashes(hashes)).await?
        }
        (None, None) => {
            return Err(ProcessError::rule(
                422,
                "QUERY_REQUIRED",
                "받는 분 휴대폰 번호나 쿠폰번호로 찾아 주세요",
            ))
        }
    };
    audit(
        ctx,
        admin.id,
        "coupon.search",
        "coupon",
        "-",
        json!({ "by": if phone.is_some() { "phone" } else { "code" }, "results": rows.len() }),
    )
    .await?;
    Ok(rows)
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = AdminCouponEventView)]
pub struct CouponEventView {
    pub from_status: Option<String>,
    pub to_status: String,
    /// system · buyer · recipient · merchant · admin · vendor
    pub actor_type: String,
    pub reason: Option<String>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = AdminCouponDetail)]
pub struct CouponDetail {
    #[serde(flatten)]
    pub summary: CouponSummary,
    pub events: Vec<CouponEventView>,
    pub notifications: Vec<NotificationView>,
    /// 지금 운영자 재발송을 할 수 있는지, 못 하면 이유
    pub resend_blocked: Option<String>,
}

fn resend_blocked(c: &CouponSummary) -> Option<String> {
    if c.status != "active" {
        return Some("사용 가능한 쿠폰만 다시 보낼 수 있어요".into());
    }
    if c.admin_resends_today >= ADMIN_RESEND_PER_DAY {
        return Some(format!(
            "운영자 재발송은 하루 {ADMIN_RESEND_PER_DAY}번까지예요"
        ));
    }
    None
}

async fn one_coupon(ctx: &Ctx, id: Uuid) -> PResult<CouponSummary> {
    coupon_rows(ctx, "c.id = $1", CouponArg::Id(id))
        .await?
        .into_iter()
        .next()
        .ok_or_else(|| not_found("쿠폰"))
}

pub async fn coupon_detail(ctx: &Ctx, admin: &AdminUser, id: Uuid) -> PResult<CouponDetail> {
    admin.require(READERS)?;
    let summary = one_coupon(ctx, id).await?;
    let events: Vec<CouponEventView> = sqlx::query_as(
        "SELECT from_status, to_status, actor_type, reason, created_at FROM coupon_events WHERE coupon_id = $1 ORDER BY id",
    )
    .bind(id)
    .fetch_all(&ctx.pool)
    .await?;
    let notifications: Vec<NotificationView> = sqlx::query_as(&format!(
        "{NOTI_SELECT} WHERE n.coupon_id = $1 ORDER BY n.created_at"
    ))
    .bind(id)
    .fetch_all(&ctx.pool)
    .await?;
    Ok(CouponDetail {
        resend_blocked: resend_blocked(&summary),
        summary,
        events,
        notifications,
    })
}

pub(super) fn check_reason(reason: &str) -> PResult<String> {
    let r = reason.trim();
    if r.chars().count() < 2 || r.chars().count() > 200 {
        return Err(ProcessError::rule(
            422,
            "REASON_REQUIRED",
            "사유를 2~200자로 적어 주세요",
        ));
    }
    Ok(r.to_string())
}

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
#[schema(as = AdminRevealedCode)]
pub struct RevealedCode {
    pub code: String,
}

/// 쿠폰번호 원문 보기 (상담용). 사유 필수, 감사 로그
pub async fn reveal_code(
    ctx: &Ctx,
    admin: &AdminUser,
    id: Uuid,
    reason: &str,
) -> PResult<RevealedCode> {
    admin.require(CS)?;
    let reason = check_reason(reason)?;
    let row: Option<(Option<Vec<u8>>,)> =
        sqlx::query_as("SELECT code_enc FROM coupons WHERE id = $1")
            .bind(id)
            .fetch_optional(&ctx.pool)
            .await?;
    let Some((Some(enc),)) = row else {
        return Err(not_found("쿠폰번호"));
    };
    let code = ctx
        .crypto
        .decrypt_str(&enc)
        .map_err(|e| ProcessError::Other(e.into()))?;
    audit(
        ctx,
        admin.id,
        "coupon.reveal_code",
        "coupon",
        &id.to_string(),
        json!({ "reason": reason }),
    )
    .await?;
    Ok(RevealedCode { code })
}

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = AdminResent)]
pub struct Resent {
    pub notification_id: Uuid,
    pub to_masked: String,
    /// 쿠폰 도착 템플릿 (발급 때 방식 그대로)
    pub template_code: String,
}

/// 운영자 재발송: 같은 번호·같은 링크, 발급 때 방식 그대로 (BR-24·25d). 사용 가능한 쿠폰만, 하루 3번
pub async fn resend(ctx: &Ctx, admin: &AdminUser, id: Uuid, reason: &str) -> PResult<Resent> {
    admin.require(CS)?;
    let reason = check_reason(reason)?;
    let mut tx = ctx.pool.begin().await?;
    let row: Option<(String, String, String, Option<Vec<u8>>, String)> = sqlx::query_as(
        "SELECT c.status, o.purpose, c.delivery_mode, r.phone_enc, r.phone_masked
         FROM coupons c JOIN order_items oi ON oi.id = c.order_item_id JOIN orders o ON o.id = oi.order_id
         JOIN order_recipients r ON r.id = c.recipient_id WHERE c.id = $1 FOR UPDATE OF c",
    )
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?;
    let Some((status, purpose, mode, phone_enc, masked)) = row else {
        return Err(not_found("쿠폰"));
    };
    if status != "active" {
        return Err(ProcessError::rule(
            422,
            "COUPON_NOT_ACTIVE",
            "사용 가능한 쿠폰만 다시 보낼 수 있어요",
        ));
    }
    if phone_enc.is_none() {
        return Err(ProcessError::rule(
            422,
            "PII_PURGED",
            "받는 분 번호가 파기돼 보낼 수 없어요",
        ));
    }
    let (today,): (i64,) = sqlx::query_as(
        "SELECT count(*) FROM coupon_events WHERE coupon_id = $1 AND reason = 'admin_resend' AND created_at > now() - interval '24 hours'",
    )
    .bind(id)
    .fetch_one(&mut *tx)
    .await?;
    if today >= ADMIN_RESEND_PER_DAY {
        return Err(ProcessError::rule(
            429,
            "RESEND_LIMIT",
            format!("운영자 재발송은 쿠폰당 하루 {ADMIN_RESEND_PER_DAY}번까지예요"),
        ));
    }
    let template = notifications::arrival_template(&purpose, &mode);
    let nid = notifications::enqueue_coupon_resend(
        &mut tx,
        id,
        &template,
        &format!("admin:{}", Uuid::now_v7()),
    )
    .await?;
    sqlx::query(
        "INSERT INTO coupon_events (coupon_id, from_status, to_status, actor_type, actor_id, reason, data)
         VALUES ($1, 'active', 'active', 'admin', $2, 'admin_resend', $3)",
    )
    .bind(id)
    .bind(admin.id)
    .bind(json!({ "template": template, "notificationId": nid }))
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    audit(
        ctx,
        admin.id,
        "coupon.resend",
        "coupon",
        &id.to_string(),
        json!({ "reason": reason, "template": template, "notificationId": nid }),
    )
    .await?;
    Ok(Resent {
        notification_id: nid,
        to_masked: masked,
        template_code: template,
    })
}

/// 발송 목록 (F-802 발송 실패 대기열): 기본은 실패만, 최근 순, 쪽 나눔
pub async fn list_notifications(
    ctx: &Ctx,
    admin: &AdminUser,
    status: Option<&str>,
    page: &PageParams,
) -> PResult<Page<NotificationView>> {
    admin.require(READERS)?;
    let status = status.unwrap_or("failed");
    let rows: Vec<Counted<NotificationView>> = sqlx::query_as(&format!(
        "{} WHERE n.status = $1 ORDER BY n.created_at DESC, n.id LIMIT $2 OFFSET $3",
        counted(NOTI_SELECT, "FROM notifications n")
    ))
    .bind(status)
    .bind(page.size())
    .bind(page.offset())
    .fetch_all(&ctx.pool)
    .await?;
    Ok(page.wrap(rows, |r| r))
}

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = AdminLinkReissued)]
pub struct LinkReissued {
    pub token_version: i16,
    /// 새 링크를 보낸 알림
    pub notification_id: Uuid,
    pub to_masked: String,
}

/// 링크 재발급 (BR-24): `token_version`을 올려 이전 링크를 410으로 만들고, 새 링크를 받는 분에게 보낸다.
/// `leak_suspected`(유출 의심)이면 이전 링크는 "고객센터 문의"(revoked), 아니면 "새 링크 발송"(reissued)으로 안내한다
pub async fn reissue_link(
    ctx: &Ctx,
    admin: &AdminUser,
    id: Uuid,
    reason: &str,
    leak_suspected: bool,
) -> PResult<LinkReissued> {
    admin.require(CS)?;
    let reason = check_reason(reason)?;
    let mut tx = ctx.pool.begin().await?;
    let row: Option<(String, String, String, i16, Option<Vec<u8>>, String)> = sqlx::query_as(
        "SELECT c.status, o.purpose, c.delivery_mode, c.token_version, r.phone_enc, r.phone_masked
         FROM coupons c JOIN order_items oi ON oi.id = c.order_item_id JOIN orders o ON o.id = oi.order_id
         JOIN order_recipients r ON r.id = c.recipient_id WHERE c.id = $1 FOR UPDATE OF c",
    )
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?;
    let Some((status, purpose, mode, version, phone_enc, masked)) = row else {
        return Err(not_found("쿠폰"));
    };
    if status != "active" {
        return Err(ProcessError::rule(
            422,
            "COUPON_NOT_ACTIVE",
            "사용 가능한 쿠폰만 링크를 재발급할 수 있어요",
        ));
    }
    if phone_enc.is_none() {
        return Err(ProcessError::rule(
            422,
            "PII_PURGED",
            "받는 분 번호가 파기돼 새 링크를 보낼 수 없어요",
        ));
    }
    if version == i16::MAX {
        return Err(ProcessError::rule(
            422,
            "REISSUE_LIMIT",
            "더 이상 재발급할 수 없어요",
        ));
    }
    let kind = if leak_suspected {
        "leak_suspected"
    } else {
        "reissued"
    };
    let new_version = version + 1;
    sqlx::query("UPDATE coupons SET token_version = $2, token_revoked_reason = $3 WHERE id = $1")
        .bind(id)
        .bind(new_version)
        .bind(kind)
        .execute(&mut *tx)
        .await?;
    // 문자는 발송 시점에 현재 version으로 링크를 계산하므로 새 링크가 나간다 (R-02)
    let template = notifications::arrival_template(&purpose, &mode);
    let nid = notifications::enqueue_coupon_resend(
        &mut tx,
        id,
        &template,
        &format!("reissue:{new_version}"),
    )
    .await?;
    sqlx::query(
        "INSERT INTO coupon_events (coupon_id, from_status, to_status, actor_type, actor_id, reason, data)
         VALUES ($1, 'active', 'active', 'admin', $2, 'link_reissued', $3)",
    )
    .bind(id)
    .bind(admin.id)
    .bind(json!({ "tokenVersion": new_version, "kind": kind, "notificationId": nid }))
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    audit(
        ctx,
        admin.id,
        "coupon.reissue_link",
        "coupon",
        &id.to_string(),
        json!({ "reason": reason, "kind": kind, "tokenVersion": new_version, "notificationId": nid }),
    )
    .await?;
    Ok(LinkReissued {
        token_version: new_version,
        notification_id: nid,
        to_masked: masked,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn masks() {
        assert_eq!(mask_name("김민지"), "김*지");
        assert_eq!(mask_name("남궁민수"), "남**수");
        assert_eq!(mask_name("김민"), "김*");
        assert_eq!(mask_code("1234-5678-9012"), "********9012");
        assert_eq!(mask_code("AB1"), "AB1");
    }
}
