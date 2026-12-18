//! HTTP 구매 흐름: OTP → 주문(멱등) → 결제 승인 → 주문 조회
use api::{router, AppState, Config};
use axum::{body::Body, http::Request, Router};
use http_body_util::BodyExt;
use integrations::messaging::{Body as Msg, MockMessenger};
use integrations::payment::MockPayments;
use integrations::Integrations;
use serde_json::{json, Value};
use sqlx::PgPool;
use std::sync::Arc;
use tower::ServiceExt;

const SEED: &str = include_str!("../../../seeds/dev.sql");
const SURF: &str = "01940000-0000-7000-8004-000000000001";
const TERMS: [&str; 3] = [
    "01940000-0000-7000-8006-000000000001",
    "01940000-0000-7000-8006-000000000002",
    "01940000-0000-7000-8006-000000000003",
];

struct T {
    app: Router,
    sms: Arc<MockMessenger>,
    ctx: infra::Ctx,
}

async fn setup(pool: PgPool) -> T {
    sqlx::raw_sql(SEED).execute(&pool).await.unwrap();
    let sms = Arc::new(MockMessenger::new());
    let ext = Integrations::builder()
        .payments(Arc::new(MockPayments::new()))
        .messenger(sms.clone())
        .build();
    let ctx = infra::Ctx::new(
        pool,
        infra::crypto::Crypto::for_tests(),
        ext,
        Default::default(),
    );
    let app = router(
        AppState::new(
            ctx.clone(),
            api::auth::Jwt::new(b"test-secret-test-secret-test-secret"),
        ),
        &Config::default(),
    );
    T { app, sms, ctx }
}

async fn call(
    t: &T,
    method: &str,
    uri: &str,
    token: Option<&str>,
    idem: Option<&str>,
    body: Option<Value>,
) -> (u16, Value) {
    let mut req = Request::builder()
        .method(method)
        .uri(uri)
        .header("content-type", "application/json");
    if let Some(tok) = token {
        req = req.header("authorization", format!("Bearer {tok}"));
    }
    if let Some(k) = idem {
        req = req.header("idempotency-key", k);
    }
    let body = body
        .map(|b| Body::from(b.to_string()))
        .unwrap_or(Body::empty());
    let res = t
        .app
        .clone()
        .oneshot(req.body(body).unwrap())
        .await
        .unwrap();
    let status = res.status().as_u16();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

async fn guest_token(t: &T, phone: &str) -> String {
    let (st, v) = call(
        t,
        "POST",
        "/api/v1/auth/otp",
        None,
        None,
        Some(json!({"phone": phone, "purpose": "purchase"})),
    )
    .await;
    assert_eq!(st, 200, "{v}");
    let digits = phone.replace('-', "");
    let msg = t.sms.last_to(&digits).expect("OTP 문자");
    let text = match &msg.body {
        Msg::Sms { text }
        | Msg::Lms { text, .. }
        | Msg::Mms { text, .. }
        | Msg::Alimtalk { text, .. } => text.clone(),
    };
    let code: String = text.chars().filter(|c| c.is_ascii_digit()).collect();
    let (st, v) = call(
        t,
        "POST",
        "/api/v1/auth/otp/verify",
        None,
        None,
        Some(json!({"verificationId": v["verificationId"], "code": code})),
    )
    .await;
    assert_eq!(st, 200, "{v}");
    v["guestToken"].as_str().unwrap().to_string()
}

fn order_body() -> Value {
    json!({
        "purpose": "self",
        "items": [{"productId": SURF, "quantity": 1}],
        "buyer": {"name": "김민지", "phone": "010-1111-2222"},
        "agreedTermIds": TERMS,
    })
}

#[sqlx::test(migrator = "infra::db::MIGRATOR")]
async fn otp_order_confirm_lookup(pool: PgPool) {
    let t = setup(pool).await;
    let (st, terms) = call(&t, "GET", "/api/v1/terms/current", None, None, None).await;
    assert_eq!(st, 200);
    assert!(terms.as_array().unwrap().len() >= 3);
    // 예약 주문의 필수 약관도 내려줘야 화면이 동의받을 수 있다 (BR-94)
    let kinds: Vec<&str> = terms
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["kind"].as_str().unwrap())
        .collect();
    for k in [
        "service",
        "privacy",
        "refund",
        "travel_terms",
        "privacy_third_party",
    ] {
        assert!(kinds.contains(&k), "{k} 없음");
    }

    // 인증 없이는 주문 불가
    let (st, _) = call(
        &t,
        "POST",
        "/api/v1/orders",
        None,
        Some("k1"),
        Some(order_body()),
    )
    .await;
    assert_eq!(st, 401);

    let tok = guest_token(&t, "010-1111-2222").await;
    // 키 없이는 거절
    let (st, v) = call(
        &t,
        "POST",
        "/api/v1/orders",
        Some(&tok),
        None,
        Some(order_body()),
    )
    .await;
    assert_eq!(
        (st, v["code"].as_str()),
        (400, Some("IDEMPOTENCY_KEY_REQUIRED"))
    );

    let (st, order) = call(
        &t,
        "POST",
        "/api/v1/orders",
        Some(&tok),
        Some("k1"),
        Some(order_body()),
    )
    .await;
    assert_eq!(st, 201, "{order}");
    assert_eq!(order["total"], 45000);
    // 같은 키·같은 본문 → 같은 응답, 주문은 하나
    let (st, again) = call(
        &t,
        "POST",
        "/api/v1/orders",
        Some(&tok),
        Some("k1"),
        Some(order_body()),
    )
    .await;
    assert_eq!((st, &again["orderNo"]), (201, &order["orderNo"]));
    let (n,): (i64,) = sqlx::query_as("SELECT count(*) FROM orders")
        .fetch_one(&t.ctx.pool)
        .await
        .unwrap();
    assert_eq!(n, 1);
    // 같은 키·다른 본문 → 422
    let mut other = order_body();
    other["items"][0]["quantity"] = json!(2);
    let (st, _) = call(
        &t,
        "POST",
        "/api/v1/orders",
        Some(&tok),
        Some("k1"),
        Some(other),
    )
    .await;
    assert_eq!(st, 422);

    let order_no = order["orderNo"].as_str().unwrap();
    let confirm = json!({"paymentKey": "pk_test_1", "orderId": order_no, "amount": 45000});
    let (st, paid) = call(
        &t,
        "POST",
        "/api/v1/payments/toss/confirm",
        Some(&tok),
        Some("c1"),
        Some(confirm),
    )
    .await;
    assert_eq!(st, 200, "{paid}");
    assert_eq!(paid["status"], "paid");

    // 주문 열람 토큰으로 조회, 다른 번호는 404
    let otok = paid["orderAccessToken"].as_str().unwrap();
    let (st, view) = call(
        &t,
        "GET",
        &format!("/api/v1/orders/{order_no}"),
        Some(otok),
        None,
        None,
    )
    .await;
    assert_eq!(st, 200, "{view}");
    let other_tok = guest_token(&t, "010-3333-4444").await;
    let (st, _) = call(
        &t,
        "GET",
        &format!("/api/v1/orders/{order_no}"),
        Some(&other_tok),
        None,
        None,
    )
    .await;
    assert_eq!(st, 404);
}

#[sqlx::test(migrator = "infra::db::MIGRATOR")]
async fn amount_mismatch_is_rejected(pool: PgPool) {
    let t = setup(pool).await;
    let tok = guest_token(&t, "010-1111-2222").await;
    let (_, order) = call(
        &t,
        "POST",
        "/api/v1/orders",
        Some(&tok),
        Some("k2"),
        Some(order_body()),
    )
    .await;
    let confirm = json!({"paymentKey": "pk_x", "orderId": order["orderNo"], "amount": 1000});
    let (st, v) = call(
        &t,
        "POST",
        "/api/v1/payments/toss/confirm",
        Some(&tok),
        Some("c2"),
        Some(confirm),
    )
    .await;
    assert!((400..500).contains(&st), "{st} {v}");
}

#[sqlx::test(migrator = "infra::db::MIGRATOR")]
async fn coupon_page_extend_and_withdraw(pool: PgPool) {
    let t = setup(pool).await;
    let tok = guest_token(&t, "010-1111-2222").await;
    let (_, order) = call(
        &t,
        "POST",
        "/api/v1/orders",
        Some(&tok),
        Some("k9"),
        Some(order_body()),
    )
    .await;
    let order_no = order["orderNo"].as_str().unwrap().to_string();
    let confirm = json!({"paymentKey": "pk_9", "orderId": order_no, "amount": 45000});
    let (_, paid) = call(
        &t,
        "POST",
        "/api/v1/payments/toss/confirm",
        Some(&tok),
        Some("c9"),
        Some(confirm),
    )
    .await;
    infra::process::jobs::drain(&t.ctx).await.unwrap();
    let (_, view) = call(
        &t,
        "GET",
        &format!("/api/v1/orders/{order_no}"),
        Some(&tok),
        None,
        None,
    )
    .await;
    let coupon_id: uuid::Uuid = view["recipients"][0]["couponId"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();

    // 받는 분 쿠폰 페이지·연장 (토큰만으로)
    let link = t.ctx.crypto.link_token(coupon_id, 1);
    let (st, page) = call(&t, "GET", &format!("/api/v1/g/{link}"), None, None, None).await;
    assert_eq!(st, 200, "{page}");
    assert_eq!(page["status"], "active");
    assert_eq!(page["actions"][0]["type"], "extend");
    let (st, ext) = call(
        &t,
        "POST",
        &format!("/api/v1/g/{link}/extend"),
        None,
        None,
        None,
    )
    .await;
    assert_eq!(
        (st, ext["status"].as_str()),
        (202, Some("applied")),
        "{ext}"
    );
    let (st, _) = call(&t, "GET", "/api/v1/g/not-a-token", None, None, None).await;
    assert_eq!(st, 404);

    // 청약철회: 주문 열람 토큰으로는 안 되고, 구매자 번호 토큰으로
    let path = format!("/api/v1/orders/{order_no}/coupons/{coupon_id}/withdraw");
    let otok = paid["orderAccessToken"].as_str().unwrap();
    let (st, _) = call(&t, "POST", &path, Some(otok), Some("w0"), None).await;
    assert_eq!(st, 401);
    let (st, w) = call(&t, "POST", &path, Some(&tok), Some("w1"), None).await;
    assert_eq!(st, 202, "{w}");
    assert_eq!(w["refundAmount"], 45000);
    infra::process::jobs::drain(&t.ctx).await.unwrap();
    let (_, view) = call(
        &t,
        "GET",
        &format!("/api/v1/orders/{order_no}"),
        Some(&tok),
        None,
        None,
    )
    .await;
    assert_eq!(view["status"], "refunded");
    assert_eq!(view["refunds"][0]["kind"], "withdrawal_7d");
    assert_eq!(view["refunds"][0]["status"], "completed");
    let (st, _) = call(&t, "GET", &format!("/api/v1/g/{link}"), None, None, None).await;
    assert_eq!(st, 410, "취소된 쿠폰 링크");
}

/// 내 주문·내 이용권: 산 사람은 주문을, 받은 사람은 쿠폰(링크)을 본다. 선물한 쿠폰 링크는 구매자에게 주지 않는다
#[sqlx::test(migrator = "infra::db::MIGRATOR")]
async fn my_orders_and_trips(pool: PgPool) {
    let t = setup(pool).await;
    let buyer = guest_token(&t, "010-1111-2222").await;

    // 인증 없이·주문 열람 토큰으로는 안 된다
    let (st, _) = call(&t, "GET", "/api/v1/me/orders", None, None, None).await;
    assert_eq!(st, 401);

    // 나에게 1장 + 010-3333-4444에게 선물 1장
    let pay = |order: &Value, key: &str| json!({"paymentKey": format!("pk_{key}"), "orderId": order["orderNo"], "amount": order["total"]});
    let (_, own) = call(
        &t,
        "POST",
        "/api/v1/orders",
        Some(&buyer),
        Some("m1"),
        Some(order_body()),
    )
    .await;
    let (st, paid) = call(
        &t,
        "POST",
        "/api/v1/payments/toss/confirm",
        Some(&buyer),
        Some("mc1"),
        Some(pay(&own, "m1")),
    )
    .await;
    assert_eq!(st, 200, "{paid}");
    let gift_body = json!({
        "purpose": "gift",
        "items": [{"productId": SURF, "quantity": 1}],
        "buyer": {"name": "김민지", "phone": "010-1111-2222"},
        "recipients": [{"phone": "010-3333-4444"}],
        "messageCard": {"templateCode": "thanks", "senderName": "민지", "message": "고마워"},
        "agreedTermIds": TERMS,
    });
    let (_, gift) = call(
        &t,
        "POST",
        "/api/v1/orders",
        Some(&buyer),
        Some("m2"),
        Some(gift_body),
    )
    .await;
    let (st, _) = call(
        &t,
        "POST",
        "/api/v1/payments/toss/confirm",
        Some(&buyer),
        Some("mc2"),
        Some(pay(&gift, "m2")),
    )
    .await;
    assert_eq!(st, 200);
    // 결제하지 않은 주문은 기한 안이면 보인다
    let (_, _unpaid) = call(
        &t,
        "POST",
        "/api/v1/orders",
        Some(&buyer),
        Some("m3"),
        Some(order_body()),
    )
    .await;
    infra::process::jobs::drain(&t.ctx).await.unwrap();

    let (st, orders) = call(&t, "GET", "/api/v1/me/orders", Some(&buyer), None, None).await;
    assert_eq!(st, 200, "{orders}");
    let list = orders.as_array().unwrap();
    assert_eq!(list.len(), 3);
    assert_eq!(list[1]["purpose"], "gift");
    assert_eq!(list[1]["recipientCount"], 1);
    assert_eq!(list[2]["status"], "paid");
    assert_eq!(list[2]["couponCount"], 1);
    assert!(list[2]["title"].as_str().unwrap().contains("서핑"));

    let (st, opened) = call(
        &t,
        "GET",
        "/api/v1/me/orders",
        Some(paid["orderAccessToken"].as_str().unwrap()),
        None,
        None,
    )
    .await;
    assert_eq!(st, 401, "{opened}");

    // 구매자의 이용권: 내가 받은 쿠폰 1장만 (선물한 건 없음), 링크와 주문번호가 있다
    let (st, trips) = call(&t, "GET", "/api/v1/me/trips", Some(&buyer), None, None).await;
    assert_eq!(st, 200, "{trips}");
    let coupons = trips["coupons"].as_array().unwrap();
    assert_eq!(coupons.len(), 1, "{trips}");
    assert_eq!(coupons[0]["status"], "active");
    assert_eq!(coupons[0]["orderNo"], own["orderNo"]);
    let link = coupons[0]["linkToken"].as_str().unwrap();
    let (st, page) = call(&t, "GET", &format!("/api/v1/g/{link}"), None, None, None).await;
    assert_eq!((st, page["status"].as_str()), (200, Some("active")));

    // 받은 사람의 이용권: 선물 쿠폰, 보낸 사람 이름, 남의 주문번호는 없다
    let friend = guest_token(&t, "010-3333-4444").await;
    let (_, trips) = call(&t, "GET", "/api/v1/me/trips", Some(&friend), None, None).await;
    let c = &trips["coupons"][0];
    assert_eq!(c["senderName"], "민지");
    assert!(c["orderNo"].is_null());
    assert!(c["linkToken"].is_string());
    let (_, orders) = call(&t, "GET", "/api/v1/me/orders", Some(&friend), None, None).await;
    assert_eq!(orders.as_array().unwrap().len(), 0);
}
