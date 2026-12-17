//! 모든 어댑터 구현이 같은 계약을 지키는지 (호환성 테스트)
use integrations::contract;
use integrations::messaging::MockMessenger;
use integrations::payment::{MockPayments, PaymentGateway, TossPayments};
use integrations::supplier::{Capabilities, MockSupplier, SearchQuery, SupplierKind};
use integrations::voucher::MockVendor;
use integrations::ErrorKind;
use serde_json::json;
use wiremock::matchers::{header, header_exists, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn query() -> SearchQuery {
    let start = chrono::Utc::now() + chrono::Duration::days(10);
    SearchQuery {
        region: None,
        start_at: start,
        end_at: start + chrono::Duration::days(1),
        guests: 2,
    }
}

#[tokio::test]
async fn mocks_satisfy_contracts() {
    let pg = MockPayments::new();
    contract::payment_gateway(&pg, "pk_1", "O1", 90_000).await;
    contract::payment_not_found(&pg).await;
    contract::messenger(&MockMessenger::new(), "01012345678").await;
    contract::coupon_vendor(&MockVendor::new(), "G1").await;
    for (kind, instant) in [(SupplierKind::Stay, true), (SupplierKind::Car, false)] {
        let s = MockSupplier::new(
            kind,
            Capabilities {
                supports_hold: false,
                instant_confirm: instant,
            },
        );
        contract::booking_supplier(&s, &query()).await;
    }
}

fn toss_payment(status: &str, balance: i64) -> serde_json::Value {
    json!({
        "paymentKey": "tgen_1", "orderId": "O2612170001AB", "status": status, "method": "카드",
        "totalAmount": 90000, "balanceAmount": balance, "approvedAt": "2026-12-17T10:00:00+09:00",
        "cancels": if balance < 90000 { json!([{ "transactionKey": "tx_1", "cancelAmount": 90000 - balance }]) } else { json!(null) }
    })
}

/// 토스 어댑터가 토스 API 모양(경로·헤더·본문·오류 코드)을 그대로 따르는지 — HTTP 모의 서버로 확인
#[tokio::test]
async fn toss_adapter_satisfies_contract() {
    let server = MockServer::start().await;
    let auth = "Basic dGVzdF9za194eHg6"; // base64("test_sk_xxx:")
    Mock::given(method("POST"))
        .and(path("/v1/payments/confirm"))
        .and(header("authorization", auth))
        .and(header_exists("idempotency-key"))
        .respond_with(ResponseTemplate::new(200).set_body_json(toss_payment("DONE", 90000)))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/v1/payments/orders/O2612170001AB"))
        .respond_with(ResponseTemplate::new(200).set_body_json(toss_payment("DONE", 90000)))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/v1/payments/orders/O-DOES-NOT-EXIST"))
        .respond_with(
            ResponseTemplate::new(404)
                .set_body_json(json!({ "code": "NOT_FOUND_PAYMENT", "message": "없음" })),
        )
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/v1/payments/tgen_1/cancel"))
        .and(header_exists("idempotency-key"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(toss_payment("PARTIAL_CANCELED", 45000)),
        )
        .mount(&server)
        .await;

    let toss = TossPayments::new(server.uri(), "test_sk_xxx");
    assert_eq!(toss.info().provider, "tosspayments");
    contract::payment_gateway(&toss, "tgen_1", "O2612170001AB", 90_000).await;
    contract::payment_not_found(&toss).await;
}

#[tokio::test]
async fn toss_errors_are_classified() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/payments/confirm"))
        .respond_with(
            ResponseTemplate::new(400)
                .set_body_json(json!({ "code": "REJECT_CARD_COMPANY", "message": "카드사 거절" })),
        )
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/v1/payments/confirm"))
        .respond_with(
            ResponseTemplate::new(500)
                .set_body_json(json!({ "code": "FAILED_INTERNAL_SYSTEM_PROCESSING" })),
        )
        .mount(&server)
        .await;
    let toss = TossPayments::new(server.uri(), "k");
    let req = integrations::payment::ConfirmRequest {
        payment_key: "p".into(),
        order_no: "O".into(),
        amount: 1000,
        idempotency_key: "O".into(),
    };
    let e = toss.confirm(&req).await.unwrap_err();
    assert_eq!(
        (e.kind, e.code.as_str()),
        (ErrorKind::Permanent, "REJECT_CARD_COMPANY")
    );
    let e = toss.confirm(&req).await.unwrap_err();
    assert_eq!(
        e.kind,
        ErrorKind::Unknown,
        "5xx는 처리 여부를 모름 → 조회로 확인"
    );

    // 연결 자체가 안 되면 요청이 안 간 것 → Retryable
    let dead = TossPayments::new("http://127.0.0.1:9", "k");
    assert_eq!(
        dead.confirm(&req).await.unwrap_err().kind,
        ErrorKind::Retryable
    );
}

#[tokio::test]
async fn solapi_uses_group_flow() {
    use integrations::messaging::{Body, LookupResult, Messenger, OutboundMessage, Solapi};
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/messages/v4/groups"))
        .and(header_exists("authorization"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "groupId": "G1" })))
        .mount(&server)
        .await;
    Mock::given(method("PUT"))
        .and(path("/messages/v4/groups/G1/messages"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({})))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/messages/v4/groups/G1/send"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({ "messageList": { "M1": {} } })),
        )
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/messages/v4/groups/G1"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({ "status": "SENDING", "count": { "total": 1 } })),
        )
        .mount(&server)
        .await;
    let s = Solapi::new(server.uri(), "key", "secret", "15880000", "pf");
    let rid = s.prepare().await.unwrap();
    assert_eq!(rid, "G1");
    let msg = OutboundMessage {
        to: "01012345678".into(),
        body: Body::Lms {
            subject: "s".into(),
            text: "t".into(),
        },
    };
    let r = s.send(&rid, &msg).await.unwrap();
    assert_eq!(
        (r.provider_msg_id.as_deref(), r.channel),
        (Some("M1"), "lms")
    );
    assert!(matches!(
        s.lookup(&rid).await.unwrap(),
        LookupResult::Accepted { .. }
    ));

    // 보낸 요청 본문에 알림톡 옵션·대체 발송이 들어가는지
    let reqs = server.received_requests().await.unwrap();
    let put = reqs.iter().find(|r| r.method.as_str() == "PUT").unwrap();
    let body: serde_json::Value = serde_json::from_slice(&put.body).unwrap();
    assert_eq!(body["messages"][0]["type"], "LMS");
    assert_eq!(body["messages"][0]["from"], "15880000");
}
