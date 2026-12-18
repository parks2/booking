//! 모든 어댑터 구현이 같은 계약을 지키는지 (호환성 테스트)
use integrations::bank::MockAccountVerifier;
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
    let acc = MockAccountVerifier::new();
    acc.set_holder("004", "12345678901", "김여기");
    contract::account_verifier(&acc, "004", "12345678901", "김여기").await;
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

#[tokio::test]
async fn object_stores_satisfy_contract() {
    use integrations::storage::{LocalStore, MemoryStore};
    contract::object_store(&MemoryStore::default(), "t").await;
    let dir = std::env::temp_dir().join(format!("yeogi-store-{}", rand_suffix()));
    contract::object_store(&LocalStore::new(&dir, "http://localhost:8080/files"), "t").await;
    let _ = std::fs::remove_dir_all(dir);
}

fn rand_suffix() -> String {
    format!(
        "{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    )
}

/// S3 모의 서버: 상태를 기억하고, 서명 헤더 형식과 본문 해시가 맞는지 본다 (서명 값 자체는 AWS 테스트 벡터로 단위 테스트)
struct FakeS3 {
    objects: std::sync::Mutex<std::collections::HashMap<String, Vec<u8>>>,
}

impl wiremock::Respond for FakeS3 {
    fn respond(&self, req: &wiremock::Request) -> ResponseTemplate {
        use sha2::{Digest, Sha256};
        let auth = req
            .headers
            .get("authorization")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        let date = req
            .headers
            .get("x-amz-date")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        let hash = req
            .headers
            .get("x-amz-content-sha256")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        let scope_ok = auth.starts_with(&format!(
            "AWS4-HMAC-SHA256 Credential=AK/{}/kr-standard/s3/aws4_request, SignedHeaders=",
            date.get(..8).unwrap_or("-")
        ));
        if !scope_ok || hash != hex::encode(Sha256::digest(&req.body)) {
            return ResponseTemplate::new(403)
                .set_body_string("<Error><Code>SignatureDoesNotMatch</Code></Error>");
        }
        let key = req.url.path().trim_start_matches("/bucket/").to_string();
        let mut o = self.objects.lock().unwrap();
        match req.method.as_str() {
            "PUT" => {
                o.insert(key, req.body.clone());
                ResponseTemplate::new(200)
            }
            "GET" => match o.get(&key) {
                Some(b) => ResponseTemplate::new(200).set_body_bytes(b.clone()),
                None => ResponseTemplate::new(404)
                    .set_body_string("<Error><Code>NoSuchKey</Code></Error>"),
            },
            "DELETE" => {
                o.remove(&key);
                ResponseTemplate::new(204)
            }
            _ => ResponseTemplate::new(405),
        }
    }
}

fn s3(endpoint: &str, secret: &str) -> integrations::storage::S3Store {
    integrations::storage::S3Store::new(integrations::storage::S3Config {
        endpoint: endpoint.into(),
        region: "kr-standard".into(),
        bucket: "bucket".into(),
        access_key_id: "AK".into(),
        secret_access_key: secret.into(),
        path_style: true,
        public_base_url: "https://img.example.com".into(),
    })
}

#[tokio::test]
async fn s3_satisfies_contract_and_classifies_errors() {
    use integrations::storage::ObjectStore;
    let server = MockServer::start().await;
    Mock::given(wiremock::matchers::path_regex("^/bucket/.+"))
        .respond_with(FakeS3 {
            objects: Default::default(),
        })
        .mount(&server)
        .await;
    let store = s3(&server.uri(), "SK");
    assert_eq!(store.info().provider, "s3");
    contract::object_store(&store, "t").await;

    // 권한 오류는 영구, 연결 실패는 재시도
    let bad = MockServer::start().await;
    Mock::given(method("PUT"))
        .respond_with(
            ResponseTemplate::new(403)
                .set_body_string("<Error><Code>AccessDenied</Code><Message>x</Message></Error>"),
        )
        .mount(&bad)
        .await;
    let e = s3(&bad.uri(), "SK")
        .put("a.jpg", b"x".to_vec(), "image/jpeg")
        .await
        .unwrap_err();
    assert_eq!(
        (e.kind, e.code.as_str()),
        (ErrorKind::Permanent, "AccessDenied")
    );
    let e = s3("http://127.0.0.1:9", "SK")
        .get("a.jpg")
        .await
        .unwrap_err();
    assert_eq!(e.kind, ErrorKind::Retryable);
}

/// 실제 S3 호환 저장소로 계약 확인 (스테이징·MinIO). `S3_CONTRACT_ENDPOINT`가 있을 때만
#[tokio::test]
async fn s3_live_contract_when_configured() {
    let Ok(endpoint) = std::env::var("S3_CONTRACT_ENDPOINT") else {
        return;
    };
    let v = |k: &str| std::env::var(k).unwrap_or_default();
    let store = integrations::storage::S3Store::new(integrations::storage::S3Config {
        endpoint,
        region: v("S3_CONTRACT_REGION"),
        bucket: v("S3_CONTRACT_BUCKET"),
        access_key_id: v("S3_CONTRACT_ACCESS_KEY_ID"),
        secret_access_key: v("S3_CONTRACT_SECRET_ACCESS_KEY"),
        path_style: v("S3_CONTRACT_PATH_STYLE") == "true",
        public_base_url: "https://img.example.com".into(),
    });
    contract::object_store(&store, &format!("contract-{}", rand_suffix())).await;
}
