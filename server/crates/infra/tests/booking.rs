//! 예약 흐름 통합 테스트 (07-booking.md S10~S12, 08-partner-admin.md BR-102·103): 실제 DB + mock 공급사
use chrono::{Duration, NaiveDate, Utc};
use domain::order::Purpose;
use infra::crypto::Crypto;
use infra::process::auth::{self, Purpose as OtpPurpose};
use infra::process::bookings::{self, BookingItemInput, Schedule, Viewer};
use infra::process::orders::{self, CouponItemInput, CreateOrder};
use infra::process::payments::{self, ConfirmOutcome};
use infra::process::{direct, jobs, ProcessError, Settings};
use infra::Ctx;
use integrations::messaging::{Body, MockMessenger};
use integrations::supplier::{Capabilities, MockSupplier, SupplierFault, SupplierKind};
use integrations::{ErrorKind, Integrations};
use sqlx::PgPool;
use std::sync::Arc;
use uuid::Uuid;

const SEED: &str = include_str!("../../../seeds/dev.sql");
const CAFE: &str = "01940000-0000-7000-8004-000000000003"; // 벤더 쿠폰 14,500원
const ROOM_INSTANT: &str = "01940000-0000-7000-8008-000000000001";
const ROOM_APPROVAL: &str = "01940000-0000-7000-8008-000000000002";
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
    sms: Arc<MockMessenger>,
    stay: Arc<MockSupplier>,
    car: Arc<MockSupplier>,
    hash: Vec<u8>,
}

async fn setup(pool: PgPool) -> T {
    sqlx::raw_sql(SEED).execute(&pool).await.unwrap();
    let sms = Arc::new(MockMessenger::new());
    let stay = Arc::new(MockSupplier::new(
        SupplierKind::Stay,
        Capabilities {
            supports_hold: false,
            instant_confirm: true,
        },
    ));
    let car = Arc::new(MockSupplier::new(
        SupplierKind::Car,
        Capabilities {
            supports_hold: false,
            instant_confirm: false,
        },
    ));
    let ext = Integrations::builder()
        .messenger(sms.clone())
        .supplier("mock_stay", stay.clone())
        .supplier("mock_car", car.clone())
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
    T {
        ctx,
        sms,
        stay,
        car,
        hash,
    }
}

fn text(b: &Body) -> String {
    match b {
        Body::Sms { text }
        | Body::Lms { text, .. }
        | Body::Mms { text, .. }
        | Body::Alimtalk { text, .. } => text.clone(),
    }
}

fn sent_texts(t: &T) -> Vec<String> {
    t.sms.sent().iter().map(|m| text(&m.body)).collect()
}

fn days(n: i64) -> NaiveDate {
    domain::time::kst_date(Utc::now()) + Duration::days(n)
}

fn stay(ci: i64, co: i64) -> Schedule {
    Schedule::Stay {
        check_in: days(ci),
        check_out: days(co),
    }
}

fn order(items: Vec<BookingItemInput>, coupon: Option<&str>) -> CreateOrder {
    CreateOrder {
        purpose: Purpose::SelfUse,
        coupon: coupon.map(|c| CouponItemInput {
            product_id: Uuid::parse_str(c).unwrap(),
            quantity: 1,
        }),
        bookings: items,
        recipients: vec![],
        message_card: None,
        buyer_name: "김민지".into(),
        buyer_phone: BUYER.into(),
        agreed_term_ids: TERMS_ALL
            .iter()
            .map(|s| Uuid::parse_str(s).unwrap())
            .collect(),
    }
}

fn guest(quote_id: Uuid) -> BookingItemInput {
    BookingItemInput {
        quote_id,
        guest_name: "김민지".into(),
        guest_phone: None,
        driver_birth_year: None,
    }
}

async fn pay(t: &T, items: Vec<BookingItemInput>, coupon: Option<&str>) -> (String, i64) {
    let o = orders::create_order(&t.ctx, &t.hash, order(items, coupon))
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
    (o.order_no, o.total)
}

async fn booking_of(t: &T, order_no: &str) -> (Uuid, String, String) {
    sqlx::query_as(
        "SELECT b.id, b.booking_no, b.status FROM bookings b JOIN orders o ON o.id = b.order_id WHERE o.order_no = $1 ORDER BY b.created_at LIMIT 1",
    )
    .bind(order_no)
    .fetch_one(&t.ctx.pool)
    .await
    .unwrap()
}

async fn status(t: &T, id: Uuid) -> String {
    let (s,): (String,) = sqlx::query_as("SELECT status FROM bookings WHERE id = $1")
        .bind(id)
        .fetch_one(&t.ctx.pool)
        .await
        .unwrap();
    s
}

async fn ledger_sum(t: &T, booking_id: Uuid, entry: &str) -> i64 {
    let (v,): (i64,) = sqlx::query_as("SELECT COALESCE(sum(amount), 0)::bigint FROM ledger_entries WHERE booking_id = $1 AND entry_type = $2")
        .bind(booking_id)
        .bind(entry)
        .fetch_one(&t.ctx.pool)
        .await
        .unwrap();
    v
}

async fn sold(t: &T, room: &str, date: NaiveDate) -> i16 {
    let (v,): (i16,) =
        sqlx::query_as("SELECT sold FROM room_rates WHERE room_type_id = $1 AND stay_date = $2")
            .bind(Uuid::parse_str(room).unwrap())
            .bind(date)
            .fetch_one(&t.ctx.pool)
            .await
            .unwrap();
    v
}

/// 다음 재시도를 지금으로 당긴다 (테스트에서 backoff를 기다리지 않으려고)
async fn retry_now(t: &T) {
    sqlx::query("UPDATE outbox SET next_run_at = now() WHERE status = 'pending'")
        .execute(&t.ctx.pool)
        .await
        .unwrap();
}

fn rule_code(e: ProcessError) -> &'static str {
    match e {
        ProcessError::Rule(_, code, _) => code,
        other => panic!("업무 오류가 아님: {other}"),
    }
}

#[sqlx::test(migrator = "infra::db::MIGRATOR")]
async fn s10_s11_stay_confirm_then_cancel_with_full_refund(pool: PgPool) {
    let t = setup(pool).await;
    let offers = bookings::search(&t.ctx, stay(10, 12), None, 2)
        .await
        .unwrap();
    // mock 공급사 + 직접 계약 숙소가 섞여 나온다 (BR-100)
    assert!(offers.iter().any(|o| o.supplier == "mock_stay"));
    assert!(offers.iter().any(|o| o.supplier == "direct_sokcho"));
    let offer = offers.iter().find(|o| o.supplier == "mock_stay").unwrap();
    let q = bookings::quote(&t.ctx, &offer.offer_id, stay(10, 12), 2, Some(offer.amount))
        .await
        .unwrap();
    assert!(!q.changed);
    assert_eq!(q.free_cancel_until, Some(q.start_at - Duration::days(3)));

    let (order_no, total) = pay(&t, vec![guest(q.quote_id)], None).await;
    assert_eq!(total, q.amount);
    let (id, no, st) = booking_of(&t, &order_no).await;
    assert_eq!(
        st, "booking",
        "결제 승인과 같은 트랜잭션에서 booking (BR-83)"
    );
    jobs::drain(&t.ctx).await.unwrap();
    assert_eq!(status(&t, id).await, "confirmed");
    assert!(sent_texts(&t)
        .iter()
        .any(|s| s.contains("예약이 확정") && s.contains(&no)));
    assert_eq!(ledger_sum(&t, id, "sale").await, q.amount);
    assert_eq!(
        ledger_sum(&t, id, "vendor_cost").await,
        -(q.amount * 85 / 100)
    );

    // 취소 미리보기: 3일 전까지 100% (BR-85)
    let v = Viewer::Phone(&t.hash);
    let p = bookings::cancel_preview(&t.ctx, &no, v).await.unwrap();
    assert!(p.cancellable);
    assert_eq!((p.refund_rate_bps, p.refund_amount), (10_000, q.amount));
    let acc = bookings::request_cancel(&t.ctx, &no, v, Some(&t.hash))
        .await
        .unwrap();
    assert_eq!(acc.refund_amount, q.amount);
    assert_eq!(status(&t, id).await, "cancel_requested");
    // 같은 예약 두 번 취소 불가
    assert_eq!(
        rule_code(
            bookings::request_cancel(&t.ctx, &no, v, Some(&t.hash))
                .await
                .unwrap_err()
        ),
        "NOT_CANCELLABLE"
    );
    jobs::drain(&t.ctx).await.unwrap();
    assert_eq!(status(&t, id).await, "cancelled");
    let (rs, ps, os): (String, String, String) = sqlx::query_as(
        "SELECT r.status, p.status, o.status FROM refunds r JOIN payments p ON p.order_id = r.order_id JOIN orders o ON o.id = r.order_id WHERE r.id = $1",
    )
    .bind(acc.refund_id)
    .fetch_one(&t.ctx.pool)
    .await
    .unwrap();
    assert_eq!(
        (rs.as_str(), ps.as_str(), os.as_str()),
        ("completed", "cancelled", "refunded")
    );
    assert_eq!(ledger_sum(&t, id, "pg_cancel").await, -q.amount);
    assert_eq!(
        ledger_sum(&t, id, "vendor_recovery").await,
        q.amount * 85 / 100
    );
    assert!(sent_texts(&t)
        .iter()
        .any(|s| s.contains("예약 취소가 완료")));
    // 다른 사람은 볼 수 없다
    assert_eq!(
        rule_code(
            bookings::view(&t.ctx, &no, Viewer::Phone(b"other"))
                .await
                .unwrap_err()
        ),
        "NOT_FOUND"
    );
    let view = bookings::view(&t.ctx, &no, Viewer::Order(&order_no))
        .await
        .unwrap();
    assert_eq!(view.display_status, "cancelled");
}

#[sqlx::test(migrator = "infra::db::MIGRATOR")]
async fn br89_mixed_order_coupon_and_manual_confirm_car(pool: PgPool) {
    let t = setup(pool).await;
    let pickup = Utc::now() + Duration::days(5);
    let sched = Schedule::Car {
        pickup_at: pickup,
        return_at: pickup + Duration::days(2),
    };
    let offers = bookings::search(&t.ctx, sched, None, 1).await.unwrap();
    let q = bookings::quote(&t.ctx, &offers[0].offer_id, sched, 1, None)
        .await
        .unwrap();
    assert!(!q.conditions.is_empty(), "운전자 조건 안내 (BR-91)");
    // 운전자 생년 없으면 거절
    let err = orders::create_order(&t.ctx, &t.hash, order(vec![guest(q.quote_id)], Some(CAFE)))
        .await
        .unwrap_err();
    assert_eq!(rule_code(err), "DRIVER_REQUIRED");
    let car = BookingItemInput {
        driver_birth_year: Some(1990),
        ..guest(q.quote_id)
    };
    let (order_no, total) = pay(&t, vec![car], Some(CAFE)).await;
    assert_eq!(total, q.amount + 14_500);
    jobs::drain(&t.ctx).await.unwrap();

    // 쿠폰은 쿠폰 금액만 배분받아 발급된다
    let (paid, cstatus): (i64, String) = sqlx::query_as(
        "SELECT c.paid_amount, c.status FROM coupons c JOIN order_items oi ON oi.id = c.order_item_id JOIN orders o ON o.id = oi.order_id WHERE o.order_no = $1",
    )
    .bind(&order_no)
    .fetch_one(&t.ctx.pool)
    .await
    .unwrap();
    assert_eq!((paid, cstatus.as_str()), (14_500, "active"));
    // 렌터카는 수동 확정 공급사 → 확정 대기
    let (id, _, st) = booking_of(&t, &order_no).await;
    assert_eq!(st, "booking");
    assert_eq!(
        bookings::watch_pending(&t.ctx).await.unwrap(),
        Default::default()
    );
    t.car.confirm_pending(&id.to_string());
    let w = bookings::watch_pending(&t.ctx).await.unwrap();
    assert_eq!(w.confirmed, 1);
    assert_eq!(status(&t, id).await, "confirmed");
    let view = orders::order_view(&t.ctx, &order_no, Some(&t.hash))
        .await
        .unwrap();
    assert_eq!(view.bookings.len(), 1);
    assert_eq!(view.recipients.len(), 1);
}

#[sqlx::test(migrator = "infra::db::MIGRATOR")]
async fn br84_supplier_rejects_then_full_auto_refund(pool: PgPool) {
    let t = setup(pool).await;
    let offers = bookings::search(&t.ctx, stay(7, 8), None, 2).await.unwrap();
    let offer = offers.iter().find(|o| o.supplier == "mock_stay").unwrap();
    let q = bookings::quote(&t.ctx, &offer.offer_id, stay(7, 8), 2, None)
        .await
        .unwrap();
    let (order_no, total) = pay(&t, vec![guest(q.quote_id)], None).await;
    t.stay.push_fault(SupplierFault::Reject);
    jobs::drain(&t.ctx).await.unwrap();
    let (id, no, st) = booking_of(&t, &order_no).await;
    assert_eq!(st, "failed");
    let (kind, amount, rstatus): (String, i64, String) =
        sqlx::query_as("SELECT kind, refund_amount, status FROM refunds WHERE booking_id = $1")
            .bind(id)
            .fetch_one(&t.ctx.pool)
            .await
            .unwrap();
    assert_eq!(
        (kind.as_str(), amount, rstatus.as_str()),
        ("booking_failed", total, "completed")
    );
    assert!(sent_texts(&t)
        .iter()
        .any(|s| s.contains("확정되지 않아") && s.contains(&no)));
    assert_eq!(
        ledger_sum(&t, id, "sale").await + ledger_sum(&t, id, "pg_cancel").await,
        0
    );
}

#[sqlx::test(migrator = "infra::db::MIGRATOR")]
async fn br83_timeout_after_booking_is_looked_up_not_rebooked(pool: PgPool) {
    let t = setup(pool).await;
    let offers = bookings::search(&t.ctx, stay(7, 8), None, 2).await.unwrap();
    let offer = offers.iter().find(|o| o.supplier == "mock_stay").unwrap();
    let q = bookings::quote(&t.ctx, &offer.offer_id, stay(7, 8), 2, None)
        .await
        .unwrap();
    let (order_no, _) = pay(&t, vec![guest(q.quote_id)], None).await;
    t.stay.push_fault(SupplierFault::BookThenTimeout);
    jobs::drain(&t.ctx).await.unwrap();
    let (id, _, st) = booking_of(&t, &order_no).await;
    assert_eq!(st, "booking", "응답 유실 → 재시도 대기");
    retry_now(&t).await;
    jobs::drain(&t.ctx).await.unwrap();
    assert_eq!(status(&t, id).await, "confirmed");
    assert_eq!(
        t.stay.book_calls(),
        1,
        "재시도는 조회로 끝나고 다시 예약하지 않는다"
    );
}

#[sqlx::test(migrator = "infra::db::MIGRATOR")]
async fn br102_direct_instant_takes_and_returns_inventory(pool: PgPool) {
    let t = setup(pool).await;
    let offer_id = format!(
        "direct_sokcho:{}",
        direct::offer_ref(Uuid::parse_str(ROOM_INSTANT).unwrap())
    );
    let q = bookings::quote(&t.ctx, &offer_id, stay(10, 12), 2, None)
        .await
        .unwrap();
    assert_eq!(q.item_name, "속초 파도소리 스테이");
    let before = sold(&t, ROOM_INSTANT, days(10)).await;
    let (order_no, _) = pay(&t, vec![guest(q.quote_id)], None).await;
    assert_eq!(
        sold(&t, ROOM_INSTANT, days(10)).await,
        before,
        "재고는 결제 승인 후 예약 처리에서 차감 (BR-103)"
    );
    jobs::drain(&t.ctx).await.unwrap();
    let (id, no, st) = booking_of(&t, &order_no).await;
    assert_eq!(st, "confirmed");
    assert_eq!(sold(&t, ROOM_INSTANT, days(10)).await, before + 1);
    assert_eq!(sold(&t, ROOM_INSTANT, days(11)).await, before + 1);
    assert_eq!(
        sold(&t, ROOM_INSTANT, days(12)).await,
        0,
        "체크아웃 날은 숙박일이 아니다"
    );
    let (n,): (i64,) = sqlx::query_as("SELECT count(*) FROM partner_notices WHERE booking_id = $1")
        .bind(id)
        .fetch_one(&t.ctx.pool)
        .await
        .unwrap();
    assert_eq!(n, 1, "가맹점 새 예약 안내");
    // 7일 전 취소 → 무료 (3일 전까지 100%)
    bookings::request_cancel(&t.ctx, &no, Viewer::Phone(&t.hash), Some(&t.hash))
        .await
        .unwrap();
    jobs::drain(&t.ctx).await.unwrap();
    assert_eq!(status(&t, id).await, "cancelled");
    assert_eq!(sold(&t, ROOM_INSTANT, days(10)).await, before);
}

#[sqlx::test(migrator = "infra::db::MIGRATOR")]
async fn br102_last_room_sold_out_fails_and_refunds(pool: PgPool) {
    let t = setup(pool).await;
    let room = Uuid::parse_str(ROOM_INSTANT).unwrap();
    let offer_id = format!("direct_sokcho:{}", direct::offer_ref(room));
    let q = bookings::quote(&t.ctx, &offer_id, stay(20, 21), 2, None)
        .await
        .unwrap();
    // 견적 뒤에 다른 사람이 남은 객실을 모두 예약
    sqlx::query(
        "UPDATE room_rates SET sold = allotment WHERE room_type_id = $1 AND stay_date = $2",
    )
    .bind(room)
    .bind(days(20))
    .execute(&t.ctx.pool)
    .await
    .unwrap();
    let (order_no, total) = pay(&t, vec![guest(q.quote_id)], None).await;
    jobs::drain(&t.ctx).await.unwrap();
    let (id, _, st) = booking_of(&t, &order_no).await;
    assert_eq!(st, "failed");
    assert_eq!(ledger_sum(&t, id, "pg_cancel").await, -total);
    let (allot, s): (i16, i16) = sqlx::query_as(
        "SELECT allotment, sold FROM room_rates WHERE room_type_id = $1 AND stay_date = $2",
    )
    .bind(room)
    .bind(days(20))
    .fetch_one(&t.ctx.pool)
    .await
    .unwrap();
    assert_eq!(s, allot, "초과 판매 없음");
    // 이제 검색에도 안 나온다
    assert_eq!(
        rule_code(
            bookings::quote(&t.ctx, &offer_id, stay(20, 21), 2, None)
                .await
                .unwrap_err()
        ),
        "SOLD_OUT"
    );
}

#[sqlx::test(migrator = "infra::db::MIGRATOR")]
async fn br103_approval_reject_and_timeout(pool: PgPool) {
    let t = setup(pool).await;
    let offer_id = format!(
        "direct_sokcho:{}",
        direct::offer_ref(Uuid::parse_str(ROOM_APPROVAL).unwrap())
    );
    // ① 가맹점 거절
    let q = bookings::quote(&t.ctx, &offer_id, stay(15, 16), 2, None)
        .await
        .unwrap();
    let (order_no, _) = pay(&t, vec![guest(q.quote_id)], None).await;
    jobs::drain(&t.ctx).await.unwrap();
    let (id, no, st) = booking_of(&t, &order_no).await;
    assert_eq!(st, "awaiting_approval");
    assert_eq!(
        sold(&t, ROOM_APPROVAL, days(15)).await,
        1,
        "승인 대기 중에도 재고를 잡아 둔다"
    );
    assert_eq!(
        bookings::view(&t.ctx, &no, Viewer::Phone(&t.hash))
            .await
            .unwrap()
            .display_status,
        "awaiting_approval"
    );
    direct::reject(&t.ctx, id).await.unwrap();
    jobs::drain(&t.ctx).await.unwrap();
    assert_eq!(status(&t, id).await, "failed");
    assert_eq!(sold(&t, ROOM_APPROVAL, days(15)).await, 0);

    // ② 마감 초과 → 자동 거절
    let q = bookings::quote(&t.ctx, &offer_id, stay(15, 16), 2, None)
        .await
        .unwrap();
    let (order_no, _) = pay(&t, vec![guest(q.quote_id)], None).await;
    jobs::drain(&t.ctx).await.unwrap();
    let (id2, _, _) = booking_of(&t, &order_no).await;
    sqlx::query("UPDATE bookings SET approval_due_at = now() - interval '1 minute' WHERE id = $1")
        .bind(id2)
        .execute(&t.ctx.pool)
        .await
        .unwrap();
    assert_eq!(bookings::watch_pending(&t.ctx).await.unwrap().failed, 1);
    assert_eq!(status(&t, id2).await, "failed");

    // ③ 승인
    let q = bookings::quote(&t.ctx, &offer_id, stay(15, 16), 2, None)
        .await
        .unwrap();
    let (order_no, _) = pay(&t, vec![guest(q.quote_id)], None).await;
    jobs::drain(&t.ctx).await.unwrap();
    let (id3, no3, _) = booking_of(&t, &order_no).await;
    direct::approve(&t.ctx, id3).await.unwrap();
    let (s, r): (String, Option<String>) =
        sqlx::query_as("SELECT status, supplier_ref FROM bookings WHERE id = $1")
            .bind(id3)
            .fetch_one(&t.ctx.pool)
            .await
            .unwrap();
    assert_eq!((s.as_str(), r), ("confirmed", Some(no3)));
    assert_eq!(
        rule_code(direct::approve(&t.ctx, id3).await.unwrap_err()),
        "INVALID_STATE"
    );
}

#[sqlx::test(migrator = "infra::db::MIGRATOR")]
async fn order_rules_for_bookings(pool: PgPool) {
    let t = setup(pool).await;
    let offers = bookings::search(&t.ctx, stay(7, 8), None, 2).await.unwrap();
    let offer = offers.iter().find(|o| o.supplier == "mock_stay").unwrap();
    let q = bookings::quote(&t.ctx, &offer.offer_id, stay(7, 8), 2, None)
        .await
        .unwrap();

    // 선물 불가 (BR-88)
    let mut gift = order(vec![guest(q.quote_id)], Some(CAFE));
    gift.purpose = Purpose::Gift;
    gift.recipients = vec![orders::RecipientInput {
        name: None,
        phone: "010-3333-4444".into(),
    }];
    assert_eq!(
        rule_code(
            orders::create_order(&t.ctx, &t.hash, gift)
                .await
                .unwrap_err()
        ),
        "GIFT_NOT_ALLOWED"
    );
    // 제3자 제공 동의 없으면 거절 (BR-94)
    let mut no_terms = order(vec![guest(q.quote_id)], None);
    no_terms.agreed_term_ids.truncate(3);
    assert_eq!(
        rule_code(
            orders::create_order(&t.ctx, &t.hash, no_terms)
                .await
                .unwrap_err()
        ),
        "TERMS_REQUIRED"
    );
    // 견적 만료 (BR-82)
    sqlx::query("UPDATE booking_quotes SET created_at = now() - interval '1 hour', expires_at = now() - interval '45 minutes' WHERE id = $1")
        .bind(q.quote_id)
        .execute(&t.ctx.pool)
        .await
        .unwrap();
    assert_eq!(
        rule_code(
            orders::create_order(&t.ctx, &t.hash, order(vec![guest(q.quote_id)], None))
                .await
                .unwrap_err()
        ),
        "QUOTE_EXPIRED"
    );
    // 가격 변동은 changed로 알려 준다
    t.stay.set_price_drift(5_000);
    let q2 = bookings::quote(&t.ctx, &offer.offer_id, stay(7, 8), 2, Some(offer.amount))
        .await
        .unwrap();
    assert!(q2.changed);
    assert_eq!(q2.amount, offer.amount + 5_000);
    // 지난 날짜 거절
    assert_eq!(
        rule_code(
            bookings::search(&t.ctx, stay(-1, 1), None, 2)
                .await
                .unwrap_err()
        ),
        "INVALID_DATES"
    );
    // 이용 시작 후 취소 불가 (BR-86)
    t.stay.set_price_drift(0);
    let q3 = bookings::quote(&t.ctx, &offer.offer_id, stay(7, 8), 2, None)
        .await
        .unwrap();
    let (order_no, _) = pay(&t, vec![guest(q3.quote_id)], None).await;
    jobs::drain(&t.ctx).await.unwrap();
    let (id, no, _) = booking_of(&t, &order_no).await;
    sqlx::query("UPDATE bookings SET start_at = now() - interval '1 hour' WHERE id = $1")
        .bind(id)
        .execute(&t.ctx.pool)
        .await
        .unwrap();
    let p = bookings::cancel_preview(&t.ctx, &no, Viewer::Phone(&t.hash))
        .await
        .unwrap();
    assert!(!p.cancellable && p.disabled_reason.is_some());
    assert_eq!(
        rule_code(
            bookings::request_cancel(&t.ctx, &no, Viewer::Phone(&t.hash), None)
                .await
                .unwrap_err()
        ),
        "NOT_CANCELLABLE"
    );
    // 체크아웃 다음 날 0시가 지나면 이용 완료 (BR-90)
    sqlx::query("UPDATE bookings SET end_at = now() - interval '2 days', start_at = now() - interval '3 days' WHERE id = $1").bind(id).execute(&t.ctx.pool).await.unwrap();
    assert_eq!(bookings::complete_finished(&t.ctx).await.unwrap(), 1);
    assert_eq!(status(&t, id).await, "completed");
}

#[sqlx::test(migrator = "infra::db::MIGRATOR")]
async fn br87_supplier_side_cancel_by_webhook_and_reconcile(pool: PgPool) {
    let t = setup(pool).await;
    let offers = bookings::search(&t.ctx, stay(9, 10), None, 2)
        .await
        .unwrap();
    let offer = offers.iter().find(|o| o.supplier == "mock_stay").unwrap();
    let mut ids = vec![];
    for _ in 0..2 {
        let q = bookings::quote(&t.ctx, &offer.offer_id, stay(9, 10), 2, None)
            .await
            .unwrap();
        let (order_no, _) = pay(&t, vec![guest(q.quote_id)], None).await;
        jobs::drain(&t.ctx).await.unwrap();
        ids.push(booking_of(&t, &order_no).await.0);
    }
    // ① 웹훅: 서명이 틀리면 거절, 맞으면 조회로 확인 후 반영. 같은 이벤트는 한 번만
    t.stay.cancel_by_supplier(&ids[0].to_string());
    let body = serde_json::json!({ "eventKey": "ev-1", "bookingId": ids[0] }).to_string();
    let bad = bookings::webhook(&t.ctx, "mock_stay", &[], body.as_bytes())
        .await
        .unwrap_err();
    assert_eq!(rule_code(bad), "BAD_SIGNATURE");
    // 예전 고정 헤더, 다른 본문에 대한 서명, 5분 지난 서명은 모두 거절
    let fixed = vec![("x-mock-signature".to_string(), "ok".to_string())];
    assert_eq!(
        rule_code(
            bookings::webhook(&t.ctx, "mock_stay", &fixed, body.as_bytes())
                .await
                .unwrap_err()
        ),
        "BAD_SIGNATURE"
    );
    let other = t.stay.webhook_headers(b"{}");
    assert_eq!(
        rule_code(
            bookings::webhook(&t.ctx, "mock_stay", &other, body.as_bytes())
                .await
                .unwrap_err()
        ),
        "BAD_SIGNATURE"
    );
    let old = integrations::webhook::signed_headers(
        integrations::supplier::MOCK_WEBHOOK_SECRET,
        body.as_bytes(),
        chrono::Utc::now().timestamp() - 600,
    );
    assert_eq!(
        rule_code(
            bookings::webhook(&t.ctx, "mock_stay", &old, body.as_bytes())
                .await
                .unwrap_err()
        ),
        "BAD_SIGNATURE"
    );
    let h = t.stay.webhook_headers(body.as_bytes());
    bookings::webhook(&t.ctx, "mock_stay", &h, body.as_bytes())
        .await
        .unwrap();
    bookings::webhook(&t.ctx, "mock_stay", &h, body.as_bytes())
        .await
        .unwrap();
    assert_eq!(status(&t, ids[0]).await, "cancelled_by_supplier");
    jobs::drain(&t.ctx).await.unwrap();
    let (n,): (i64,) = sqlx::query_as("SELECT count(*) FROM refunds WHERE booking_id = $1 AND kind = 'supplier_cancel' AND status = 'completed'")
        .bind(ids[0])
        .fetch_one(&t.ctx.pool)
        .await
        .unwrap();
    assert_eq!(n, 1);
    assert!(sent_texts(&t).iter().any(|s| s.contains("숙소 사정으로")));

    // ② 웹훅이 없을 때: 매일 대사로 찾는다
    t.stay.cancel_by_supplier(&ids[1].to_string());
    assert_eq!(bookings::reconcile(&t.ctx).await.unwrap(), 1);
    assert_eq!(status(&t, ids[1]).await, "cancelled_by_supplier");
}

#[sqlx::test(migrator = "infra::db::MIGRATOR")]
async fn br86_supplier_cancel_error_goes_to_review_without_refund(pool: PgPool) {
    let t = setup(pool).await;
    let offers = bookings::search(&t.ctx, stay(9, 10), None, 2)
        .await
        .unwrap();
    let offer = offers.iter().find(|o| o.supplier == "mock_stay").unwrap();
    let q = bookings::quote(&t.ctx, &offer.offer_id, stay(9, 10), 2, None)
        .await
        .unwrap();
    let (order_no, _) = pay(&t, vec![guest(q.quote_id)], None).await;
    jobs::drain(&t.ctx).await.unwrap();
    let (id, no, _) = booking_of(&t, &order_no).await;
    t.stay
        .push_fault(SupplierFault::Error(ErrorKind::Permanent));
    let acc = bookings::request_cancel(&t.ctx, &no, Viewer::Phone(&t.hash), Some(&t.hash))
        .await
        .unwrap();
    jobs::drain(&t.ctx).await.unwrap();
    assert_eq!(status(&t, id).await, "needs_review");
    let (rs, vc): (String, String) =
        sqlx::query_as("SELECT status, vendor_cancel FROM refunds WHERE id = $1")
            .bind(acc.refund_id)
            .fetch_one(&t.ctx.pool)
            .await
            .unwrap();
    assert_eq!((rs.as_str(), vc.as_str()), ("needs_review", "failed_error"));
    assert_eq!(
        ledger_sum(&t, id, "pg_cancel").await,
        0,
        "공급사 취소 전에는 돈을 돌려주지 않는다"
    );
}
