//! 쿠폰 발급 후: 도달 동기화(R-22), 7일 청약철회(BR-40), 연장(BR-41), 쿠폰 페이지(R-02), 만료(BR-51)
use domain::order::Purpose;
use infra::crypto::Crypto;
use infra::process::auth::{self, Purpose as OtpPurpose};
use infra::process::orders::{self, CouponItemInput, CreateOrder};
use infra::process::{
    coupon_page, coupons, jobs, notifications, payments, refunds, ProcessError, Settings,
};
use infra::Ctx;
use integrations::messaging::{Body, LookupResult, MockMessenger};
use integrations::voucher::MockVendor;
use integrations::Integrations;
use sqlx::PgPool;
use std::sync::Arc;
use uuid::Uuid;

const SEED: &str = include_str!("../../../seeds/dev.sql");
const SURF: &str = "01940000-0000-7000-8004-000000000001"; // 직접 발행 45,000원
const CAFE: &str = "01940000-0000-7000-8004-000000000003"; // 벤더 14,500원
const TERMS: [&str; 3] = [
    "01940000-0000-7000-8006-000000000001",
    "01940000-0000-7000-8006-000000000002",
    "01940000-0000-7000-8006-000000000003",
];
const BUYER: &str = "010-1111-2222";

struct T {
    ctx: Ctx,
    sms: Arc<MockMessenger>,
    vendor: Arc<MockVendor>,
    hash: Vec<u8>,
}

fn text(b: &Body) -> String {
    match b {
        Body::Sms { text }
        | Body::Lms { text, .. }
        | Body::Mms { text, .. }
        | Body::Alimtalk { text, .. } => text.clone(),
    }
}

async fn setup(pool: PgPool) -> T {
    sqlx::raw_sql(SEED).execute(&pool).await.unwrap();
    let sms = Arc::new(MockMessenger::new());
    let vendor = Arc::new(MockVendor::new());
    let ext = Integrations::builder()
        .messenger(sms.clone())
        .vendor("mock", vendor.clone())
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
        vendor,
        hash,
    }
}

/// 나에게 구매 → 결제 → 발급·발송까지. (주문번호, 쿠폰 ID)
async fn buy(t: &T, product: &str) -> (String, Uuid) {
    let o = orders::create_order(
        &t.ctx,
        &t.hash,
        CreateOrder {
            purpose: Purpose::SelfUse,
            coupon: Some(CouponItemInput {
                product_id: Uuid::parse_str(product).unwrap(),
                quantity: 1,
            }),
            bookings: vec![],
            recipients: vec![],
            message_card: None,
            buyer_name: "김민지".into(),
            buyer_phone: BUYER.into(),
            agreed_term_ids: TERMS.iter().map(|s| Uuid::parse_str(s).unwrap()).collect(),
        },
    )
    .await
    .unwrap();
    payments::confirm(
        &t.ctx,
        &t.hash,
        &format!("pk_{}", o.order_no),
        &o.order_no,
        o.total,
    )
    .await
    .unwrap();
    jobs::drain(&t.ctx).await.unwrap();
    let (id,): (Uuid,) = sqlx::query_as(
        "SELECT c.id FROM coupons c JOIN order_items oi ON oi.id = c.order_item_id JOIN orders o ON o.id = oi.order_id WHERE o.order_no = $1",
    )
    .bind(&o.order_no)
    .fetch_one(&t.ctx.pool)
    .await
    .unwrap();
    (o.order_no, id)
}

async fn coupon_status(t: &T, id: Uuid) -> String {
    let (s,): (String,) = sqlx::query_as("SELECT status FROM coupons WHERE id = $1")
        .bind(id)
        .fetch_one(&t.ctx.pool)
        .await
        .unwrap();
    s
}

/// 접수 1분 뒤부터 조회하므로 시각을 당긴다
async fn age_notifications(t: &T) {
    sqlx::query("UPDATE notifications SET accepted_at = now() - interval '2 minutes' WHERE status = 'accepted'")
        .execute(&t.ctx.pool)
        .await
        .unwrap();
}

fn code(e: ProcessError) -> &'static str {
    match e {
        ProcessError::Rule(_, c, _) => c,
        other => panic!("업무 오류가 아님: {other}"),
    }
}

#[sqlx::test(migrator = "infra::db::MIGRATOR")]
async fn r22_delivery_sync_sets_withdrawal_base(pool: PgPool) {
    let t = setup(pool).await;
    let (_, id) = buy(&t, CAFE).await;
    t.sms.deliver_all();
    assert_eq!(
        notifications::sync_unresolved(&t.ctx).await.unwrap(),
        0,
        "접수 1분 안에는 조회하지 않는다"
    );
    age_notifications(&t).await;
    assert!(notifications::sync_unresolved(&t.ctx).await.unwrap() >= 1);
    let (delivered,): (Option<chrono::DateTime<chrono::Utc>>,) =
        sqlx::query_as("SELECT delivered_at FROM coupons WHERE id = $1")
            .bind(id)
            .fetch_one(&t.ctx.pool)
            .await
            .unwrap();
    assert!(delivered.is_some());

    // 실패 결과도 반영
    let (_, id2) = buy(&t, CAFE).await;
    t.sms.set_result_for(
        "01011112222",
        LookupResult::Failed {
            code: "3059".into(),
        },
    );
    age_notifications(&t).await;
    notifications::sync_unresolved(&t.ctx).await.unwrap();
    let (st, fc): (String, Option<String>) =
        sqlx::query_as("SELECT status, fail_code FROM notifications WHERE coupon_id = $1")
            .bind(id2)
            .fetch_one(&t.ctx.pool)
            .await
            .unwrap();
    assert_eq!((st.as_str(), fc.as_deref()), ("failed", Some("3059")));
}

#[sqlx::test(migrator = "infra::db::MIGRATOR")]
async fn br40_vendor_coupon_withdrawal_cancels_vendor_then_pg(pool: PgPool) {
    let t = setup(pool).await;
    let (order_no, id) = buy(&t, CAFE).await;
    // 다른 사람·다른 주문번호로는 404
    assert_eq!(
        code(
            refunds::withdraw(&t.ctx, &order_no, id, b"other")
                .await
                .unwrap_err()
        ),
        "NOT_FOUND"
    );
    assert_eq!(
        code(
            refunds::withdraw(&t.ctx, "O0000000000XX", id, &t.hash)
                .await
                .unwrap_err()
        ),
        "NOT_FOUND"
    );

    let acc = refunds::withdraw(&t.ctx, &order_no, id, &t.hash)
        .await
        .unwrap();
    assert_eq!(acc.refund_amount, 14_500);
    assert_eq!(coupon_status(&t, id).await, "refund_pending");
    assert_eq!(
        code(
            refunds::withdraw(&t.ctx, &order_no, id, &t.hash)
                .await
                .unwrap_err()
        ),
        "NOT_WITHDRAWABLE"
    );
    jobs::drain(&t.ctx).await.unwrap();
    assert_eq!(coupon_status(&t, id).await, "cancelled");
    let (rs, vc, due): (String, String, Option<chrono::DateTime<chrono::Utc>>) =
        sqlx::query_as("SELECT status, vendor_cancel, due_at FROM refunds WHERE id = $1")
            .bind(acc.refund_id)
            .fetch_one(&t.ctx.pool)
            .await
            .unwrap();
    assert_eq!((rs.as_str(), vc.as_str()), ("completed", "succeeded"));
    assert!(due.is_some(), "3영업일 환급 기한 (R-22)");
    let (sum,): (i64,) = sqlx::query_as("SELECT COALESCE(sum(amount), 0)::bigint FROM ledger_entries WHERE coupon_id = $1 AND entry_type IN ('sale', 'pg_cancel')")
        .bind(id)
        .fetch_one(&t.ctx.pool)
        .await
        .unwrap();
    assert_eq!(sum, 0);
    assert!(t
        .sms
        .sent()
        .iter()
        .any(|m| text(&m.body).contains("환불이 완료")));
}

#[sqlx::test(migrator = "infra::db::MIGRATOR")]
async fn br40_used_at_vendor_rejects_withdrawal_without_refund(pool: PgPool) {
    let t = setup(pool).await;
    let (order_no, id) = buy(&t, CAFE).await;
    t.vendor.mark_used(&coupons::vendor_tr_id(id));
    let acc = refunds::withdraw(&t.ctx, &order_no, id, &t.hash)
        .await
        .unwrap();
    jobs::drain(&t.ctx).await.unwrap();
    assert_eq!(coupon_status(&t, id).await, "used");
    let (rs, vc): (String, String) =
        sqlx::query_as("SELECT status, vendor_cancel FROM refunds WHERE id = $1")
            .bind(acc.refund_id)
            .fetch_one(&t.ctx.pool)
            .await
            .unwrap();
    assert_eq!((rs.as_str(), vc.as_str()), ("rejected", "failed_used"));
    let (n,): (i64,) = sqlx::query_as(
        "SELECT count(*) FROM ledger_entries WHERE coupon_id = $1 AND entry_type = 'pg_cancel'",
    )
    .bind(id)
    .fetch_one(&t.ctx.pool)
    .await
    .unwrap();
    assert_eq!(n, 0, "벤더가 사용됨이라고 하면 돈은 나가지 않는다");
}

#[sqlx::test(migrator = "infra::db::MIGRATOR")]
async fn br40_direct_coupon_and_seven_day_limit(pool: PgPool) {
    let t = setup(pool).await;
    let (order_no, id) = buy(&t, SURF).await;
    refunds::withdraw(&t.ctx, &order_no, id, &t.hash)
        .await
        .unwrap();
    jobs::drain(&t.ctx).await.unwrap();
    assert_eq!(
        coupon_status(&t, id).await,
        "cancelled",
        "직접 발행 쿠폰은 벤더 취소 없이 바로 환불"
    );

    let (order_no, id) = buy(&t, SURF).await;
    sqlx::query("UPDATE coupons SET delivered_at = now() - interval '8 days' WHERE id = $1")
        .bind(id)
        .execute(&t.ctx.pool)
        .await
        .unwrap();
    assert_eq!(
        code(
            refunds::withdraw(&t.ctx, &order_no, id, &t.hash)
                .await
                .unwrap_err()
        ),
        "WITHDRAWAL_EXPIRED"
    );
}

#[sqlx::test(migrator = "infra::db::MIGRATOR")]
async fn br41_extension_via_coupon_page(pool: PgPool) {
    let t = setup(pool).await;
    let (_, id) = buy(&t, CAFE).await;
    let token = t.ctx.crypto.link_token(id, 1);
    let page = coupon_page::page(&t.ctx, &token).await.unwrap();
    assert_eq!(page.status, "active");
    assert!(page.code.is_some());
    let before = page.valid_until;
    let preview = page.extend_preview.unwrap();
    assert!(page.actions[0].enabled);

    let acc = coupon_page::request_extension(&t.ctx, &token)
        .await
        .unwrap();
    assert_eq!(
        (acc.status, acc.new_valid_until),
        ("pending_vendor", preview)
    );
    // 벤더 성공 전에는 유효기간이 그대로, 대기 중 연장은 1건
    assert_eq!(
        coupon_page::page(&t.ctx, &token).await.unwrap().valid_until,
        before
    );
    assert_eq!(
        code(
            coupon_page::request_extension(&t.ctx, &token)
                .await
                .unwrap_err()
        ),
        "NOT_EXTENDABLE"
    );
    jobs::drain(&t.ctx).await.unwrap();
    let after = coupon_page::page(&t.ctx, &token).await.unwrap();
    assert_eq!(after.valid_until, preview);
    assert!(!after.extension_pending);

    // 직접 발행 쿠폰은 바로 반영
    let (_, sid) = buy(&t, SURF).await;
    let s = coupon_page::request_extension(&t.ctx, &t.ctx.crypto.link_token(sid, 1))
        .await
        .unwrap();
    assert_eq!(s.status, "applied");
}

#[sqlx::test(migrator = "infra::db::MIGRATOR")]
async fn r02_link_tokens_and_br51_expiry(pool: PgPool) {
    let t = setup(pool).await;
    let (_, id) = buy(&t, CAFE).await;
    let token = t.ctx.crypto.link_token(id, 1);
    assert_eq!(
        code(coupon_page::page(&t.ctx, "not-a-token").await.unwrap_err()),
        "NOT_FOUND"
    );
    sqlx::query(
        "UPDATE coupons SET token_version = 2, token_revoked_reason = 'reissued' WHERE id = $1",
    )
    .bind(id)
    .execute(&t.ctx.pool)
    .await
    .unwrap();
    assert_eq!(
        code(coupon_page::page(&t.ctx, &token).await.unwrap_err()),
        "LINK_REISSUED"
    );
    let token2 = t.ctx.crypto.link_token(id, 2);
    assert!(coupon_page::page(&t.ctx, &token2).await.is_ok());

    sqlx::query("UPDATE coupons SET valid_until = current_date - 2 WHERE id = $1")
        .bind(id)
        .execute(&t.ctx.pool)
        .await
        .unwrap();
    assert_eq!(coupon_page::expire_due(&t.ctx).await.unwrap(), 1);
    let p = coupon_page::page(&t.ctx, &token2).await.unwrap();
    assert_eq!(p.status, "expired");
    assert!(p.code.is_none(), "만료된 쿠폰은 번호를 보여 주지 않는다");
    assert!(!p.actions[0].enabled);
}
