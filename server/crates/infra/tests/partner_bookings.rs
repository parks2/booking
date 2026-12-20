//! 가맹점 예약 처리 (BR-103·104·107·108·109): 범위·역할, 승인·거절, 연락처 열람 기간, 체크인·노쇼 신고와 운영자 확인, 객실 재고 (BR-102)
use chrono::{Duration, NaiveDate, Utc};
use domain::order::Purpose;
use infra::crypto::Crypto;
use infra::process::admin_auth::{create_admin, AdminUser, Role};
use infra::process::auth::{self, Purpose as OtpPurpose};
use infra::process::bookings::BookingItemInput;
use infra::process::bookings::{self, Schedule};
use infra::process::direct;
use infra::process::orders::{self, CouponItemInput, CreateOrder};
use infra::process::paging::PageParams;
use infra::process::partner_alerts::{self as palert, EventSetting, NewContact, NotifySettings};
use infra::process::partner_auth::{self as pa, MerchantUser, NewMerchantAccount, PartnerRole};
use infra::process::partner_bookings::{
    self as pb, BookingFilter, CalendarChange, CalendarUpdate, RejectRequest,
};
use infra::process::payments::{self, ConfirmOutcome};
use infra::process::{jobs, ProcessError, Settings};
use infra::Ctx;
use integrations::messaging::{Body, MockMessenger};
use integrations::supplier::{Capabilities, MockSupplier, SupplierKind};
use integrations::voucher::MockVendor;
use integrations::Integrations;
use sqlx::PgPool;
use std::sync::Arc;
use uuid::Uuid;

const SEED: &str = include_str!("../../../seeds/dev.sql");
const TERMS_ALL: [&str; 5] = [
    "01940000-0000-7000-8006-000000000001",
    "01940000-0000-7000-8006-000000000002",
    "01940000-0000-7000-8006-000000000003",
    "01940000-0000-7000-8006-000000000005",
    "01940000-0000-7000-8006-000000000006",
];
const BUYER: &str = "010-1111-2222";

struct T {
    ctx: Ctx,
    hash: Vec<u8>,
    sms: Arc<MockMessenger>,
}

fn text(b: &Body) -> String {
    match b {
        Body::Sms { text } | Body::Lms { text, .. } => text.clone(),
        other => format!("{other:?}"),
    }
}

async fn setup(pool: PgPool) -> T {
    sqlx::raw_sql(SEED).execute(&pool).await.unwrap();
    let sms = Arc::new(MockMessenger::new());
    let caps = Capabilities {
        supports_hold: false,
        instant_confirm: true,
    };
    let ext = Integrations::builder()
        .messenger(sms.clone())
        .vendor("mock", Arc::new(MockVendor::new()))
        .supplier(
            "mock_stay",
            Arc::new(MockSupplier::new(SupplierKind::Stay, caps)),
        )
        .build();
    let ctx = Ctx::new(pool, Crypto::for_tests(), ext, Settings::default());
    let p = domain::phone::Phone::parse(BUYER).unwrap();
    let sent = auth::send_otp(&ctx, &p, OtpPurpose::Purchase)
        .await
        .unwrap();
    let code: String = text(&sms.last_to(p.as_str()).unwrap().body)
        .chars()
        .filter(|c| c.is_ascii_digit())
        .collect();
    let hash = auth::verify_otp(&ctx, sent.verification_id, &code)
        .await
        .unwrap()
        .phone_hash;
    T { ctx, hash, sms }
}

async fn pay(t: &T, bookings: Vec<Uuid>, coupon: Option<&str>) -> String {
    let o = orders::create_order(
        &t.ctx,
        &t.hash,
        CreateOrder {
            purpose: Purpose::SelfUse,
            coupon: coupon.map(|c| CouponItemInput {
                product_id: Uuid::parse_str(c).unwrap(),
                quantity: 1,
            }),
            bookings: bookings
                .into_iter()
                .map(|quote_id| BookingItemInput {
                    quote_id,
                    guest_name: "김민지".into(),
                    guest_phone: None,
                    driver_birth_year: None,
                })
                .collect(),
            recipients: vec![],
            message_card: None,
            buyer_name: "김민지".into(),
            buyer_phone: BUYER.into(),
            agreed_term_ids: TERMS_ALL
                .iter()
                .map(|s| Uuid::parse_str(s).unwrap())
                .collect(),
        },
    )
    .await
    .unwrap();
    let out = payments::confirm(
        &t.ctx,
        &t.hash,
        &format!("pk_{}", o.order_no),
        &o.order_no,
        o.total,
    )
    .await
    .unwrap();
    assert!(matches!(out, ConfirmOutcome::Paid { .. }));
    jobs::drain(&t.ctx).await.unwrap();
    o.order_no
}

async fn admin(t: &T, email: &str, role: Role) -> AdminUser {
    create_admin(&t.ctx, email, role).await.unwrap().user
}

fn code_of(e: ProcessError) -> &'static str {
    match e {
        ProcessError::Rule(_, code, _) => code,
        other => panic!("업무 오류가 아님: {other}"),
    }
}

const SURF_MERCHANT: &str = "01940000-0000-7000-8003-000000000001";
const STAY_MERCHANT: &str = "01940000-0000-7000-8003-000000000003"; // 속초 파도소리 스테이 (직접 계약 숙소)
const ROOM_INSTANT: &str = "01940000-0000-7000-8008-000000000001";
const ROOM_APPROVAL: &str = "01940000-0000-7000-8008-000000000002";

async fn partner(
    t: &T,
    ops: &AdminUser,
    merchant: &str,
    login_id: &str,
    role: PartnerRole,
) -> MerchantUser {
    let issued = pa::create_account(
        &t.ctx,
        ops,
        Uuid::parse_str(merchant).unwrap(),
        &NewMerchantAccount {
            login_id: login_id.into(),
            name: format!("직원 {login_id}"),
            role,
        },
    )
    .await
    .unwrap();
    let u = pa::login(&t.ctx, login_id, &issued.temporary_password, None)
        .await
        .unwrap();
    let sid = pa::create_session(&t.ctx, u.id).await.unwrap();
    pa::change_password(
        &t.ctx,
        &u,
        sid,
        &issued.temporary_password,
        "wave-2026-ride",
    )
    .await
    .unwrap()
}

fn days(n: i64) -> NaiveDate {
    domain::time::kst_date(Utc::now()) + Duration::days(n)
}

/// 직접 계약 객실을 n일 뒤부터 1박 결제 → 예약번호
async fn book(t: &T, room: &str, ci: i64) -> String {
    let offer = format!(
        "direct_sokcho:{}",
        direct::offer_ref(Uuid::parse_str(room).unwrap())
    );
    let q = bookings::quote(
        &t.ctx,
        &offer,
        Schedule::Stay {
            check_in: days(ci),
            check_out: days(ci + 1),
        },
        2,
        None,
    )
    .await
    .unwrap();
    let order_no = pay(t, vec![q.quote_id], None).await;
    // 비회원 하루 한도(BR-09)에 걸리지 않게 주문 시각을 어제로
    sqlx::query("UPDATE orders SET created_at = created_at - interval '1 day' WHERE order_no = $1")
        .bind(&order_no)
        .execute(&t.ctx.pool)
        .await
        .unwrap();
    let (no,): (String,) = sqlx::query_as(
        "SELECT b.booking_no FROM bookings b JOIN orders o ON o.id = b.order_id WHERE o.order_no = $1",
    )
    .bind(order_no)
    .fetch_one(&t.ctx.pool)
    .await
    .unwrap();
    no
}

/// 예약 날짜를 옮긴다 (체크인 = 오늘 + n일 15시 KST)
async fn shift(t: &T, no: &str, ci: i64) {
    sqlx::query(
        "UPDATE bookings SET start_at = (($2::date + time '15:00') AT TIME ZONE 'Asia/Seoul'),
                             end_at = (($2::date + 1 + time '11:00') AT TIME ZONE 'Asia/Seoul')
         WHERE booking_no = $1",
    )
    .bind(no)
    .bind(days(ci))
    .execute(&t.ctx.pool)
    .await
    .unwrap();
}

async fn status(t: &T, no: &str) -> String {
    let (s,): (String,) = sqlx::query_as("SELECT status FROM bookings WHERE booking_no = $1")
        .bind(no)
        .fetch_one(&t.ctx.pool)
        .await
        .unwrap();
    s
}

#[sqlx::test(migrator = "infra::db::MIGRATOR")]
async fn br103_partner_approve_reject_scope_and_contact_window(pool: PgPool) {
    let t = setup(pool).await;
    let ops = admin(&t, "ops@example.com", Role::Ops).await;
    let owner = partner(&t, &ops, STAY_MERCHANT, "wave-owner", PartnerRole::Owner).await;
    let staff = partner(&t, &ops, STAY_MERCHANT, "wave-staff", PartnerRole::Staff).await;
    let other = partner(&t, &ops, SURF_MERCHANT, "surf-owner", PartnerRole::Owner).await;

    let a1 = book(&t, ROOM_APPROVAL, 10).await;
    let a2 = book(&t, ROOM_APPROVAL, 11).await;
    let i1 = book(&t, ROOM_INSTANT, 12).await;
    assert_eq!(status(&t, &a1).await, "awaiting_approval");

    // 목록: 승인 대기 먼저, 다른 가맹점은 없음
    let all = PageParams::default();
    let list = pb::list(&t.ctx, &staff, &BookingFilter::default(), &all)
        .await
        .unwrap();
    assert_eq!(list.total, 3);
    assert_eq!(list.items[0].status, "awaiting_approval");
    assert_eq!(list.items[2].booking_no, i1);
    assert_eq!(
        list.items[0].guest_name, "김*지",
        "체크인 3일 전 밖에서는 이름도 가림"
    );
    let only = pb::list(
        &t.ctx,
        &owner,
        &BookingFilter {
            status: Some("awaiting_approval".into()),
            ..Default::default()
        },
        &all,
    )
    .await
    .unwrap();
    assert_eq!(only.total, 2);
    assert_eq!(
        pb::list(&t.ctx, &other, &BookingFilter::default(), &all)
            .await
            .unwrap()
            .total,
        0
    );
    assert_eq!(
        code_of(pb::detail(&t.ctx, &other, &a1).await.unwrap_err()),
        "NOT_FOUND"
    );
    let today = pb::today(&t.ctx, &owner).await.unwrap();
    assert_eq!((today.awaiting, today.has_stay), (2, true));
    assert!(!pb::today(&t.ctx, &other).await.unwrap().has_stay);

    // 직원은 승인·거절 불가 (화면에도 버튼 없음)
    let d = pb::detail(&t.ctx, &staff, &a1).await.unwrap();
    assert!(!d.can_approve && !d.phone_revealable);
    assert_eq!(
        code_of(pb::approve(&t.ctx, &staff, &a1).await.unwrap_err()),
        "FORBIDDEN"
    );
    assert!(pb::detail(&t.ctx, &owner, &a1).await.unwrap().can_approve);

    // 승인 → 확정, 다시 승인은 409
    pb::approve(&t.ctx, &owner, &a1).await.unwrap();
    assert_eq!(status(&t, &a1).await, "confirmed");
    assert_eq!(
        code_of(pb::approve(&t.ctx, &owner, &a1).await.unwrap_err()),
        "INVALID_STATE"
    );

    // 거절: 사유 검사 → 실패·재고 복구·전액 환불
    let bad = RejectRequest {
        reason: "other".into(),
        memo: None,
    };
    assert_eq!(
        code_of(pb::reject(&t.ctx, &owner, &a2, &bad).await.unwrap_err()),
        "INVALID_REASON"
    );
    let full = RejectRequest {
        reason: "full".into(),
        memo: None,
    };
    pb::reject(&t.ctx, &owner, &a2, &full).await.unwrap();
    jobs::drain(&t.ctx).await.unwrap();
    assert_eq!(status(&t, &a2).await, "failed");
    let (refund,): (String,) = sqlx::query_as(
        "SELECT r.status FROM refunds r JOIN bookings b ON b.id = r.booking_id WHERE b.booking_no = $1",
    )
    .bind(&a2)
    .fetch_one(&t.ctx.pool)
    .await
    .unwrap();
    assert_eq!(refund, "completed");
    let (reason,): (String,) = sqlx::query_as(
        "SELECT e.reason FROM booking_events e JOIN bookings b ON b.id = e.booking_id WHERE b.booking_no = $1 AND e.to_status = 'failed'",
    )
    .bind(&a2)
    .fetch_one(&t.ctx.pool)
    .await
    .unwrap();
    assert_eq!(reason, "merchant_rejected:full");

    // 마감 지난 승인 대기는 APPROVAL_EXPIRED
    let a3 = book(&t, ROOM_APPROVAL, 13).await;
    sqlx::query(
        "UPDATE bookings SET approval_due_at = now() - interval '1 minute' WHERE booking_no = $1",
    )
    .bind(&a3)
    .execute(&t.ctx.pool)
    .await
    .unwrap();
    assert_eq!(
        code_of(pb::approve(&t.ctx, &owner, &a3).await.unwrap_err()),
        "APPROVAL_EXPIRED"
    );

    // 연락처: 체크인 3일 전부터 원문, 열람 기록
    assert_eq!(
        code_of(
            pb::reveal_phone(&t.ctx, &staff, &i1, None)
                .await
                .unwrap_err()
        ),
        "CONTACT_CLOSED"
    );
    shift(&t, &i1, 3).await;
    let d = pb::detail(&t.ctx, &staff, &i1).await.unwrap();
    assert!(d.phone_revealable);
    assert_eq!(d.booking.guest_name, "김민지");
    assert_eq!(
        pb::reveal_phone(&t.ctx, &staff, &i1, None)
            .await
            .unwrap()
            .phone,
        "010-1111-2222"
    );
    let (logs,): (i64,) = sqlx::query_as(
        "SELECT count(*) FROM merchant_access_logs WHERE action = 'booking_phone_reveal' AND merchant_user_id = $1",
    )
    .bind(staff.id)
    .fetch_one(&t.ctx.pool)
    .await
    .unwrap();
    assert_eq!(logs, 1);
    // 체크아웃 다음 날이 지나면 다시 닫힘
    shift(&t, &i1, -3).await;
    assert!(
        !pb::detail(&t.ctx, &staff, &i1)
            .await
            .unwrap()
            .phone_revealable
    );
}

#[sqlx::test(migrator = "infra::db::MIGRATOR")]
async fn br104_check_in_no_show_report_and_admin_decision(pool: PgPool) {
    let t = setup(pool).await;
    let ops = admin(&t, "ops@example.com", Role::Ops).await;
    let fin = admin(&t, "fin@example.com", Role::Finance).await;
    let staff = partner(&t, &ops, STAY_MERCHANT, "wave-staff", PartnerRole::Staff).await;

    let b1 = book(&t, ROOM_INSTANT, 10).await;
    let b2 = book(&t, ROOM_INSTANT, 11).await;
    let b3 = book(&t, ROOM_INSTANT, 12).await;
    // 아직 체크인 날이 아님
    assert_eq!(
        code_of(pb::check_in(&t.ctx, &staff, &b1).await.unwrap_err()),
        "INVALID_STATE"
    );
    assert_eq!(
        code_of(pb::report_no_show(&t.ctx, &staff, &b1).await.unwrap_err()),
        "INVALID_STATE"
    );

    // 오늘 체크인 → 체크인 처리, 다시는 안 됨, 노쇼 신고도 안 됨
    shift(&t, &b1, 0).await;
    let d = pb::detail(&t.ctx, &staff, &b1).await.unwrap();
    assert!(d.can_check_in);
    let d = pb::check_in(&t.ctx, &staff, &b1).await.unwrap();
    assert!(d.booking.checked_in_at.is_some() && !d.can_check_in && !d.can_report_no_show);
    assert_eq!(
        code_of(pb::check_in(&t.ctx, &staff, &b1).await.unwrap_err()),
        "INVALID_STATE"
    );
    assert_eq!(pb::today(&t.ctx, &staff).await.unwrap().checked_in, 1);

    // 어제 체크인(15시) 안 온 예약: 오늘 12시 전이면 신고 가능 — 시각에 따라 다르므로 체크인 시각을 직접 맞춘다
    sqlx::query("UPDATE bookings SET start_at = now() - interval '1 hour', end_at = now() + interval '20 hours' WHERE booking_no = $1")
        .bind(&b2)
        .execute(&t.ctx.pool)
        .await
        .unwrap();
    let d = pb::report_no_show(&t.ctx, &staff, &b2).await.unwrap();
    assert_eq!(d.booking.no_show.as_deref(), Some("reported"));
    assert!(!d.can_check_in, "신고한 예약은 체크인 불가");
    assert_eq!(
        code_of(pb::report_no_show(&t.ctx, &staff, &b2).await.unwrap_err()),
        "INVALID_STATE"
    );

    // 체크아웃이 지나도 확인 대기 중이면 이용 완료 배치가 건너뛴다
    for no in [&b2, &b3] {
        sqlx::query("UPDATE bookings SET start_at = now() - interval '3 days', end_at = now() - interval '2 days' WHERE booking_no = $1")
            .bind(no)
            .execute(&t.ctx.pool)
            .await
            .unwrap();
    }
    sqlx::query(
        "UPDATE bookings SET no_show_reported_at = now() - interval '2 days' WHERE booking_no = $1",
    )
    .bind(&b2)
    .execute(&t.ctx.pool)
    .await
    .unwrap();
    bookings::complete_finished(&t.ctx).await.unwrap();
    assert_eq!(status(&t, &b2).await, "confirmed");
    assert_eq!(status(&t, &b3).await, "completed");

    // 운영자 확인 목록·권한·확정
    let reports = pb::no_show_reports(&t.ctx, &fin, &PageParams::default())
        .await
        .unwrap();
    assert_eq!(reports.total, 1);
    assert_eq!(reports.items[0].reported_by_name, "직원 wave-staff");
    assert_eq!(
        code_of(
            pb::decide_no_show(&t.ctx, &fin, &b2, true, "전화 확인")
                .await
                .unwrap_err()
        ),
        "FORBIDDEN"
    );
    assert_eq!(
        code_of(
            pb::decide_no_show(&t.ctx, &ops, &b2, true, "")
                .await
                .unwrap_err()
        ),
        "INVALID_REASON"
    );
    pb::decide_no_show(&t.ctx, &ops, &b2, true, "고객 통화로 미방문 확인")
        .await
        .unwrap();
    assert_eq!(status(&t, &b2).await, "no_show");
    assert_eq!(
        code_of(
            pb::decide_no_show(&t.ctx, &ops, &b2, false, "다시")
                .await
                .unwrap_err()
        ),
        "INVALID_STATE"
    );
    let (n,): (i64,) = sqlx::query_as(
        "SELECT count(*) FROM admin_audit_logs WHERE action = 'booking.no_show_confirm'",
    )
    .fetch_one(&t.ctx.pool)
    .await
    .unwrap();
    assert_eq!(n, 1);

    // 노쇼 아님 → 체크아웃이 지났으니 바로 이용 완료
    let b4 = book(&t, ROOM_INSTANT, 13).await;
    sqlx::query(
        "UPDATE bookings SET start_at = now() - interval '3 days', end_at = now() - interval '2 days',
                no_show_reported_at = now() - interval '2 days', no_show_reported_by = $2 WHERE booking_no = $1",
    )
    .bind(&b4)
    .bind(staff.id)
    .execute(&t.ctx.pool)
    .await
    .unwrap();
    pb::decide_no_show(&t.ctx, &ops, &b4, false, "고객 영수증 확인, 투숙함")
        .await
        .unwrap();
    assert_eq!(status(&t, &b4).await, "completed");
}

#[sqlx::test(migrator = "infra::db::MIGRATOR")]
async fn br102_partner_calendar_allotment_and_stop_sale(pool: PgPool) {
    let t = setup(pool).await;
    let ops = admin(&t, "ops@example.com", Role::Ops).await;
    let owner = partner(&t, &ops, STAY_MERCHANT, "wave-owner", PartnerRole::Owner).await;
    let staff = partner(&t, &ops, STAY_MERCHANT, "wave-staff", PartnerRole::Staff).await;
    let other = partner(&t, &ops, SURF_MERCHANT, "surf-owner", PartnerRole::Owner).await;
    let room = Uuid::parse_str(ROOM_INSTANT).unwrap();
    assert_eq!(pb::rooms(&t.ctx, &owner).await.unwrap().len(), 2);
    assert!(pb::rooms(&t.ctx, &other).await.unwrap().is_empty());
    assert_eq!(
        code_of(
            pb::calendar(&t.ctx, &other, room, "2027-01")
                .await
                .unwrap_err()
        ),
        "NOT_FOUND"
    );

    let month = days(5).format("%Y-%m").to_string();
    let cal = pb::calendar(&t.ctx, &staff, room, &month).await.unwrap();
    assert!(cal.days.iter().any(|d| d.date == days(5)));
    assert_eq!(
        code_of(
            pb::calendar(&t.ctx, &staff, room, "2026-13")
                .await
                .unwrap_err()
        ),
        "INVALID_MONTH"
    );

    // 한 실 팔기
    let _ = book(&t, ROOM_INSTANT, 5).await;
    let ch = |date, allotment, closed| CalendarUpdate {
        changes: vec![CalendarChange {
            date,
            allotment,
            closed,
        }],
    };
    assert_eq!(
        code_of(
            pb::update_calendar(&t.ctx, &staff, room, &ch(days(5), Some(1), None))
                .await
                .unwrap_err()
        ),
        "FORBIDDEN"
    );
    assert_eq!(
        code_of(
            pb::update_calendar(&t.ctx, &owner, room, &ch(days(5), Some(0), None))
                .await
                .unwrap_err()
        ),
        "BELOW_SOLD"
    );
    assert_eq!(
        code_of(
            pb::update_calendar(&t.ctx, &owner, room, &ch(days(-1), Some(5), None))
                .await
                .unwrap_err()
        ),
        "INVALID_CHANGE"
    );
    assert_eq!(
        code_of(
            pb::update_calendar(&t.ctx, &owner, room, &ch(days(400), Some(5), None))
                .await
                .unwrap_err()
        ),
        "INVALID_CHANGE",
        "요금이 없는 날짜"
    );
    let out = pb::update_calendar(
        &t.ctx,
        &owner,
        room,
        &CalendarUpdate {
            changes: vec![
                CalendarChange {
                    date: days(6),
                    allotment: None,
                    closed: Some(true),
                },
                CalendarChange {
                    date: days(5),
                    allotment: Some(1),
                    closed: None,
                },
            ],
        },
    )
    .await
    .unwrap();
    assert_eq!((out[0].allotment, out[0].sold), (1, 1));
    assert!(out[1].closed);
    // 판매 중지·매진 날짜는 고객 견적이 안 된다
    let offer = format!("direct_sokcho:{}", direct::offer_ref(room));
    for ci in [5, 6] {
        let e = bookings::quote(
            &t.ctx,
            &offer,
            Schedule::Stay {
                check_in: days(ci),
                check_out: days(ci + 1),
            },
            2,
            None,
        )
        .await
        .unwrap_err();
        assert_eq!(code_of(e), "SOLD_OUT");
    }
    let (by,): (String,) = sqlx::query_as(
        "SELECT updated_by_type FROM room_rates WHERE room_type_id = $1 AND stay_date = $2",
    )
    .bind(room)
    .bind(days(6))
    .fetch_one(&t.ctx.pool)
    .await
    .unwrap();
    assert_eq!(by, "merchant");
}

async fn notice_of(t: &T, no: Option<&str>, event: &str) -> (Uuid, bool, bool, String) {
    sqlx::query_as(
        "SELECT n.id, n.via_popup, n.via_sms, n.body FROM partner_notices n LEFT JOIN bookings b ON b.id = n.booking_id
         WHERE n.event = $2 AND ($1::text IS NULL OR b.booking_no = $1) ORDER BY n.created_at DESC LIMIT 1",
    )
    .bind(no)
    .bind(event)
    .fetch_one(&t.ctx.pool)
    .await
    .unwrap()
}

/// 안내 한 건으로 쌓인 문자: (건수, not_before 있는 건수)
async fn sms_of(t: &T, notice: Uuid) -> (i64, i64) {
    sqlx::query_as(
        "SELECT count(*), count(not_before) FROM notifications WHERE variables->>'partnerNoticeId' = $1::text",
    )
    .bind(notice)
    .fetch_one(&t.ctx.pool)
    .await
    .unwrap()
}

#[sqlx::test(migrator = "infra::db::MIGRATOR")]
async fn br110_111_partner_sms_settings_escalation_due_soon_and_summary(pool: PgPool) {
    let t = setup(pool).await;
    let ops = admin(&t, "ops@example.com", Role::Ops).await;
    let owner = partner(&t, &ops, STAY_MERCHANT, "wave-owner", PartnerRole::Owner).await;
    let staff = partner(&t, &ops, STAY_MERCHANT, "wave-staff", PartnerRole::Staff).await;

    // 알림 번호: 인증번호 확인 전에는 문자 대상이 아니다 (BR-115)
    let started = palert::start_contact(
        &t.ctx,
        &owner,
        &NewContact {
            name: "프런트".into(),
            phone: "010-7777-0001".into(),
        },
        None,
    )
    .await
    .unwrap();
    assert_eq!(started.phone_masked, "010-****-0001");
    assert!(palert::list_contacts(&t.ctx, &staff).await.is_err());
    let code: String = text(&t.sms.last_to("01077770001").unwrap().body)
        .chars()
        .filter(|c| c.is_ascii_digit())
        .collect();
    assert_eq!(
        code_of(
            palert::verify_contact(&t.ctx, &owner, started.id, "000000")
                .await
                .unwrap_err()
        ),
        "OTP_INVALID"
    );
    let c = palert::verify_contact(&t.ctx, &owner, started.id, &code)
        .await
        .unwrap();
    assert!(c.verified);

    // 설정: 새 예약(확정)은 팝업만 + 1분 뒤 문자 전환, 취소는 팝업+문자, 지금을 덮는 방해 금지
    let now = domain::time::to_kst(Utc::now());
    let hm = |d: chrono::DateTime<chrono::FixedOffset>| d.format("%H:%M").to_string();
    let set = |event: &str, popup, sms, esc| EventSetting {
        event: event.into(),
        popup,
        sms,
        escalate_after_min: esc,
        sms_forced: false,
    };
    let bad = NotifySettings {
        events: vec![set("booking_cancelled", true, true, Some(5))],
        quiet_from: None,
        quiet_to: None,
        contact_count: 0,
    };
    assert_eq!(
        code_of(
            palert::update_settings(&t.ctx, &owner, &bad)
                .await
                .unwrap_err()
        ),
        "INVALID_SETTING",
        "문자 전환은 팝업만 켠 안내에만"
    );
    let saved = palert::update_settings(
        &t.ctx,
        &owner,
        &NotifySettings {
            events: vec![
                set("booking_new_confirmed", true, false, Some(1)),
                set("booking_cancelled", true, true, None),
                // 승인 필요는 문자를 끌 수 없다 (BR-111)
                set("booking_new_approval", true, false, None),
            ],
            quiet_from: Some(hm(now - Duration::hours(1))),
            quiet_to: Some(hm(now + Duration::hours(1))),
            contact_count: 0,
        },
    )
    .await
    .unwrap();
    let approval = saved
        .events
        .iter()
        .find(|e| e.event == "booking_new_approval")
        .unwrap();
    assert!(approval.sms && approval.sms_forced);
    assert_eq!(saved.contact_count, 1);

    // 승인 필요: 팝업 + 문자, 방해 금지 무시 → 바로 발송. 문구에 연락처 없음, 이름은 가림
    let a1 = book(&t, ROOM_APPROVAL, 10).await;
    let (n_approval, popup, sms, _) = notice_of(&t, Some(&a1), "booking_new_approval").await;
    assert!(popup && sms);
    assert_eq!(sms_of(&t, n_approval).await, (1, 0));
    jobs::drain(&t.ctx).await.unwrap();
    let msg = text(&t.sms.last_to("01077770001").unwrap().body);
    assert!(msg.contains("파트너] 새 예약 승인 요청"), "{msg}");
    assert!(msg.contains("김*지") && !msg.contains("1111-2222"), "{msg}");

    // 즉시 확정: 팝업만
    let i1 = book(&t, ROOM_INSTANT, 12).await;
    let (n_confirmed, popup, sms, _) = notice_of(&t, Some(&i1), "booking_new_confirmed").await;
    assert!(popup && !sms);
    assert_eq!(sms_of(&t, n_confirmed).await, (0, 0));

    // 팝업 미확인 1분 → 문자 전환 (방해 금지라 끝날 때로 미룸), 두 번은 안 함
    assert_eq!(palert::escalate(&t.ctx).await.unwrap(), 0, "아직 1분 안 됨");
    sqlx::query(
        "UPDATE partner_notices SET created_at = now() - interval '2 minutes' WHERE id = $1",
    )
    .bind(n_confirmed)
    .execute(&t.ctx.pool)
    .await
    .unwrap();
    assert_eq!(palert::escalate(&t.ctx).await.unwrap(), 1);
    assert_eq!(palert::escalate(&t.ctx).await.unwrap(), 0);
    assert_eq!(sms_of(&t, n_confirmed).await, (1, 1));

    // 승인 마감 10분 전 → 마감 임박 (한 번만, 문자 강제)
    sqlx::query(
        "UPDATE bookings SET approval_due_at = now() + interval '8 minutes' WHERE booking_no = $1",
    )
    .bind(&a1)
    .execute(&t.ctx.pool)
    .await
    .unwrap();
    assert_eq!(
        palert::approval_due_soon(&t.ctx).await.unwrap(),
        0,
        "승인 요청 직후는 건너뜀"
    );
    sqlx::query(
        "UPDATE partner_notices SET created_at = now() - interval '6 minutes' WHERE id = $1",
    )
    .bind(n_approval)
    .execute(&t.ctx.pool)
    .await
    .unwrap();
    assert_eq!(palert::approval_due_soon(&t.ctx).await.unwrap(), 1);
    assert_eq!(palert::approval_due_soon(&t.ctx).await.unwrap(), 0);
    let (n_due, _, sms, body) = notice_of(&t, Some(&a1), "approval_due_soon").await;
    assert!(sms && body.contains("8분 안에 승인하지 않으면"), "{body}");
    assert_eq!(sms_of(&t, n_due).await, (1, 0));

    // 마감 초과 자동 취소 → 가맹점에 취소 안내 (문자는 방해 금지 끝날 때)
    sqlx::query(
        "UPDATE bookings SET approval_due_at = now() - interval '1 minute' WHERE booking_no = $1",
    )
    .bind(&a1)
    .execute(&t.ctx.pool)
    .await
    .unwrap();
    bookings::watch_pending(&t.ctx).await.unwrap();
    assert_eq!(status(&t, &a1).await, "failed");
    let (n_cancel, _, sms, body) = notice_of(&t, Some(&a1), "booking_cancelled").await;
    assert!(sms && body.contains("승인 시간이 지나"), "{body}");
    assert_eq!(sms_of(&t, n_cancel).await, (1, 1));

    // 내일 체크인 요약: 가맹점마다 하루 한 번
    shift(&t, &i1, 1).await;
    assert_eq!(
        palert::checkin_tomorrow(&t.ctx, Utc::now()).await.unwrap(),
        1
    );
    assert_eq!(
        palert::checkin_tomorrow(&t.ctx, Utc::now()).await.unwrap(),
        0
    );
    let (_, popup, sms, body) = notice_of(&t, None, "checkin_tomorrow").await;
    assert!(popup && !sms);
    assert!(body.contains("김*지"), "{body}");

    // 번호를 지우면 원문도 지우고 문자 대상에서 빠짐
    palert::remove_contact(&t.ctx, &owner, c.id).await.unwrap();
    let (enc,): (Option<Vec<u8>>,) =
        sqlx::query_as("SELECT phone_enc FROM partner_contacts WHERE id = $1")
            .bind(c.id)
            .fetch_one(&t.ctx.pool)
            .await
            .unwrap();
    assert!(enc.is_none());
    assert_eq!(
        palert::get_settings(&t.ctx, &owner)
            .await
            .unwrap()
            .contact_count,
        0
    );
}
