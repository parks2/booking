//! 예약·벤더 정산 (BR-93·95·105): 직접 계약 숙소 예약은 가맹점 정산에, 공급사 예약·벤더 쿠폰은 원장 대사로, 항공은 제휴 기록
use chrono::{DateTime, Datelike, Duration, NaiveDate, Utc};
use domain::order::Purpose;
use infra::crypto::Crypto;
use infra::process::admin_auth::{create_admin, AdminUser, Role};
use infra::process::auth::{self, Purpose as OtpPurpose};
use infra::process::bookings::{self, BookingItemInput, Schedule};
use infra::process::orders::{self, CouponItemInput, CreateOrder};
use infra::process::partner_settlements::{self as ps, AffiliateInput, PartnerSettlementFilter};
use infra::process::payments::{self, ConfirmOutcome};
use infra::process::settlements::{self as st, SettleAccountInput};
use infra::process::{direct, jobs, refunds, ProcessError, Settings};
use infra::Ctx;
use integrations::messaging::{Body, MockMessenger};
use integrations::supplier::{Capabilities, MockSupplier, SupplierKind};
use integrations::voucher::MockVendor;
use integrations::Integrations;
use sqlx::PgPool;
use std::sync::Arc;
use uuid::Uuid;

const SEED: &str = include_str!("../../../seeds/dev.sql");
const CAFE: &str = "01940000-0000-7000-8004-000000000003"; // 벤더 쿠폰 14,500원
const ROOM_INSTANT: &str = "01940000-0000-7000-8008-000000000001";
const SOKCHO_STAY: &str = "01940000-0000-7000-8003-000000000003"; // 직접 계약 숙소 가맹점 (수수료 10%)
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
    T { ctx, hash }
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

fn code(e: ProcessError) -> &'static str {
    match e {
        ProcessError::Rule(_, code, _) => code,
        other => panic!("업무 오류가 아님: {other}"),
    }
}

/// 지난달 "YYYY-MM"과 그 달 중간 시각
fn last_month(now: DateTime<Utc>) -> (String, DateTime<Utc>) {
    let first = domain::time::kst_date(now).with_day(1).unwrap();
    let mid = (first - Duration::days(1)).with_day(15).unwrap();
    (
        mid.format("%Y-%m").to_string(),
        (mid.and_hms_opt(3, 0, 0).unwrap()).and_utc(),
    )
}

/// 이번 달 "YYYY-MM"과, 이번 달이 끝난 것으로 볼 기준 시각 (다음 달 2일)
fn this_month_closed(now: DateTime<Utc>) -> (String, DateTime<Utc>) {
    let today = domain::time::kst_date(now);
    let next = (today.with_day(28).unwrap() + Duration::days(5))
        .with_day(2)
        .unwrap();
    (
        today.format("%Y-%m").to_string(),
        next.and_hms_opt(3, 0, 0).unwrap().and_utc(),
    )
}

/// BR-105: 직접 계약 숙소의 이용 완료 예약은 가맹점 월 정산에 쿠폰과 함께 들어가고, 지급하면 원장에 남는다
#[sqlx::test(migrator = "infra::db::MIGRATOR")]
async fn br105_direct_stay_bookings_in_merchant_settlement(pool: PgPool) {
    let t = setup(pool).await;
    let fin1 = admin(&t, "fin1@example.com", Role::Finance).await;
    let fin2 = admin(&t, "fin2@example.com", Role::Finance).await;
    let offer = format!(
        "direct_sokcho:{}",
        direct::offer_ref(Uuid::parse_str(ROOM_INSTANT).unwrap())
    );
    let q = bookings::quote(&t.ctx, &offer, stay(10, 12), 2, None)
        .await
        .unwrap();
    let order_no = pay(&t, vec![q.quote_id], None).await;
    let (bid, bno, amount): (Uuid, String, i64) = sqlx::query_as(
        "SELECT b.id, b.booking_no, b.amount FROM bookings b JOIN orders o ON o.id = b.order_id WHERE o.order_no = $1",
    )
    .bind(&order_no)
    .fetch_one(&t.ctx.pool)
    .await
    .unwrap();
    let now = Utc::now();
    let (month, mid) = last_month(now);
    // 확정만 된 예약은 정산하지 않는다
    let r = st::generate(&t.ctx, &fin1, &month, now).await.unwrap();
    assert_eq!(r.created, 0, "이용 완료 전");
    // 지난달 이용 완료로 (테스트용)
    sqlx::query("UPDATE bookings SET status = 'completed', completed_at = $2 WHERE id = $1")
        .bind(bid)
        .bind(mid)
        .execute(&t.ctx.pool)
        .await
        .unwrap();
    let r = st::generate(&t.ctx, &fin1, &month, now).await.unwrap();
    assert_eq!(r.created, 1);
    let s = &r.settlements[0];
    assert_eq!(s.merchant_id.to_string(), SOKCHO_STAY);
    assert_eq!(
        (s.used_count, s.booking_count, s.gross_amount),
        (1, 1, amount)
    );
    assert_eq!(s.commission, amount / 10, "수수료 10% 버림");
    let d = st::detail(&t.ctx, &fin1, s.id).await.unwrap();
    let it = &d.items[0];
    assert_eq!(
        (
            it.kind.as_str(),
            it.booking_no.as_deref(),
            it.coupon_id,
            it.amount
        ),
        ("booking", Some(bno.as_str()), None, amount)
    );
    assert_eq!(it.product_name, "속초 파도소리 스테이 · 오션 디럭스 더블");
    let (_, csv) = st::items_csv(&t.ctx, &fin1, s.id).await.unwrap();
    assert!(csv.contains(&format!("예약 {bno}")), "{csv}");
    // 다시 만들어도 한 번만
    let r = st::generate(&t.ctx, &fin1, &month, now).await.unwrap();
    assert_eq!((r.created, r.regenerated), (0, 1));
    // 계좌 → 확정(fin1) → 지급(fin2) → 원장 merchant_payout (예약 행)
    st::set_settle_account(
        &t.ctx,
        &fin2,
        Uuid::parse_str(SOKCHO_STAY).unwrap(),
        &SettleAccountInput {
            bank_code: "004".into(),
            account: "110-1234-5678".into(),
            holder: "속초 파도소리 스테이".into(),
            manual_confirmed: false,
        },
    )
    .await
    .unwrap();
    let sid = r.settlements[0].id;
    st::confirm(&t.ctx, &fin1, sid).await.unwrap();
    st::mark_paid(&t.ctx, &fin2, sid).await.unwrap();
    let (payout,): (i64,) = sqlx::query_as(
        "SELECT sum(amount)::bigint FROM ledger_entries WHERE booking_id = $1 AND entry_type = 'merchant_payout'",
    )
    .bind(bid)
    .fetch_one(&t.ctx.pool)
    .await
    .unwrap();
    assert_eq!(payout, -(amount - amount / 10));
}

/// BR-93: 공급사 예약·벤더 쿠폰의 원장(매입 − 회수)과 상대 정산서를 건별로 맞추고, 차이는 사유를 남겨 확정, 다른 사람이 지급
#[sqlx::test(migrator = "infra::db::MIGRATOR")]
async fn br93_vendor_and_supplier_statement_reconcile(pool: PgPool) {
    let t = setup(pool).await;
    let fin1 = admin(&t, "fin1@example.com", Role::Finance).await;
    let fin2 = admin(&t, "fin2@example.com", Role::Finance).await;
    let viewer = admin(&t, "viewer@example.com", Role::Viewer).await;
    sqlx::query("UPDATE products SET cost_price = 13000 WHERE id = $1::uuid")
        .bind(CAFE)
        .execute(&t.ctx.pool)
        .await
        .unwrap();
    // 공급사 숙소 예약 + 벤더 쿠폰 2장 (한 장은 청약철회 → 벤더 취소 → 회수)
    let offers = bookings::search(&t.ctx, stay(10, 12), None, 2)
        .await
        .unwrap();
    let offer = offers
        .iter()
        .find(|o| o.offer_id.starts_with("mock_stay:"))
        .unwrap();
    let q = bookings::quote(&t.ctx, &offer.offer_id, stay(10, 12), 2, None)
        .await
        .unwrap();
    let order_no = pay(&t, vec![q.quote_id], Some(CAFE)).await;
    let order2 = pay(&t, vec![], Some(CAFE)).await;
    let (sref, net): (String, i64) = sqlx::query_as(
        "SELECT b.supplier_ref, b.net_cost FROM bookings b JOIN orders o ON o.id = b.order_id WHERE o.order_no = $1",
    )
    .bind(&order_no)
    .fetch_one(&t.ctx.pool)
    .await
    .unwrap();
    let coupons: Vec<(Uuid, String, String)> = sqlx::query_as(
        "SELECT c.id, c.vendor_tr_id, o.order_no FROM coupons c JOIN order_items oi ON oi.id = c.order_item_id
         JOIN orders o ON o.id = oi.order_id WHERE o.order_no = ANY($1) ORDER BY o.order_no",
    )
    .bind(vec![order_no.clone(), order2.clone()])
    .fetch_all(&t.ctx.pool)
    .await
    .unwrap();
    assert_eq!(coupons.len(), 2);
    let (cancel_id, cancel_tr, cancel_order) = &coupons[1];
    refunds::withdraw(&t.ctx, cancel_order, *cancel_id, &t.hash)
        .await
        .unwrap();
    jobs::drain(&t.ctx).await.unwrap();
    let (rec,): (i64,) = sqlx::query_as(
        "SELECT COALESCE(sum(amount), 0)::bigint FROM ledger_entries WHERE coupon_id = $1 AND entry_type IN ('vendor_cost','vendor_recovery')",
    )
    .bind(cancel_id)
    .fetch_one(&t.ctx.pool)
    .await
    .unwrap();
    assert_eq!(rec, 0, "취소한 쿠폰은 매입 −13,000 + 회수 +13,000");
    let kept_tr = &coupons[0].1;

    let (month, closed) = this_month_closed(Utc::now());
    assert_eq!(
        code(
            ps::generate(&t.ctx, &fin1, &month, Utc::now())
                .await
                .unwrap_err()
        ),
        "MONTH_NOT_CLOSED"
    );
    assert_eq!(
        code(
            ps::generate(&t.ctx, &viewer, &month, closed)
                .await
                .unwrap_err()
        ),
        "FORBIDDEN"
    );
    let r = ps::generate(&t.ctx, &fin1, &month, closed).await.unwrap();
    assert_eq!((r.created, r.regenerated, r.locked), (2, 0, 0));
    let list = ps::list(
        &t.ctx,
        &viewer,
        &PartnerSettlementFilter {
            month: Some(month.clone()),
            ..Default::default()
        },
        &Default::default(),
    )
    .await
    .unwrap();
    assert_eq!(list.total, 2);
    let vendor = list
        .items
        .iter()
        .find(|s| s.partner_kind == "vendor")
        .unwrap();
    let supplier = list
        .items
        .iter()
        .find(|s| s.partner_kind == "supplier")
        .unwrap();
    assert_eq!(
        (vendor.expected_count, vendor.expected_amount),
        (2, 13000),
        "한 장은 매입·회수가 같은 달 → 0원 건"
    );
    assert_eq!(
        (supplier.expected_count, supplier.expected_amount),
        (1, net)
    );
    assert_eq!(supplier.supplier_kind.as_deref(), Some("stay"));

    // 정산서 전에는 확정 못 함
    assert_eq!(
        code(
            ps::confirm(&t.ctx, &fin1, supplier.id, None)
                .await
                .unwrap_err()
        ),
        "NO_STATEMENT"
    );
    // 공급사: 그대로 일치 → 사유 없이 확정
    let d = ps::upload_statement(
        &t.ctx,
        &fin1,
        supplier.id,
        &format!("예약번호,금액\n{sref},\"{net}\"\n"),
    )
    .await
    .unwrap();
    assert_eq!(
        (d.summary.mismatch_count, d.lines[0].result.as_str()),
        (0, "matched")
    );
    let d = ps::confirm(&t.ctx, &fin1, supplier.id, None).await.unwrap();
    assert_eq!(
        (d.summary.status.as_str(), d.summary.payout_amount),
        ("confirmed", Some(net))
    );
    assert_eq!(
        code(
            ps::upload_statement(&t.ctx, &fin1, supplier.id, "x,1")
                .await
                .unwrap_err()
        ),
        "SETTLEMENT_STATE"
    );

    // 벤더: 금액 차이 1건, 우리에게 없는 건 1건, 취소한 쿠폰은 청구 0원(일치)
    assert_eq!(
        code(
            ps::upload_statement(&t.ctx, &fin1, vendor.id, "C1,abc")
                .await
                .unwrap_err()
        ),
        "STATEMENT_FORMAT"
    );
    let d = ps::upload_statement(
        &t.ctx,
        &fin1,
        vendor.id,
        &format!("{kept_tr},12500\n{cancel_tr},13000\n{cancel_tr},-13000\nCUNKNOWN,4000\n"),
    )
    .await
    .unwrap();
    assert_eq!(
        (
            d.summary.statement_count,
            d.summary.statement_amount,
            d.summary.mismatch_count
        ),
        (Some(3), Some(16500), 2)
    );
    let res = |r: &str| {
        d.lines
            .iter()
            .find(|l| l.r#ref == r)
            .map(|l| l.result.clone())
            .unwrap()
    };
    assert_eq!(res(kept_tr), "amount_diff");
    assert_eq!(res(cancel_tr), "matched");
    assert_eq!(res("CUNKNOWN"), "missing_in_ledger");
    assert_eq!(d.lines[0].result, "amount_diff", "다른 건이 먼저");
    assert_eq!(
        code(
            ps::confirm(&t.ctx, &fin1, vendor.id, Some(" "))
                .await
                .unwrap_err()
        ),
        "DIFF_REASON_REQUIRED"
    );
    let d = ps::confirm(
        &t.ctx,
        &fin1,
        vendor.id,
        Some("벤더 할인 반영, 미확인 건은 다음 달 확인"),
    )
    .await
    .unwrap();
    assert_eq!(d.summary.payout_amount, Some(16500), "지급액은 정산서 금액");
    assert_eq!(
        code(ps::mark_paid(&t.ctx, &fin1, vendor.id).await.unwrap_err()),
        "SAME_ADMIN"
    );
    let d = ps::mark_paid(&t.ctx, &fin2, vendor.id).await.unwrap();
    assert_eq!(
        (d.summary.status.as_str(), d.summary.paid_by.as_deref()),
        ("paid", Some("fin2@example.com"))
    );
    // 다시 만들어도 확정·지급분은 그대로
    let r = ps::generate(&t.ctx, &fin1, &month, closed).await.unwrap();
    assert_eq!(r.locked, 2);
}

/// BR-95: 항공 제휴는 끝난 달 보고를 기록하고, 기록한 사람과 다른 사람이 입금을 확인한다
#[sqlx::test(migrator = "infra::db::MIGRATOR")]
async fn br95_flight_affiliate_month(pool: PgPool) {
    let t = setup(pool).await;
    let fin1 = admin(&t, "fin1@example.com", Role::Finance).await;
    let fin2 = admin(&t, "fin2@example.com", Role::Finance).await;
    for _ in 0..3 {
        bookings::flight_handoff(&t.ctx, "GMP", "CJU", days(20), 1)
            .await
            .unwrap();
    }
    let (month, closed) = this_month_closed(Utc::now());
    let m = ps::affiliate_month(&t.ctx, &fin1, &month).await.unwrap();
    assert_eq!((m.clicks, m.status.as_str()), (3, "none"));
    let input = AffiliateInput {
        reported_clicks: Some(3),
        reported_bookings: 1,
        commission_amount: 2400,
        memo: Some("제휴처 12월 보고서".into()),
    };
    assert_eq!(
        code(
            ps::record_affiliate(&t.ctx, &fin1, &month, &input, Utc::now())
                .await
                .unwrap_err()
        ),
        "MONTH_NOT_CLOSED"
    );
    let m = ps::record_affiliate(&t.ctx, &fin1, &month, &input, closed)
        .await
        .unwrap();
    assert_eq!(
        (m.status.as_str(), m.commission_amount, m.clicks),
        ("recorded", 2400, 3)
    );
    assert_eq!(
        code(
            ps::affiliate_received(&t.ctx, &fin1, &month)
                .await
                .unwrap_err()
        ),
        "SAME_ADMIN"
    );
    let m = ps::affiliate_received(&t.ctx, &fin2, &month).await.unwrap();
    assert_eq!(
        (m.status.as_str(), m.received_by.as_deref()),
        ("received", Some("fin2@example.com"))
    );
    assert_eq!(
        code(
            ps::record_affiliate(&t.ctx, &fin1, &month, &input, closed)
                .await
                .unwrap_err()
        ),
        "SETTLEMENT_STATE"
    );
}
