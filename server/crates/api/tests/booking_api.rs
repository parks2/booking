//! HTTP 예약 흐름: 검색 → 견적 → 주문 → 결제 → 확정 → 취소 (07-booking.md S10·S11)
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

fn days(n: i64) -> String {
    (domain::time::kst_date(chrono::Utc::now()) + chrono::Duration::days(n)).to_string()
}

const BOOKING_TERMS: [&str; 4] = [
    "01940000-0000-7000-8006-000000000001",
    "01940000-0000-7000-8006-000000000002",
    "01940000-0000-7000-8006-000000000005",
    "01940000-0000-7000-8006-000000000006",
];

#[sqlx::test(migrator = "infra::db::MIGRATOR")]
async fn stay_search_quote_order_cancel(pool: PgPool) {
    let t = setup(pool).await;
    let (ci, co) = (days(10), days(12));
    let (st, list) = call(
        &t,
        "GET",
        &format!("/api/v1/stays?checkIn={ci}&checkOut={co}&adults=2"),
        None,
        None,
        None,
    )
    .await;
    assert_eq!(st, 200, "{list}");
    let stays = list["stays"].as_array().unwrap();
    assert!(stays.len() >= 2, "{list}");
    let direct = stays
        .iter()
        .find(|g| g["supplier"] == "direct_sokcho")
        .unwrap();
    assert!(
        direct["freeCancelUntil"].is_string(),
        "직접 계약은 무료 취소 기한을 검색에서 보여 준다"
    );
    let offer = &direct["offers"][0];

    let (st, q) = call(&t, "POST", "/api/v1/booking-quotes", None, None, Some(json!({
        "offerId": offer["offerId"], "checkIn": ci, "checkOut": co, "adults": 2, "expectedAmount": offer["amount"]
    }))).await;
    assert_eq!(st, 201, "{q}");
    assert_eq!(q["changed"], false);
    assert_eq!(q["cancelPolicy"][0]["refundBps"], 10000);

    let tok = guest_token(&t, "010-1111-2222").await;
    let body = json!({
        "purpose": "self",
        "items": [{"type": "stay", "quoteId": q["quoteId"], "guest": {"name": "김민지"}}],
        "buyer": {"name": "김민지", "phone": "010-1111-2222"},
        "agreedTermIds": BOOKING_TERMS,
    });
    let (st, order) = call(
        &t,
        "POST",
        "/api/v1/orders",
        Some(&tok),
        Some("b1"),
        Some(body),
    )
    .await;
    assert_eq!(st, 201, "{order}");
    assert_eq!(order["total"], q["amount"]);
    let order_no = order["orderNo"].as_str().unwrap();
    let (st, paid) = call(
        &t,
        "POST",
        "/api/v1/payments/toss/confirm",
        Some(&tok),
        Some("c1"),
        Some(json!({"paymentKey": "pk_b1", "orderId": order_no, "amount": order["total"]})),
    )
    .await;
    assert_eq!(st, 200, "{paid}");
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
    let no = view["bookings"][0]["bookingNo"]
        .as_str()
        .unwrap()
        .to_string();
    let otok = paid["orderAccessToken"].as_str().unwrap();
    let (st, b) = call(
        &t,
        "GET",
        &format!("/api/v1/bookings/{no}"),
        Some(otok),
        None,
        None,
    )
    .await;
    assert_eq!(st, 200, "{b}");
    assert_eq!(b["displayStatus"], "confirmed");
    assert_eq!(b["actions"][0], "cancel");

    let (st, p) = call(
        &t,
        "GET",
        &format!("/api/v1/bookings/{no}/cancel-preview"),
        Some(&tok),
        None,
        None,
    )
    .await;
    assert_eq!((st, &p["refundAmount"]), (200, &q["amount"]));
    let (st, c) = call(
        &t,
        "POST",
        &format!("/api/v1/bookings/{no}/cancel"),
        Some(&tok),
        Some("x1"),
        None,
    )
    .await;
    assert_eq!(st, 202, "{c}");
    // 같은 키 재요청 → 같은 응답
    let (st, again) = call(
        &t,
        "POST",
        &format!("/api/v1/bookings/{no}/cancel"),
        Some(&tok),
        Some("x1"),
        None,
    )
    .await;
    assert_eq!((st, &again["refundId"]), (202, &c["refundId"]));
    infra::process::jobs::drain(&t.ctx).await.unwrap();
    let (_, b) = call(
        &t,
        "GET",
        &format!("/api/v1/bookings/{no}"),
        Some(&tok),
        None,
        None,
    )
    .await;
    assert_eq!(b["status"], "cancelled");
    // 다른 번호로는 못 본다
    let other = guest_token(&t, "010-3333-4444").await;
    let (st, _) = call(
        &t,
        "GET",
        &format!("/api/v1/bookings/{no}"),
        Some(&other),
        None,
        None,
    )
    .await;
    assert_eq!(st, 404);
}

#[sqlx::test(migrator = "infra::db::MIGRATOR")]
async fn booking_edge_endpoints(pool: PgPool) {
    let t = setup(pool).await;
    // 날짜 없이 견적 → 400
    let (st, _) = call(
        &t,
        "POST",
        "/api/v1/booking-quotes",
        None,
        None,
        Some(json!({"offerId": "mock_stay:x"})),
    )
    .await;
    assert_eq!(st, 400);
    // 렌터카 검색
    let from = (chrono::Utc::now() + chrono::Duration::days(3))
        .to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let to = (chrono::Utc::now() + chrono::Duration::days(5))
        .to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let (st, cars) = call(
        &t,
        "GET",
        &format!("/api/v1/cars?pickupAt={from}&returnAt={to}"),
        None,
        None,
        None,
    )
    .await;
    assert_eq!(st, 200, "{cars}");
    assert!(!cars["cars"].as_array().unwrap().is_empty());
    // 웹훅 서명 오류 → 401, 모르는 공급사 → 404
    let (st, _) = call(
        &t,
        "POST",
        "/api/v1/webhooks/suppliers/mock_stay",
        None,
        None,
        Some(json!({"eventKey": "e", "bookingId": "x"})),
    )
    .await;
    assert_eq!(st, 401);
    let (st, _) = call(
        &t,
        "POST",
        "/api/v1/webhooks/suppliers/nope",
        None,
        None,
        Some(json!({})),
    )
    .await;
    assert_eq!(st, 404);
    // 항공 연결 (BR-95)
    let d = days(20);
    let (st, f) = call(
        &t,
        "GET",
        &format!("/api/v1/flights/handoff?from=GMP&to=CJU&date={d}&adults=2"),
        None,
        None,
        None,
    )
    .await;
    assert_eq!(st, 200, "{f}");
    assert!(f["url"].as_str().unwrap().contains("from=GMP"));
    let (n,): (i64,) =
        sqlx::query_as("SELECT count(*) FROM affiliate_clicks WHERE placement = 'flight_search'")
            .fetch_one(&t.ctx.pool)
            .await
            .unwrap();
    assert_eq!(n, 1);
    let (st, _) = call(
        &t,
        "GET",
        &format!("/api/v1/flights/handoff?from=GMP&to=GMP&date={d}"),
        None,
        None,
        None,
    )
    .await;
    assert_eq!(st, 400);
}
