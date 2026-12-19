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
    assert_eq!(page["actions"][0]["type"], "resend");
    assert_eq!(page["actions"][1]["type"], "extend");
    assert_eq!(page["resendRemaining"], json!({"today": 3, "total": 5}));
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

/// 메시지 카드 금칙어 (BR-30): 운영자가 등록한 말이 들어 있으면 주문을 받지 않는다. 어떤 말인지는 알려 주지 않는다
#[sqlx::test(migrator = "infra::db::MIGRATOR")]
async fn message_card_banned_words(pool: PgPool) {
    let t = setup(pool).await;
    let admin = infra::process::admin_auth::create_admin(
        &t.ctx,
        "ops@example.com",
        infra::process::admin_auth::Role::Ops,
    )
    .await
    .unwrap()
    .user;
    infra::process::banned_words::add(&t.ctx, &admin, "공짜 쿠폰", None)
        .await
        .unwrap();
    let buyer = guest_token(&t, "010-1111-2222").await;
    let body = |msg: &str| {
        json!({
            "purpose": "gift",
            "items": [{"productId": SURF, "quantity": 1}],
            "buyer": {"name": "김민지", "phone": "010-1111-2222"},
            "recipients": [{"phone": "010-3333-4444"}],
            "messageCard": {"templateCode": "thanks", "senderName": "민지", "message": msg},
            "agreedTermIds": TERMS,
        })
    };
    let (st, v) = call(
        &t,
        "POST",
        "/api/v1/orders",
        Some(&buyer),
        Some("b1"),
        Some(body("공 짜-쿠폰 받아 가세요")),
    )
    .await;
    assert_eq!(st, 422, "{v}");
    assert_eq!(v["code"], "BANNED_WORD");
    assert!(
        !v["detail"].as_str().unwrap_or_default().contains("공짜"),
        "{v}"
    );
    let (st, v) = call(
        &t,
        "POST",
        "/api/v1/orders",
        Some(&buyer),
        Some("b2"),
        Some(body("생일 축하해")),
    )
    .await;
    assert_eq!(st, 201, "{v}");
}

/// 운영 어드민 주문·쿠폰 조회와 재발송 (F-801·802): 가린 개인정보, 사유 있는 번호 보기, 같은 방식으로 재발송·하루 한도
#[sqlx::test(migrator = "infra::db::MIGRATOR")]
async fn admin_order_coupon_lookup_and_resend(pool: PgPool) {
    use infra::process::admin_auth::{create_admin, Role};
    let t = setup(pool).await;
    let jwt = api::auth::Jwt::new(b"test-secret-test-secret-test-secret");
    let cs = jwt
        .admin_token(
            &t.ctx,
            create_admin(&t.ctx, "cs@example.com", Role::Cs)
                .await
                .unwrap()
                .user
                .id,
        )
        .await
        .unwrap();
    let viewer = jwt
        .admin_token(
            &t.ctx,
            create_admin(&t.ctx, "viewer@example.com", Role::Viewer)
                .await
                .unwrap()
                .user
                .id,
        )
        .await
        .unwrap();

    // 선물 1장 결제 → 발급·발송
    let buyer = guest_token(&t, "010-1111-2222").await;
    let (_, gift) = call(
        &t,
        "POST",
        "/api/v1/orders",
        Some(&buyer),
        Some("g1"),
        Some(json!({
            "purpose": "gift",
            "items": [{"productId": SURF, "quantity": 1}],
            "buyer": {"name": "김민지", "phone": "010-1111-2222"},
            "recipients": [{"name": "박서준", "phone": "010-3333-4444"}],
            "messageCard": {"templateCode": "thanks", "senderName": "민지", "message": "고마워"},
            "agreedTermIds": TERMS,
        })),
    )
    .await;
    let order_no = gift["orderNo"].as_str().unwrap().to_string();
    let (st, _) = call(
        &t,
        "POST",
        "/api/v1/payments/toss/confirm",
        Some(&buyer),
        Some("gc1"),
        Some(json!({"paymentKey": "pk_g1", "orderId": order_no, "amount": gift["total"]})),
    )
    .await;
    assert_eq!(st, 200);
    infra::process::jobs::drain(&t.ctx).await.unwrap();
    let first_text = match t.sms.last_to("01033334444").expect("쿠폰 도착").body {
        Msg::Alimtalk { text, .. }
        | Msg::Sms { text }
        | Msg::Lms { text, .. }
        | Msg::Mms { text, .. } => text,
    };

    // 주문 검색: 받는 분 번호로도, 주문번호로도
    for q in ["010-3333-4444", order_no.as_str()] {
        let (st, list) = call(
            &t,
            "GET",
            &format!("/api/admin/v1/orders?q={q}"),
            Some(&viewer),
            None,
            None,
        )
        .await;
        assert_eq!(st, 200, "{list}");
        assert_eq!(
            (
                list["total"].as_i64(),
                list["items"].as_array().unwrap().len()
            ),
            (Some(1), 1),
            "{q}"
        );
        assert_eq!(list["items"][0]["buyerName"], "김*지");
        assert_eq!(list["items"][0]["buyerPhoneMasked"], "010-****-2222");
    }
    let (_, d) = call(
        &t,
        "GET",
        &format!("/api/admin/v1/orders/{order_no}"),
        Some(&viewer),
        None,
        None,
    )
    .await;
    assert_eq!(d["status"], "paid");
    assert_eq!(d["payment"]["status"], "approved");
    assert_eq!(d["cardSender"], "민지");
    assert!(d.get("message").is_none());
    let c = &d["coupons"][0];
    assert_eq!(c["recipientName"], "박*준");
    assert_eq!(c["status"], "active");
    let masked = c["codeMasked"].as_str().unwrap();
    assert!(masked.starts_with("****"), "{masked}");
    let coupon_id = c["id"].as_str().unwrap().to_string();
    assert!(d["notifications"]
        .as_array()
        .unwrap()
        .iter()
        .any(|n| n["couponId"] == coupon_id.as_str()));

    // 번호 원문: 사유 필수, 보기 전용은 불가
    let reveal = format!("/api/admin/v1/coupons/{coupon_id}/reveal-code");
    let (st, b) = call(
        &t,
        "POST",
        &reveal,
        Some(&viewer),
        None,
        Some(json!({"reason": "고객 문의"})),
    )
    .await;
    assert_eq!((st, b["code"].as_str()), (403, Some("FORBIDDEN")));
    let (st, b) = call(
        &t,
        "POST",
        &reveal,
        Some(&cs),
        None,
        Some(json!({"reason": " "})),
    )
    .await;
    assert_eq!((st, b["code"].as_str()), (422, Some("REASON_REQUIRED")));
    let (st, code) = call(
        &t,
        "POST",
        &reveal,
        Some(&cs),
        None,
        Some(json!({"reason": "매장에서 번호 확인 요청"})),
    )
    .await;
    assert_eq!(st, 200, "{code}");
    let code = code["code"].as_str().unwrap().to_string();
    assert!(code.ends_with(&masked[masked.len() - 4..]));
    // 쿠폰번호로 검색 (하이픈 섞어도)
    let dashed: String = code
        .chars()
        .enumerate()
        .flat_map(|(i, ch)| {
            if i > 0 && i % 4 == 0 {
                vec!['-', ch]
            } else {
                vec![ch]
            }
        })
        .collect();
    let (st, found) = call(
        &t,
        "GET",
        &format!("/api/admin/v1/coupons?code={dashed}"),
        Some(&viewer),
        None,
        None,
    )
    .await;
    assert_eq!((st, found.as_array().unwrap().len()), (200, 1), "{found}");
    let (st, b) = call(
        &t,
        "GET",
        "/api/admin/v1/coupons",
        Some(&viewer),
        None,
        None,
    )
    .await;
    assert_eq!((st, b["code"].as_str()), (422, Some("QUERY_REQUIRED")));

    // 재발송: 같은 템플릿·같은 문구, 하루 3번
    let resend = format!("/api/admin/v1/coupons/{coupon_id}/resend");
    let before = t.sms.sent().len();
    for i in 0..3 {
        let (st, r) = call(
            &t,
            "POST",
            &resend,
            Some(&cs),
            None,
            Some(json!({"reason": "문자를 지웠다고 함"})),
        )
        .await;
        assert_eq!(st, 200, "{i}: {r}");
        assert_eq!(r["toMasked"], "010-****-4444");
        assert_eq!(r["templateCode"], "M-01-link");
    }
    let (st, b) = call(
        &t,
        "POST",
        &resend,
        Some(&cs),
        None,
        Some(json!({"reason": "또 요청"})),
    )
    .await;
    assert_eq!((st, b["code"].as_str()), (429, Some("RESEND_LIMIT")));
    infra::process::jobs::drain(&t.ctx).await.unwrap();
    assert_eq!(t.sms.sent().len(), before + 3);
    let again = match t.sms.last_to("01033334444").unwrap().body {
        Msg::Alimtalk { text, .. }
        | Msg::Sms { text }
        | Msg::Lms { text, .. }
        | Msg::Mms { text, .. } => text,
    };
    assert_eq!(again, first_text, "같은 번호·같은 문구");

    let (_, cd) = call(
        &t,
        "GET",
        &format!("/api/admin/v1/coupons/{coupon_id}"),
        Some(&viewer),
        None,
        None,
    )
    .await;
    assert_eq!(cd["adminResendsToday"], 3);
    assert_eq!(cd["resendCount"], 0, "셀프 재발송 횟수와 따로 센다");
    assert!(cd["resendBlocked"].as_str().unwrap().contains("하루"));
    assert_eq!(
        cd["events"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|e| e["reason"] == "admin_resend")
            .count(),
        3
    );
    assert_eq!(cd["notifications"].as_array().unwrap().len(), 4);

    // 발송 실패 목록 (지금은 없음)
    let (st, failed) = call(
        &t,
        "GET",
        "/api/admin/v1/notifications",
        Some(&viewer),
        None,
        None,
    )
    .await;
    assert_eq!((st, failed["items"].as_array().unwrap().len()), (200, 0));

    // 사용한 쿠폰은 다시 보낼 수 없다
    sqlx::query("UPDATE coupons SET status = 'used', used_at = now() WHERE id = $1::uuid")
        .bind(&coupon_id)
        .execute(&t.ctx.pool)
        .await
        .unwrap();
    let (st, b) = call(
        &t,
        "POST",
        &resend,
        Some(&cs),
        None,
        Some(json!({"reason": "재요청"})),
    )
    .await;
    assert_eq!((st, b["code"].as_str()), (422, Some("COUPON_NOT_ACTIVE")));

    let (n,): (i64,) = sqlx::query_as("SELECT count(*) FROM admin_audit_logs WHERE action IN ('coupon.reveal_code', 'coupon.resend')")
        .fetch_one(&t.ctx.pool)
        .await
        .unwrap();
    assert_eq!(n, 1 + 3);
}

/// 문자 본문 (알림톡은 버튼 주소까지)
fn msg_text(m: Msg) -> String {
    match m {
        Msg::Alimtalk { text, buttons, .. } => {
            let urls: Vec<String> = buttons.into_iter().map(|b| b.url).collect();
            format!("{text}\n{}", urls.join("\n"))
        }
        Msg::Sms { text } | Msg::Lms { text, .. } | Msg::Mms { text, .. } => text,
    }
}

/// 문자에 들어 있는 쿠폰 링크 토큰
fn token_in(text: &str) -> String {
    let i = text.find("/g/").expect("링크") + 3;
    text[i..]
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .collect()
}

#[sqlx::test(migrator = "infra::db::MIGRATOR")]
async fn self_resend_and_link_reissue(pool: PgPool) {
    use infra::process::admin_auth::{create_admin, Role};
    let t = setup(pool).await;
    let jwt = api::auth::Jwt::new(b"test-secret-test-secret-test-secret");
    let cs = jwt
        .admin_token(
            &t.ctx,
            create_admin(&t.ctx, "cs@example.com", Role::Cs)
                .await
                .unwrap()
                .user
                .id,
        )
        .await
        .unwrap();
    let viewer = jwt
        .admin_token(
            &t.ctx,
            create_admin(&t.ctx, "viewer@example.com", Role::Viewer)
                .await
                .unwrap()
                .user
                .id,
        )
        .await
        .unwrap();
    let buyer = guest_token(&t, "010-1111-2222").await;
    let (_, gift) = call(
        &t,
        "POST",
        "/api/v1/orders",
        Some(&buyer),
        Some("s1"),
        Some(json!({
            "purpose": "gift",
            "items": [{"productId": SURF, "quantity": 1}],
            "buyer": {"name": "김민지", "phone": "010-1111-2222"},
            "recipients": [{"name": "박서준", "phone": "010-3333-4444"}],
            "agreedTermIds": TERMS,
        })),
    )
    .await;
    let order_no = gift["orderNo"].as_str().unwrap().to_string();
    let (st, _) = call(
        &t,
        "POST",
        "/api/v1/payments/toss/confirm",
        Some(&buyer),
        Some("sc1"),
        Some(json!({"paymentKey": "pk_s1", "orderId": order_no, "amount": gift["total"]})),
    )
    .await;
    assert_eq!(st, 200);
    infra::process::jobs::drain(&t.ctx).await.unwrap();
    let first = msg_text(t.sms.last_to("01033334444").expect("쿠폰 도착").body);
    let v1 = token_in(&first);
    let page_url = format!("/api/v1/g/{v1}");

    // 셀프 재발송: 하루 3번
    let before = t.sms.sent().len();
    for i in 0..3 {
        let (st, r) = call(&t, "POST", &format!("{page_url}/resend"), None, None, None).await;
        assert_eq!(st, 202, "{i}: {r}");
        assert_eq!(r["toMasked"], "010-****-4444");
        assert_eq!(r["resendRemaining"]["today"], 2 - i);
        assert_eq!(r["resendRemaining"]["total"], 4 - i);
    }
    let (st, b) = call(&t, "POST", &format!("{page_url}/resend"), None, None, None).await;
    assert_eq!((st, b["code"].as_str()), (429, Some("RESEND_LIMIT")), "{b}");
    infra::process::jobs::drain(&t.ctx).await.unwrap();
    assert_eq!(t.sms.sent().len(), before + 3);
    assert_eq!(
        msg_text(t.sms.last_to("01033334444").unwrap().body),
        first,
        "같은 번호·같은 링크"
    );
    let (_, page) = call(&t, "GET", &page_url, None, None, None).await;
    assert_eq!(page["resendRemaining"], json!({"today": 0, "total": 2}));
    assert_eq!(page["actions"][0]["enabled"], false);
    assert!(page["actions"][0]["disabledReason"]
        .as_str()
        .unwrap()
        .contains("하루"));
    let coupon_id = page["couponId"].as_str().unwrap().to_string();

    // 링크 재발급: 보기 전용 불가, 사유 필수
    let reissue = format!("/api/admin/v1/coupons/{coupon_id}/reissue-link");
    let (st, _) = call(
        &t,
        "POST",
        &reissue,
        Some(&viewer),
        None,
        Some(json!({"reason": "링크 재발급 요청"})),
    )
    .await;
    assert_eq!(st, 403);
    let (st, b) = call(
        &t,
        "POST",
        &reissue,
        Some(&cs),
        None,
        Some(json!({"reason": ""})),
    )
    .await;
    assert_eq!((st, b["code"].as_str()), (422, Some("REASON_REQUIRED")));
    let (st, r) = call(
        &t,
        "POST",
        &reissue,
        Some(&cs),
        None,
        Some(json!({"reason": "받는 분이 링크를 다른 사람에게 보냈다고 함"})),
    )
    .await;
    assert_eq!(st, 200, "{r}");
    assert_eq!(r["tokenVersion"], 2);
    let (st, gone) = call(&t, "GET", &page_url, None, None, None).await;
    assert_eq!(st, 410);
    assert_eq!(gone["code"], "LINK_GONE");
    assert_eq!(gone["reason"], "reissued");
    let (st, _) = call(&t, "POST", &format!("{page_url}/resend"), None, None, None).await;
    assert_eq!(st, 410, "이전 링크로는 재발송도 안 된다");

    // 새 링크가 문자로 나간다
    infra::process::jobs::drain(&t.ctx).await.unwrap();
    let second = msg_text(t.sms.last_to("01033334444").unwrap().body);
    let v2 = token_in(&second);
    assert_ne!(v1, v2);
    let (st, page) = call(&t, "GET", &format!("/api/v1/g/{v2}"), None, None, None).await;
    assert_eq!(st, 200, "{page}");
    assert_eq!(page["status"], "active");

    // 유출 의심: 이전 링크는 고객센터 안내(revoked)
    let (st, r) = call(
        &t,
        "POST",
        &reissue,
        Some(&cs),
        None,
        Some(json!({"reason": "링크 유출 의심", "leakSuspected": true})),
    )
    .await;
    assert_eq!((st, r["tokenVersion"].as_i64()), (200, Some(3)), "{r}");
    let (st, gone) = call(&t, "GET", &format!("/api/v1/g/{v2}"), None, None, None).await;
    assert_eq!((st, gone["reason"].as_str()), (410, Some("revoked")));
    let (_, cd) = call(
        &t,
        "GET",
        &format!("/api/admin/v1/coupons/{coupon_id}"),
        Some(&viewer),
        None,
        None,
    )
    .await;
    assert_eq!(cd["tokenVersion"], 3);
    assert_eq!(cd["tokenRevokedReason"], "leak_suspected");
    assert_eq!(cd["resendCount"], 3);
    let reasons: Vec<&str> = cd["events"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|e| e["reason"].as_str())
        .collect();
    assert_eq!(reasons.iter().filter(|r| **r == "self_resend").count(), 3);
    assert_eq!(reasons.iter().filter(|r| **r == "link_reissued").count(), 2);
}

/// 결제까지 마치고 첫 쿠폰 ID (purpose: self·gift)
async fn paid_coupon(t: &T, token: &str, key: &str, body: Value) -> String {
    let (st, order) = call(
        t,
        "POST",
        "/api/v1/orders",
        Some(token),
        Some(key),
        Some(body),
    )
    .await;
    assert_eq!(st, 201, "{order}");
    let order_no = order["orderNo"].as_str().unwrap().to_string();
    let (st, _) = call(
        t,
        "POST",
        "/api/v1/payments/toss/confirm",
        Some(token),
        Some(&format!("{key}c")),
        Some(json!({"paymentKey": format!("pk_{key}"), "orderId": order_no, "amount": order["total"]})),
    )
    .await;
    assert_eq!(st, 200);
    infra::process::jobs::drain(&t.ctx).await.unwrap();
    let (id,): (uuid::Uuid,) = sqlx::query_as(
        "SELECT c.id FROM coupons c JOIN order_items oi ON oi.id = c.order_item_id JOIN orders o ON o.id = oi.order_id WHERE o.order_no = $1",
    )
    .bind(&order_no)
    .fetch_one(&t.ctx.pool)
    .await
    .unwrap();
    id.to_string()
}

async fn expire(t: &T, coupon_id: &str, paid: i64) {
    // 시험용으로 결제 금액을 바꾼다: 주문 총액도 함께 (품목 합계 ≤ 총액 트리거)
    sqlx::query(
        "UPDATE orders o SET total = o.total + ($2 - c.paid_amount), subtotal = o.subtotal + ($2 - c.paid_amount)
         FROM coupons c JOIN order_items oi ON oi.id = c.order_item_id WHERE c.id = $1::uuid AND o.id = oi.order_id",
    )
    .bind(coupon_id)
    .bind(paid)
    .execute(&t.ctx.pool)
    .await
    .unwrap();
    sqlx::query("UPDATE coupons SET status = 'expired', paid_amount = $2 WHERE id = $1::uuid")
        .bind(coupon_id)
        .bind(paid)
        .execute(&t.ctx.pool)
        .await
        .unwrap();
}

#[sqlx::test(migrator = "infra::db::MIGRATOR")]
async fn after_expiry_bank_refund(pool: PgPool) {
    use infra::process::admin_auth::{create_admin, Role};
    let t = setup(pool).await;
    let jwt = api::auth::Jwt::new(b"test-secret-test-secret-test-secret");
    let mut admins = vec![];
    for (mail, role) in [
        ("ops@example.com", Role::Ops),
        ("fin1@example.com", Role::Finance),
        ("fin2@example.com", Role::Finance),
    ] {
        admins.push(
            jwt.admin_token(
                &t.ctx,
                create_admin(&t.ctx, mail, role).await.unwrap().user.id,
            )
            .await
            .unwrap(),
        );
    }
    let (ops, fin1, fin2) = (&admins[0], &admins[1], &admins[2]);
    let buyer = guest_token(&t, "010-1111-2222").await;
    let coupon = paid_coupon(&t, &buyer, "r1", order_body()).await;
    let link = t.ctx.crypto.link_token(coupon.parse().unwrap(), 1);
    let g = format!("/api/v1/g/{link}");

    // 만료 전에는 신청할 수 없다
    let (_, pv) = call(&t, "GET", &format!("{g}/refund-preview"), None, None, None).await;
    assert_eq!(pv["available"], false);
    assert!(pv["disabledReason"].as_str().unwrap().contains("유효기간"));

    // 결제 12만원으로 만들어 만료 → 95%, 승인자·지급자 분리 대상
    expire(&t, &coupon, 120_000).await;
    let (_, page) = call(&t, "GET", &g, None, None, None).await;
    assert_eq!(page["actions"][2]["type"], "refund");
    assert_eq!(page["actions"][2]["enabled"], true);
    assert!(page["refund"].is_null());
    let (st, pv) = call(&t, "GET", &format!("{g}/refund-preview"), None, None, None).await;
    assert_eq!(st, 200, "{pv}");
    assert_eq!(
        (pv["refundRateBps"].as_i64(), pv["refundAmount"].as_i64()),
        (Some(9500), Some(114_000))
    );
    let term = pv["terms"][0]["id"].clone();
    let (st, banks) = call(&t, "GET", "/api/v1/banks", None, None, None).await;
    assert_eq!((st, banks[0]["code"].as_str()), (200, Some("004")));

    let req = |account: &str, terms: Value| json!({"bankCode": "004", "accountNo": account, "accountHolder": "김민지", "agreedTermIds": terms});
    let (st, b) = call(
        &t,
        "POST",
        &format!("{g}/refund-requests"),
        Some(&buyer),
        Some("q1"),
        Some(req("110-123-450000", json!([]))),
    )
    .await;
    assert_eq!((st, b["code"].as_str()), (400, Some("TERMS_REQUIRED")));
    let stranger = guest_token(&t, "010-9999-8888").await;
    let (st, b) = call(
        &t,
        "POST",
        &format!("{g}/refund-requests"),
        Some(&stranger),
        Some("q2"),
        Some(req("110123450000", json!([term]))),
    )
    .await;
    assert_eq!((st, b["code"].as_str()), (403, Some("NOT_REQUESTER")));
    let (st, b) = call(
        &t,
        "POST",
        &format!("{g}/refund-requests"),
        Some(&buyer),
        Some("q3"),
        Some(req("12-34", json!([term]))),
    )
    .await;
    assert_eq!((st, b["code"].as_str()), (422, Some("INVALID_ACCOUNT")));

    // 예금주 불일치(mock: 끝자리 0000) → 계좌 다시 입력 안내
    let (st, acc) = call(
        &t,
        "POST",
        &format!("{g}/refund-requests"),
        Some(&buyer),
        Some("q4"),
        Some(req("110-123-450000", json!([term]))),
    )
    .await;
    assert_eq!(st, 202, "{acc}");
    assert_eq!(acc["refundAmount"], 114_000);
    assert_eq!(acc["holderVerification"], "mismatch");
    let refund_id = acc["refundId"].as_str().unwrap().to_string();
    let (st, again) = call(
        &t,
        "POST",
        &format!("{g}/refund-requests"),
        Some(&buyer),
        Some("q4"),
        Some(req("110-123-450000", json!([term]))),
    )
    .await;
    assert_eq!(
        (st, again["refundId"].as_str()),
        (202, Some(refund_id.as_str())),
        "같은 멱등키"
    );
    infra::process::jobs::drain(&t.ctx).await.unwrap();
    let notice = msg_text(t.sms.last_to("01011112222").unwrap().body);
    assert!(notice.contains("계좌를 다시 입력"), "{notice}");
    let (_, page) = call(&t, "GET", &g, None, None, None).await;
    assert_eq!(page["status"], "refund_pending");
    assert_eq!(page["refund"]["holderCheck"], "mismatch");
    assert_eq!(page["refund"]["accountMasked"], "********0000");

    // 승인 전 지급 불가, 운영자(ops)는 지급 불가
    let rf = format!("/api/admin/v1/refunds/{refund_id}");
    let (st, _) = call(&t, "POST", &format!("{rf}/paid"), Some(ops), None, None).await;
    assert_eq!(st, 403);
    let (st, b) = call(&t, "POST", &format!("{rf}/paid"), Some(fin2), None, None).await;
    assert_eq!((st, b["code"].as_str()), (409, Some("REFUND_STATE")));

    // 계좌 바꾸기 → 확인됨
    let (st, upd) = call(
        &t,
        "PUT",
        &format!("{g}/refund-account"),
        Some(&buyer),
        None,
        Some(json!({"bankCode": "090", "accountNo": "3333-01-1234567", "accountHolder": "김민지"})),
    )
    .await;
    assert_eq!(st, 200, "{upd}");
    assert_eq!(upd["holderVerification"], "verified");
    let (st, b) = call(
        &t,
        "PUT",
        &format!("{g}/refund-account"),
        Some(&buyer),
        None,
        Some(json!({"bankCode": "090", "accountNo": "3333011234568", "accountHolder": "김민지"})),
    )
    .await;
    assert_eq!((st, b["code"].as_str()), (409, Some("ACCOUNT_LOCKED")));

    // 목록 → 승인(fin1) → 같은 사람 지급은 막힘 → 다른 사람이 계좌 보고 지급
    let (st, list) = call(
        &t,
        "GET",
        "/api/admin/v1/refunds?kind=after_expiry",
        Some(ops),
        None,
        None,
    )
    .await;
    assert_eq!(st, 200, "{list}");
    let list = &list["items"];
    assert_eq!(list.as_array().unwrap().len(), 1);
    assert_eq!(list[0]["dualControl"], true);
    assert_eq!(list[0]["bankName"], "카카오뱅크");
    assert_eq!(list[0]["accountHolder"], "김*지");
    let (st, d) = call(&t, "POST", &format!("{rf}/approve"), Some(fin1), None, None).await;
    assert_eq!(st, 200, "{d}");
    assert_eq!(d["status"], "approved");
    assert_eq!(d["approvedBy"], "fin1@example.com");
    let (st, b) = call(&t, "POST", &format!("{rf}/paid"), Some(fin1), None, None).await;
    assert_eq!((st, b["code"].as_str()), (409, Some("DUAL_CONTROL")));
    let (st, b) = call(
        &t,
        "POST",
        &format!("{rf}/reveal-account"),
        Some(ops),
        None,
        Some(json!({"reason": "이체"})),
    )
    .await;
    assert_eq!(st, 403, "{b}");
    let (st, a) = call(
        &t,
        "POST",
        &format!("{rf}/reveal-account"),
        Some(fin2),
        None,
        Some(json!({"reason": "은행 이체"})),
    )
    .await;
    assert_eq!(st, 200, "{a}");
    assert_eq!(a["accountNo"], "3333011234567");
    let (st, d) = call(&t, "POST", &format!("{rf}/paid"), Some(fin2), None, None).await;
    assert_eq!(st, 200, "{d}");
    assert_eq!(d["status"], "completed");
    assert_eq!(d["paidBy"], "fin2@example.com");
    let actions: Vec<&str> = d["logs"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|l| l["action"].as_str())
        .collect();
    assert_eq!(
        actions,
        ["refund.approve", "refund.reveal_account", "refund.paid"]
    );

    // 원장·주문·쿠폰·계좌 파기·안내
    let (ledger,): (i64,) = sqlx::query_as("SELECT sum(amount)::bigint FROM ledger_entries WHERE refund_id = $1::uuid AND entry_type = 'bank_refund'")
        .bind(&refund_id).fetch_one(&t.ctx.pool).await.unwrap();
    assert_eq!(ledger, -114_000);
    let (purged, status): (bool, String) = sqlx::query_as(
        "SELECT r.account_enc IS NULL AND r.account_purged_at IS NOT NULL, c.status FROM refunds r JOIN coupons c ON c.id = r.coupon_id WHERE r.id = $1::uuid")
        .bind(&refund_id).fetch_one(&t.ctx.pool).await.unwrap();
    assert!(purged);
    assert_eq!(status, "refunded");
    infra::process::jobs::drain(&t.ctx).await.unwrap();
    let done = msg_text(t.sms.last_to("01011112222").unwrap().body);
    assert!(
        done.contains("114,000원") && done.contains("카카오뱅크"),
        "{done}"
    );
    let (st, page) = call(&t, "GET", &g, None, None, None).await;
    assert_eq!(st, 200, "환불 끝난 쿠폰도 결과를 보여 준다");
    assert_eq!(page["refund"]["status"], "completed");
    let (st, b) = call(
        &t,
        "POST",
        &format!("{rf}/reject"),
        Some(fin1),
        None,
        Some(json!({"reason": "늦은 거절"})),
    )
    .await;
    assert_eq!((st, b["code"].as_str()), (409, Some("REFUND_STATE")));
}

#[sqlx::test(migrator = "infra::db::MIGRATOR")]
async fn after_expiry_refund_reject_and_transferee(pool: PgPool) {
    use infra::process::admin_auth::{create_admin, Role};
    let t = setup(pool).await;
    let jwt = api::auth::Jwt::new(b"test-secret-test-secret-test-secret");
    let ops = jwt
        .admin_token(
            &t.ctx,
            create_admin(&t.ctx, "ops@example.com", Role::Ops)
                .await
                .unwrap()
                .user
                .id,
        )
        .await
        .unwrap();
    let buyer = guest_token(&t, "010-1111-2222").await;
    let coupon = paid_coupon(
        &t,
        &buyer,
        "j1",
        json!({
            "purpose": "gift",
            "items": [{"productId": SURF, "quantity": 1}],
            "buyer": {"name": "김민지", "phone": "010-1111-2222"},
            "recipients": [{"name": "박서준", "phone": "010-3333-4444"}],
            "agreedTermIds": TERMS,
        }),
    )
    .await;
    expire(&t, &coupon, 45_000).await;
    let g = format!(
        "/api/v1/g/{}",
        t.ctx.crypto.link_token(coupon.parse().unwrap(), 1)
    );
    let (_, pv) = call(&t, "GET", &format!("{g}/refund-preview"), None, None, None).await;
    assert_eq!(pv["refundAmount"], 40_500, "5만원 이하 90%");
    let body = json!({"bankCode": "088", "accountNo": "110123456789", "accountHolder": "박서준", "agreedTermIds": [pv["terms"][0]["id"]]});

    // 선물 받은 분은 BR-43 flag로 막힘
    let recipient = guest_token(&t, "010-3333-4444").await;
    let (st, b) = call(
        &t,
        "POST",
        &format!("{g}/refund-requests"),
        Some(&recipient),
        Some("x1"),
        Some(body.clone()),
    )
    .await;
    assert_eq!((st, b["code"].as_str()), (403, Some("FEATURE_DISABLED")));

    let (st, acc) = call(
        &t,
        "POST",
        &format!("{g}/refund-requests"),
        Some(&buyer),
        Some("x2"),
        Some(body.clone()),
    )
    .await;
    assert_eq!(st, 202, "{acc}");
    let (st, b) = call(
        &t,
        "POST",
        &format!("{g}/refund-requests"),
        Some(&buyer),
        Some("x3"),
        Some(body),
    )
    .await;
    assert_eq!(
        (st, b["code"].as_str()),
        (409, Some("NOT_REFUNDABLE")),
        "진행 중이면 다시 못 한다"
    );
    let rf = format!(
        "/api/admin/v1/refunds/{}",
        acc["refundId"].as_str().unwrap()
    );
    let (st, b) = call(
        &t,
        "POST",
        &format!("{rf}/reject"),
        Some(&ops),
        None,
        Some(json!({"reason": " "})),
    )
    .await;
    assert_eq!((st, b["code"].as_str()), (422, Some("REASON_REQUIRED")));
    let (st, d) = call(
        &t,
        "POST",
        &format!("{rf}/reject"),
        Some(&ops),
        None,
        Some(json!({"reason": "구매 확인이 필요해요"})),
    )
    .await;
    assert_eq!(st, 200, "{d}");
    assert_eq!(d["status"], "rejected");
    let (_, page) = call(&t, "GET", &g, None, None, None).await;
    assert_eq!(page["status"], "expired", "쿠폰은 만료로 돌아간다");
    assert_eq!(page["refund"]["rejectReason"], "구매 확인이 필요해요");
    assert_eq!(page["actions"][2]["enabled"], true, "다시 신청할 수 있다");
    infra::process::jobs::drain(&t.ctx).await.unwrap();
    let text = msg_text(t.sms.last_to("01011112222").unwrap().body);
    assert!(text.contains("구매 확인이 필요해요"), "{text}");
    let (enc,): (bool,) =
        sqlx::query_as("SELECT account_enc IS NULL FROM refunds WHERE coupon_id = $1::uuid")
            .bind(&coupon)
            .fetch_one(&t.ctx.pool)
            .await
            .unwrap();
    assert!(enc, "거절하면 계좌를 지운다");
}
