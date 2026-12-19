//! 가맹점 쿠폰 확인·사용 처리 (BR-44·45·46): 조회 범위·검사 자리·조회 제한, 직원 PIN과 두 단위 잠금, 재시도, 당일 취소, 사용 내역
use domain::order::Purpose;
use infra::crypto::Crypto;
use infra::process::admin_auth::{create_admin, AdminUser, Role};
use infra::process::auth::{self, Purpose as OtpPurpose};
use infra::process::bookings::BookingItemInput;
use infra::process::orders::{self, CouponItemInput, CreateOrder};
use infra::process::partner_auth::{self as pa, MerchantUser, NewMerchantAccount, PartnerRole};
use infra::process::partner_coupons as pc;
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

const SURF_COUPON: &str = "01940000-0000-7000-8004-000000000001"; // 속초 서핑 스쿨 직접 발행 45,000원
const KAYAK_MERCHANT: &str = "01940000-0000-7000-8003-000000000002";
const SURF_MERCHANT: &str = "01940000-0000-7000-8003-000000000001";

async fn partner(
    t: &T,
    ops: &AdminUser,
    merchant: &str,
    login_id: &str,
    pin: Option<&str>,
) -> MerchantUser {
    let issued = pa::create_account(
        &t.ctx,
        ops,
        Uuid::parse_str(merchant).unwrap(),
        &NewMerchantAccount {
            login_id: login_id.into(),
            name: format!("직원 {login_id}"),
            role: PartnerRole::Staff,
        },
    )
    .await
    .unwrap();
    let u = pa::login(&t.ctx, login_id, &issued.temporary_password, None)
        .await
        .unwrap();
    let sid = pa::create_session(&t.ctx, u.id).await.unwrap();
    let u = pa::change_password(
        &t.ctx,
        &u,
        sid,
        &issued.temporary_password,
        "wave-2026-ride",
    )
    .await
    .unwrap();
    if let Some(pin) = pin {
        pc::set_pin(&t.ctx, &u, "wave-2026-ride", pin)
            .await
            .unwrap();
    }
    u
}

async fn coupon_codes(t: &T, order_no: &str) -> Vec<(Uuid, String)> {
    let rows: Vec<(Uuid, Vec<u8>)> = sqlx::query_as(
        "SELECT c.id, c.code_enc FROM coupons c JOIN order_items oi ON oi.id = c.order_item_id JOIN orders o ON o.id = oi.order_id
          WHERE o.order_no = $1 ORDER BY c.id",
    )
    .bind(order_no)
    .fetch_all(&t.ctx.pool)
    .await
    .unwrap();
    rows.into_iter()
        .map(|(id, enc)| (id, t.ctx.crypto.decrypt_str(&enc).unwrap()))
        .collect()
}

#[sqlx::test(migrator = "infra::db::MIGRATOR")]
async fn br45_lookup_redeem_with_staff_pin_and_cancel(pool: PgPool) {
    let t = setup(pool).await;
    let ops = admin(&t, "ops@example.com", Role::Ops).await;
    let kim = partner(&t, &ops, SURF_MERCHANT, "surf-kim", Some("135790")).await;
    let lee = partner(&t, &ops, SURF_MERCHANT, "surf-lee", None).await;
    let other = partner(&t, &ops, KAYAK_MERCHANT, "kayak-park", Some("246801")).await;
    let order_no = pay(&t, vec![], Some(SURF_COUPON)).await;
    let codes = coupon_codes(&t, &order_no).await;
    let (id, code) = codes[0].clone();
    let dashed = domain::code::format_coupon_code(&code);

    // 조회: 하이픈 무시, 원문 번호 대신 끝 4자리, 다른 가맹점은 없는 것처럼
    let c = pc::lookup(&t.ctx, &kim, &dashed, None).await.unwrap();
    assert_eq!(
        (c.coupon_id, c.code_last4.as_str(), c.amount, c.can_redeem),
        (id, &code[8..], 45000, true)
    );
    assert_eq!(
        code_of(pc::lookup(&t.ctx, &other, &code, None).await.unwrap_err()),
        "COUPON_NOT_FOUND"
    );
    let mut bad = code.clone();
    bad.replace_range(
        11..12,
        &(((code.as_bytes()[11] - b'0' + 1) % 10).to_string()),
    );
    assert_eq!(
        code_of(pc::lookup(&t.ctx, &kim, &bad, None).await.unwrap_err()),
        "INVALID_CODE",
        "검사 자리"
    );

    // PIN 없는 직원은 사용 처리 불가 → PIN 규칙
    assert_eq!(
        code_of(
            pc::redeem(&t.ctx, &lee, id, "135790", None)
                .await
                .unwrap_err()
        ),
        "PIN_NOT_SET"
    );
    assert_eq!(
        code_of(
            pc::set_pin(&t.ctx, &lee, "wave-2026-ride", "123456")
                .await
                .unwrap_err()
        ),
        "WEAK_PIN"
    );
    assert_eq!(
        code_of(
            pc::set_pin(&t.ctx, &lee, "nope", "240613")
                .await
                .unwrap_err()
        ),
        "WRONG_PASSWORD"
    );
    let st = pc::set_pin(&t.ctx, &lee, "wave-2026-ride", "240613")
        .await
        .unwrap();
    assert!(st.pin_set && !st.change_recommended);

    // 틀린 PIN 4번 → 남은 횟수 안내, 5번째에 쿠폰 10분 잠금 (맞는 PIN도 막힘)
    for i in 0..4 {
        let e = pc::redeem(&t.ctx, &kim, id, "000001", None)
            .await
            .unwrap_err();
        assert!(e.to_string().contains(&format!("{}번 더", 4 - i)), "{e}");
    }
    assert_eq!(
        code_of(
            pc::redeem(&t.ctx, &kim, id, "000001", None)
                .await
                .unwrap_err()
        ),
        "WRONG_PIN"
    );
    assert_eq!(
        code_of(
            pc::redeem(&t.ctx, &kim, id, "135790", None)
                .await
                .unwrap_err()
        ),
        "COUPON_PIN_LOCKED"
    );
    assert!(pc::lookup(&t.ctx, &kim, &code, None)
        .await
        .unwrap()
        .pin_locked_until
        .is_some());
    sqlx::query(
        "UPDATE coupons SET staff_pin_locked_until = now() - interval '1 second' WHERE id = $1",
    )
    .bind(id)
    .execute(&t.ctx.pool)
    .await
    .unwrap();

    // 사용 처리 → 이미 사용, 같은 직원 재시도는 같은 결과, 다른 직원은 거절
    let r = pc::redeem(&t.ctx, &kim, id, "135790", None).await.unwrap();
    assert_eq!(
        (r.used_by_name.as_str(), r.amount),
        ("직원 surf-kim", 45000)
    );
    let again = pc::redeem(&t.ctx, &kim, id, "999999", None).await.unwrap();
    assert_eq!(again.used_at, r.used_at, "응답 유실 재시도");
    assert_eq!(
        code_of(
            pc::redeem(&t.ctx, &lee, id, "240613", None)
                .await
                .unwrap_err()
        ),
        "NOT_REDEEMABLE"
    );
    let c = pc::lookup(&t.ctx, &lee, &code, None).await.unwrap();
    assert_eq!(
        (
            c.status.as_str(),
            c.can_redeem,
            c.can_cancel,
            c.used_by_name.as_deref()
        ),
        ("used", false, true, Some("직원 surf-kim"))
    );
    let (status, by): (String, Uuid) =
        sqlx::query_as("SELECT status, used_merchant_id FROM coupons WHERE id = $1")
            .bind(id)
            .fetch_one(&t.ctx.pool)
            .await
            .unwrap();
    assert_eq!(
        (status.as_str(), by.to_string().as_str()),
        ("used", SURF_MERCHANT)
    );

    // 사용 내역 (오늘) → 취소 (다른 직원도 이 매장이면 가능, PIN 확인)
    let day = pc::redemptions(&t.ctx, &lee, None).await.unwrap();
    assert_eq!(
        (day.count, day.amount, day.items[0].can_cancel),
        (1, 45000, true)
    );
    assert_eq!(
        code_of(
            pc::cancel_redeem(&t.ctx, &other, id, "246801", None)
                .await
                .unwrap_err()
        ),
        "COUPON_NOT_FOUND"
    );
    let c = pc::cancel_redeem(&t.ctx, &lee, id, "240613", None)
        .await
        .unwrap();
    assert_eq!(
        (c.status.as_str(), c.can_redeem, c.used_at),
        ("active", true, None)
    );
    assert_eq!(pc::redemptions(&t.ctx, &lee, None).await.unwrap().count, 0);
    assert_eq!(
        code_of(
            pc::cancel_redeem(&t.ctx, &lee, id, "240613", None)
                .await
                .unwrap_err()
        ),
        "CANCEL_NOT_ALLOWED"
    );

    // 어제 사용한 쿠폰은 취소 불가 (BR-46)
    pc::redeem(&t.ctx, &lee, id, "240613", None).await.unwrap();
    sqlx::query("UPDATE coupons SET used_at = used_at - interval '1 day' WHERE id = $1")
        .bind(id)
        .execute(&t.ctx.pool)
        .await
        .unwrap();
    assert!(
        !pc::lookup(&t.ctx, &kim, &code, None)
            .await
            .unwrap()
            .can_cancel
    );
    assert_eq!(
        code_of(
            pc::cancel_redeem(&t.ctx, &kim, id, "135790", None)
                .await
                .unwrap_err()
        ),
        "CANCEL_NOT_ALLOWED"
    );

    // 기록: 조회·PIN 성공/실패·사용·취소 (append-only)
    let logs: Vec<(String, i64)> = sqlx::query_as(
        "SELECT action, count(*) FROM merchant_access_logs WHERE coupon_id = $1 GROUP BY action ORDER BY action",
    )
    .bind(id)
    .fetch_all(&t.ctx.pool)
    .await
    .unwrap();
    let get = |a: &str| logs.iter().find(|l| l.0 == a).map(|l| l.1).unwrap_or(0);
    assert_eq!(
        (get("redeem"), get("redeem_cancel"), get("staff_pin_fail")),
        (2, 1, 5)
    );
    let events: Vec<(String,)> = sqlx::query_as(
        "SELECT reason FROM coupon_events WHERE coupon_id = $1 AND actor_type = 'merchant' ORDER BY id",
    )
    .bind(id)
    .fetch_all(&t.ctx.pool)
    .await
    .unwrap();
    assert_eq!(events.len(), 3, "사용·취소·사용");
}

#[sqlx::test(migrator = "infra::db::MIGRATOR")]
async fn br45_merchant_pin_lock_lookup_limit_and_blocked_states(pool: PgPool) {
    let t = setup(pool).await;
    let ops = admin(&t, "ops@example.com", Role::Ops).await;
    let kim = partner(&t, &ops, SURF_MERCHANT, "surf-kim", Some("135790")).await;
    // 쿠폰 5장 사서 4장씩 틀리면 가맹점 20번 → 30분 잠금
    let mut ids = vec![];
    for _ in 0..5 {
        let o = pay(&t, vec![], Some(SURF_COUPON)).await;
        ids.push(coupon_codes(&t, &o).await[0].clone());
    }
    for (id, _) in &ids {
        for _ in 0..4 {
            let _ = pc::redeem(&t.ctx, &kim, *id, "000001", None).await;
        }
    }
    let (fails, locked): (i32, bool) = sqlx::query_as(
        "SELECT pin_failures, pin_locked_until > now() FROM merchants WHERE id = $1::uuid",
    )
    .bind(SURF_MERCHANT)
    .fetch_one(&t.ctx.pool)
    .await
    .unwrap();
    assert_eq!((fails, locked), (0, true));
    assert_eq!(
        code_of(
            pc::redeem(&t.ctx, &kim, ids[0].0, "135790", None)
                .await
                .unwrap_err()
        ),
        "MERCHANT_PIN_LOCKED"
    );
    sqlx::query("UPDATE merchants SET pin_locked_until = NULL WHERE id = $1::uuid")
        .bind(SURF_MERCHANT)
        .execute(&t.ctx.pool)
        .await
        .unwrap();

    // 막힌 상태: 환불 진행 중(BR-44)·유효기간 지남·정지된 가맹점
    let (a, code_a) = ids[1].clone();
    sqlx::query("UPDATE coupons SET status = 'refund_pending' WHERE id = $1")
        .bind(a)
        .execute(&t.ctx.pool)
        .await
        .unwrap();
    let c = pc::lookup(&t.ctx, &kim, &code_a, None).await.unwrap();
    assert_eq!(
        (c.can_redeem, c.blocked_reason.as_deref()),
        (false, Some("환불이 진행 중인 쿠폰이라 쓸 수 없어요"))
    );
    assert_eq!(
        code_of(
            pc::redeem(&t.ctx, &kim, a, "135790", None)
                .await
                .unwrap_err()
        ),
        "NOT_REDEEMABLE"
    );
    let (b, code_b) = ids[2].clone();
    sqlx::query("UPDATE coupons SET valid_until = current_date - 2 WHERE id = $1")
        .bind(b)
        .execute(&t.ctx.pool)
        .await
        .unwrap();
    assert!(
        !pc::lookup(&t.ctx, &kim, &code_b, None)
            .await
            .unwrap()
            .can_redeem,
        "기한 지난 active"
    );
    sqlx::query("UPDATE merchants SET status = 'suspended' WHERE id = $1::uuid")
        .bind(SURF_MERCHANT)
        .execute(&t.ctx.pool)
        .await
        .unwrap();
    assert_eq!(
        code_of(
            pc::redeem(&t.ctx, &kim, ids[3].0, "135790", None)
                .await
                .unwrap_err()
        ),
        "MERCHANT_SUSPENDED"
    );

    // 없는 번호 30번 → 조회 10분 막힘 (맞는 번호도)
    for i in 0..30u64 {
        let base = format!("{:011}", 10_000_000_000u64 + i * 7);
        let probe = format!("{base}{}", domain::code::luhn_digit(&base));
        let e = pc::lookup(&t.ctx, &kim, &probe, None).await.unwrap_err();
        assert_eq!(code_of(e), "COUPON_NOT_FOUND");
    }
    assert_eq!(
        code_of(pc::lookup(&t.ctx, &kim, &ids[4].1, None).await.unwrap_err()),
        "LOOKUP_LOCKED"
    );
}
