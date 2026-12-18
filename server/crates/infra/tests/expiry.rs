//! 만료 통지 (BR-50, S5): 밀린 회차 따라잡기, 어드민 설정(끄기·대상·회차), 구매자 주문 단위 묶음과 중복 제거,
//! 도달 실패 재발송, 08~21시 발송 창, 연장하면 새 회차
use chrono::{DateTime, Duration, NaiveDate, Utc};
use domain::order::Purpose;
use infra::crypto::Crypto;
use infra::process::auth::{self, Purpose as OtpPurpose};
use infra::process::expiry_notices as en;
use infra::process::orders::{self, CouponItemInput, CreateOrder, RecipientInput};
use infra::process::{jobs, payments, Settings};
use infra::Ctx;
use integrations::messaging::{Body, MockMessenger};
use integrations::Integrations;
use serde_json::json;
use sqlx::PgPool;
use std::sync::Arc;
use uuid::Uuid;

const SEED: &str = include_str!("../../../seeds/dev.sql");
const SURF: &str = "01940000-0000-7000-8004-000000000001"; // 직접 발행
const TERMS: [&str; 3] = [
    "01940000-0000-7000-8006-000000000001",
    "01940000-0000-7000-8006-000000000002",
    "01940000-0000-7000-8006-000000000003",
];
const BUYER: &str = "010-1111-2222";
const FRIEND: &str = "010-3333-4444";

struct T {
    ctx: Ctx,
    sms: Arc<MockMessenger>,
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
    let ext = Integrations::builder().messenger(sms.clone()).build();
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
    T { ctx, sms, hash }
}

/// 구매 → 결제 → 발급·발송. 받는 분이 없으면 나에게. 쿠폰 ID들
async fn buy(t: &T, gift_to: &[&str]) -> (Uuid, Vec<Uuid>) {
    let o = orders::create_order(
        &t.ctx,
        &t.hash,
        CreateOrder {
            purpose: if gift_to.is_empty() {
                Purpose::SelfUse
            } else {
                Purpose::Gift
            },
            coupon: Some(CouponItemInput {
                product_id: Uuid::parse_str(SURF).unwrap(),
                quantity: 1,
            }),
            bookings: vec![],
            recipients: gift_to
                .iter()
                .map(|p| RecipientInput {
                    name: Some("받는분".into()),
                    phone: p.to_string(),
                })
                .collect(),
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
    let rows: Vec<(Uuid, Uuid)> = sqlx::query_as(
        "SELECT o.id, c.id FROM coupons c JOIN order_items oi ON oi.id = c.order_item_id JOIN orders o ON o.id = oi.order_id
         WHERE o.order_no = $1 ORDER BY c.id",
    )
    .bind(&o.order_no)
    .fetch_all(&t.ctx.pool)
    .await
    .unwrap();
    (rows[0].0, rows.into_iter().map(|r| r.1).collect())
}

/// 오늘(KST) 10:00
fn ten_am() -> DateTime<Utc> {
    domain::time::kst_day_start(Utc::now()) + Duration::hours(10)
}

fn today() -> NaiveDate {
    domain::time::kst_date(Utc::now())
}

async fn set_until(t: &T, coupons: &[Uuid], days: i64) {
    sqlx::query("UPDATE coupons SET valid_until = $2 WHERE id = ANY($1)")
        .bind(coupons)
        .bind(today() + Duration::days(days))
        .execute(&t.ctx.pool)
        .await
        .unwrap();
}

async fn set_settings(t: &T, v: serde_json::Value) {
    sqlx::query("UPDATE app_settings SET value = $1 WHERE key = 'expiry_notice'")
        .bind(v)
        .execute(&t.ctx.pool)
        .await
        .unwrap();
}

/// (audience, seq, status, template)
async fn notices(t: &T) -> Vec<(String, i16, String, Option<String>)> {
    sqlx::query_as(
        "SELECT e.audience, e.seq, e.status, n.template_code FROM expiry_notices e
         LEFT JOIN notifications n ON n.id = e.notification_id ORDER BY e.created_at, e.audience DESC",
    )
    .fetch_all(&t.ctx.pool)
    .await
    .unwrap()
}

async fn run(t: &T, now: DateTime<Utc>) -> en::ExpiryRunSummary {
    let s = en::run(&t.ctx, now, "schedule").await.unwrap();
    jobs::drain(&t.ctx).await.unwrap();
    s
}

fn last_text(t: &T, to: &str) -> String {
    text(&t.sms.last_to(to).unwrap().body)
}

#[sqlx::test(migrator = "infra::db::MIGRATOR")]
async fn br50_catch_up_rounds_and_extension(pool: PgPool) {
    let t = setup(pool).await;
    let (_, cs) = buy(&t, &[]).await;
    // 만료 40일 전: 아직 회차 없음
    set_until(&t, &cs, 40).await;
    let s = run(&t, ten_am()).await;
    assert!(s.enabled);
    assert_eq!(s.recipient_sent, 0);

    // 5일 남음: 30일 전 회차는 지나갔으니 7일 전 회차만 (밀린 회차는 마지막 것만)
    set_until(&t, &cs, 5).await;
    let s = run(&t, ten_am()).await;
    assert_eq!(
        (s.recipient_sent, s.buyer_sent),
        (1, 0),
        "본인 구매는 구매자 통지 없음"
    );
    assert_eq!(
        notices(&t).await,
        vec![("recipient".into(), 2, "sent".into(), Some("M-05".into()))]
    );
    let m = last_text(&t, "01011112222");
    assert!(m.contains("5일 남음") && m.contains("/g/"), "{m}");
    // 다시 돌려도 같은 회차는 한 번
    assert_eq!(run(&t, ten_am()).await.recipient_sent, 0);
    // 1일 전
    set_until(&t, &cs, 1).await;
    assert_eq!(run(&t, ten_am()).await.recipient_sent, 1);
    assert!(last_text(&t, "01011112222").contains("1일 남음"));
    // 연장하면 새 만료일 기준 새 회차
    set_until(&t, &cs, 30).await;
    assert_eq!(run(&t, ten_am()).await.recipient_sent, 1);
    let ns = notices(&t).await;
    assert_eq!(ns.len(), 3);
    assert_eq!(ns[2].3.as_deref(), Some("M-04"));
    // 만료일이 지난 쿠폰은 대상이 아니다
    set_until(&t, &cs, -1).await;
    assert_eq!(run(&t, ten_am()).await.recipient_sent, 0);
}

#[sqlx::test(migrator = "infra::db::MIGRATOR")]
async fn br50_admin_settings_switch_off_audience_and_rounds(pool: PgPool) {
    let t = setup(pool).await;
    assert_eq!(
        en::load(&t.ctx).await.unwrap(),
        en::ExpiryNoticeSettings::default()
    );
    let (_, cs) = buy(&t, &[FRIEND]).await;
    set_until(&t, &cs, 5).await;

    // 전체 끄기: 아무것도 만들지 않는다
    set_settings(&t, json!({"enabled": false, "recipient": true, "buyer": true, "rounds": {"d30": true, "d7": true, "d1": true}})).await;
    let before = t.sms.sent().len();
    let s = run(&t, ten_am()).await;
    assert!(!s.enabled);
    assert_eq!((s.recipient_sent, s.buyer_sent), (0, 0));
    assert!(notices(&t).await.is_empty());
    assert_eq!(t.sms.sent().len(), before);

    // 7일 전 회차를 끄면 켜진 회차 중 지난 것(30일 전)으로 보낸다
    set_settings(&t, json!({"enabled": true, "recipient": true, "buyer": false, "rounds": {"d30": true, "d7": false, "d1": true}})).await;
    let s = run(&t, ten_am()).await;
    assert_eq!((s.recipient_sent, s.buyer_sent), (1, 0), "구매자 끔");
    assert_eq!(
        notices(&t).await,
        vec![("recipient".into(), 1, "sent".into(), Some("M-04".into()))]
    );
    assert!(last_text(&t, "01033334444").contains("5일 남음"));

    // 구매자를 다시 켜면 주문 단위로 묶어 보낸다 (회차 1)
    set_settings(&t, json!({"enabled": true, "recipient": true, "buyer": true, "rounds": {"d30": true, "d7": false, "d1": true}})).await;
    let s = run(&t, ten_am()).await;
    assert_eq!((s.recipient_sent, s.buyer_sent), (0, 1));
    let m = last_text(&t, "01011112222");
    assert!(m.contains("1장") && m.contains("주문번호"), "{m}");

    // 회차를 모두 끄면 비활성
    set_settings(&t, json!({"enabled": true, "recipient": true, "buyer": true, "rounds": {"d30": false, "d7": false, "d1": false}})).await;
    set_until(&t, &cs, 1).await;
    assert!(!run(&t, ten_am()).await.enabled);
}

#[sqlx::test(migrator = "infra::db::MIGRATOR")]
async fn br50_buyer_grouped_and_dedup_same_phone(pool: PgPool) {
    let t = setup(pool).await;
    // 친구와 나에게 한 주문: 받는 분 2건 + 구매자 1건(미사용 2장)
    let (_, cs) = buy(&t, &[FRIEND, BUYER]).await;
    // 나에게만 선물한 주문: 구매자 통지는 받는 분 통지와 겹친다
    let (_, cs2) = buy(&t, &[BUYER]).await;
    set_until(&t, &cs, 7).await;
    set_until(&t, &cs2, 7).await;
    let s = run(&t, ten_am()).await;
    assert_eq!(
        (s.recipient_sent, s.buyer_sent, s.skipped_duplicate),
        (3, 1, 1)
    );
    let buyer_msgs: Vec<String> = t
        .sms
        .sent()
        .iter()
        .filter(|m| m.to == "01011112222")
        .map(|m| text(&m.body))
        .filter(|m| m.contains("사용되지 않았어요"))
        .collect();
    assert_eq!(buyer_msgs.len(), 1);
    assert!(buyer_msgs[0].contains("2장"), "{}", buyer_msgs[0]);
    // 내 쿠폰을 쓰면 다음 회차 묶음은 친구 것 1장
    sqlx::query(
        "UPDATE coupons c SET status = 'used', used_at = now() FROM order_recipients r
         WHERE r.id = c.recipient_id AND c.id = ANY($1) AND r.phone_hash = $2",
    )
    .bind(&cs)
    .bind(&t.hash)
    .execute(&t.ctx.pool)
    .await
    .unwrap();
    set_until(&t, &cs, 1).await;
    let s = run(&t, ten_am()).await;
    assert_eq!((s.recipient_sent, s.buyer_sent), (1, 1));
    assert!(last_text(&t, "01011112222").contains("1장"));
}

#[sqlx::test(migrator = "infra::db::MIGRATOR")]
async fn br50_failed_delivery_retried_up_to_three(pool: PgPool) {
    let t = setup(pool).await;
    let (_, cs) = buy(&t, &[]).await;
    set_until(&t, &cs, 7).await;
    run(&t, ten_am()).await;
    for attempt in 2..=en::MAX_ATTEMPTS {
        sqlx::query("UPDATE notifications SET status = 'failed' WHERE template_code LIKE 'M-0_%'")
            .execute(&t.ctx.pool)
            .await
            .unwrap();
        let s = run(&t, ten_am()).await;
        assert_eq!((s.synced, s.retried), (1, 1), "attempt {attempt}");
        let (a, st): (i32, String) = sqlx::query_as("SELECT attempts, status FROM expiry_notices")
            .fetch_one(&t.ctx.pool)
            .await
            .unwrap();
        assert_eq!((a, st.as_str()), (attempt, "sent"));
    }
    sqlx::query("UPDATE notifications SET status = 'failed' WHERE template_code LIKE 'M-0_%'")
        .execute(&t.ctx.pool)
        .await
        .unwrap();
    let s = run(&t, ten_am()).await;
    assert_eq!((s.synced, s.retried), (1, 0), "3번 시도 후에는 멈춘다");
    let (n,): (i64,) =
        sqlx::query_as("SELECT count(*) FROM notifications WHERE template_code = 'M-05'")
            .fetch_one(&t.ctx.pool)
            .await
            .unwrap();
    assert_eq!(n, 3);
    // 도달하면 delivered로 연결
    let (_, cs2) = buy(&t, &[FRIEND]).await;
    set_until(&t, &cs2, 7).await;
    run(&t, ten_am()).await;
    sqlx::query("UPDATE notifications SET status = 'delivered' WHERE template_code = 'M-05' AND coupon_id = $1")
        .bind(cs2[0])
        .execute(&t.ctx.pool)
        .await
        .unwrap();
    assert_eq!(run(&t, ten_am()).await.synced, 1);
    let (st,): (String,) = sqlx::query_as("SELECT status FROM expiry_notices WHERE coupon_id = $1")
        .bind(cs2[0])
        .fetch_one(&t.ctx.pool)
        .await
        .unwrap();
    assert_eq!(st, "delivered");
}

#[sqlx::test(migrator = "infra::db::MIGRATOR")]
async fn br50_quiet_hours_delay_until_8am(pool: PgPool) {
    let t = setup(pool).await;
    let (_, cs) = buy(&t, &[]).await;
    set_until(&t, &cs, 7).await;
    let night = domain::time::kst_day_start(Utc::now()) + Duration::hours(22);
    let before = t.sms.sent().len();
    let s = run(&t, night).await;
    assert_eq!(s.recipient_sent, 1);
    let (nb,): (Option<DateTime<Utc>>,) =
        sqlx::query_as("SELECT not_before FROM notifications WHERE template_code = 'M-05'")
            .fetch_one(&t.ctx.pool)
            .await
            .unwrap();
    assert_eq!(
        nb,
        Some(domain::time::kst_day_start(Utc::now()) + Duration::hours(32)),
        "다음 날 08:00 KST"
    );
    assert_eq!(t.sms.sent().len(), before, "발송 창 전에는 보내지 않는다");
}
