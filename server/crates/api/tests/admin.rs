//! 운영 어드민 API: 로그인(비밀번호 + TOTP, 잠금), 역할, 상품 이미지, 바코드 이미지 생성기 (F-810·812, BR-25g·54)
use api::{router, AppState, Config};
use axum::{body::Body, http::Request};
use http_body_util::BodyExt;
use infra::process::admin_auth::{base32_decode, create_admin, totp, Role};
use integrations::messaging::{Body as Msg, MockMessenger};
use serde_json::{json, Value};
use sqlx::PgPool;
use std::sync::Arc;
use tower::ServiceExt;

const SEED: &str = include_str!("../../../seeds/dev.sql");
const BAKERY: &str = "01940000-0000-7000-8004-000000000006";

struct T {
    st: AppState,
    sms: Arc<MockMessenger>,
}

impl T {
    async fn new(pool: PgPool) -> Self {
        sqlx::raw_sql(SEED).execute(&pool).await.unwrap();
        let sms = Arc::new(MockMessenger::new());
        let ext = integrations::Integrations::builder()
            .messenger(sms.clone())
            .build();
        let ctx = infra::Ctx::new(
            pool,
            infra::crypto::Crypto::for_tests(),
            ext,
            Default::default(),
        );
        T {
            st: AppState::new(
                ctx,
                api::auth::Jwt::new(b"test-secret-test-secret-test-secret"),
            ),
            sms,
        }
    }

    async fn call(
        &self,
        method: &str,
        uri: &str,
        token: Option<&str>,
        body: Option<Body>,
        ct: &str,
    ) -> (u16, Value) {
        let mut req = Request::builder()
            .method(method)
            .uri(uri)
            .header("content-type", ct);
        if let Some(t) = token {
            req = req.header("authorization", format!("Bearer {t}"));
        }
        let res = router(self.st.clone(), &Config::default())
            .oneshot(req.body(body.unwrap_or_else(Body::empty)).unwrap())
            .await
            .unwrap();
        let status = res.status().as_u16();
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }

    async fn json(
        &self,
        method: &str,
        uri: &str,
        token: Option<&str>,
        body: Value,
    ) -> (u16, Value) {
        self.call(
            method,
            uri,
            token,
            Some(Body::from(body.to_string())),
            "application/json",
        )
        .await
    }

    /// 운영자를 만들고 로그인 → 토큰
    async fn admin(&self, email: &str, role: Role) -> String {
        let n = create_admin(&self.st.ctx, email, role).await.unwrap();
        let otp = totp(
            &base32_decode(&n.totp_secret).unwrap(),
            chrono::Utc::now().timestamp(),
        );
        let (s, b) = self
            .json(
                "POST",
                "/api/admin/v1/auth/login",
                None,
                json!({ "email": email, "password": n.password, "otp": otp }),
            )
            .await;
        assert_eq!(s, 200, "{b}");
        assert_eq!(b["admin"]["role"], role.as_str());
        b["token"].as_str().unwrap().to_string()
    }
}

fn png(w: u32, h: u32) -> Vec<u8> {
    let mut out = Vec::new();
    image::DynamicImage::new_rgb8(w, h)
        .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
        .unwrap();
    out
}

#[sqlx::test(migrator = "infra::db::MIGRATOR")]
async fn login_totp_lockout_and_token_scopes(pool: PgPool) {
    let t = T::new(pool).await;
    let n = create_admin(&t.st.ctx, "Ops@Example.com", Role::Ops)
        .await
        .unwrap();
    let secret = base32_decode(&n.totp_secret).unwrap();
    let good = totp(&secret, chrono::Utc::now().timestamp());
    let login = |pw: String, otp: String| {
        let t = &t;
        async move {
            t.json(
                "POST",
                "/api/admin/v1/auth/login",
                None,
                json!({ "email": "ops@example.com", "password": pw, "otp": otp }),
            )
            .await
        }
    };
    assert_eq!(
        login(n.password.clone(), "000000".into()).await.1["code"],
        "LOGIN_FAILED"
    );
    assert_eq!(login("wrong".into(), good.clone()).await.0, 401);
    assert_eq!(
        t.json(
            "POST",
            "/api/admin/v1/auth/login",
            None,
            json!({ "email": "nobody@example.com", "password": "x", "otp": "123456" })
        )
        .await
        .0,
        401
    );
    let (s, b) = login(n.password.clone(), good.clone()).await;
    assert_eq!(s, 200);
    let token = b["token"].as_str().unwrap().to_string();
    assert_eq!(
        t.call("GET", "/api/admin/v1/me", Some(&token), None, "")
            .await
            .1["email"],
        "ops@example.com"
    );

    // 같은 인증 코드는 한 번만 (비밀번호가 맞아도 다시 쓰면 거절)
    assert_eq!(
        login(n.password.clone(), good.clone()).await.1["code"],
        "LOGIN_FAILED"
    );

    // 운영자 토큰으로 쇼핑몰 API, 쇼핑몰 토큰으로 어드민 API는 안 된다
    assert_eq!(
        t.call("GET", "/api/v1/me/orders", Some(&token), None, "")
            .await
            .0,
        401
    );
    let guest = t.st.jwt.guest(b"hash");
    assert_eq!(
        t.call("GET", "/api/admin/v1/me", Some(&guest), None, "")
            .await
            .0,
        401
    );
    assert_eq!(
        t.call("GET", "/api/admin/v1/products", None, None, "")
            .await
            .0,
        401
    );

    // 5번 틀리면 15분 잠금 (맞는 값도 거절). 위의 다시 쓴 코드가 1번째 실패
    for _ in 0..4 {
        assert_eq!(login("wrong".into(), good.clone()).await.0, 401);
    }
    assert_eq!(
        login(n.password.clone(), good.clone()).await.1["code"],
        "LOGIN_LOCKED"
    );

    // 비활성화하면 가진 토큰도 바로 막힌다
    sqlx::query("UPDATE admin_users SET active = false")
        .execute(&t.st.pool)
        .await
        .unwrap();
    assert_eq!(
        t.call("GET", "/api/admin/v1/me", Some(&token), None, "")
            .await
            .0,
        401
    );
}

#[sqlx::test(migrator = "infra::db::MIGRATOR")]
async fn product_images_and_mms_preview(pool: PgPool) {
    let t = T::new(pool).await;
    let ops = t.admin("ops@example.com", Role::Ops).await;
    let viewer = t.admin("viewer@example.com", Role::Viewer).await;

    let (s, list) = t
        .call(
            "GET",
            "/api/admin/v1/products?q=%EB%B2%A0%EC%9D%B4%EC%BB%A4%EB%A6%AC",
            Some(&viewer),
            None,
            "",
        )
        .await; // 베이커리
    assert_eq!(s, 200);
    let list = &list["items"];
    assert_eq!(list.as_array().unwrap().len(), 1);
    assert_eq!(list[0]["deliveryMode"], "mms_image");
    assert_eq!(list[0]["mmsTemplateName"], "기본 · 이미지 위");

    let uri = format!("/api/admin/v1/products/{BAKERY}/mms-image");
    assert_eq!(
        t.call(
            "POST",
            &uri,
            Some(&viewer),
            Some(Body::from(png(640, 400))),
            "image/png"
        )
        .await
        .1["code"],
        "FORBIDDEN"
    );
    let (s, up) = t
        .call(
            "POST",
            &uri,
            Some(&ops),
            Some(Body::from(png(640, 400))),
            "image/png",
        )
        .await;
    assert_eq!(s, 200, "{up}");
    assert!(up["url"]
        .as_str()
        .unwrap()
        .starts_with(&format!("/files/products/{BAKERY}/mms/")));
    assert_eq!(
        t.call(
            "POST",
            &uri,
            Some(&ops),
            Some(Body::from(vec![0u8; 3 * 1024 * 1024])),
            "image/png"
        )
        .await
        .1["code"],
        "IMAGE_TOO_LARGE"
    );
    let main = format!("/api/admin/v1/products/{BAKERY}/images?slot=main");
    assert_eq!(
        t.call(
            "POST",
            &main,
            Some(&ops),
            Some(Body::from(png(400, 400))),
            "image/png"
        )
        .await
        .1["code"],
        "IMAGE_TOO_SMALL"
    );
    assert_eq!(
        t.call(
            "POST",
            &main,
            Some(&ops),
            Some(Body::from(png(800, 600))),
            "image/png"
        )
        .await
        .0,
        200
    );
    let (_, p) = t
        .call(
            "GET",
            &format!("/api/admin/v1/products/{BAKERY}"),
            Some(&viewer),
            None,
            "",
        )
        .await;
    assert_eq!(p["mmsImageUrl"], up["url"]);
    assert!(p["imageUrl"].as_str().unwrap().contains("/main/"));

    let (s, pv) = t
        .call(
            "POST",
            &format!("/api/admin/v1/products/{BAKERY}/mms-preview"),
            Some(&viewer),
            None,
            "",
        )
        .await;
    assert_eq!(s, 200, "{pv}");
    assert!(pv["preview"]["image"]
        .as_str()
        .unwrap()
        .starts_with("data:image/jpeg;base64,"));
    assert_eq!(
        (
            pv["preview"]["width"].as_u64(),
            pv["preview"]["height"].as_u64()
        ),
        (Some(640), Some(960))
    );
    assert!(pv["smsText"]
        .as_str()
        .unwrap()
        .contains(mms_render::SAMPLE_CODE));
    assert!(pv["smsBytes"].as_u64().unwrap() <= 90);
    // 템플릿이 없는 상품
    let (s, e) = t
        .call(
            "POST",
            "/api/admin/v1/products/01940000-0000-7000-8004-000000000003/mms-preview",
            Some(&viewer),
            None,
            "",
        )
        .await;
    assert_eq!(
        (s, e["code"].as_str()),
        (422, Some("NO_PUBLISHED_TEMPLATE"))
    );

    let (n,): (i64,) = sqlx::query_as(
        "SELECT count(*) FROM admin_audit_logs WHERE action = 'product.image_upload'",
    )
    .fetch_one(&t.st.pool)
    .await
    .unwrap();
    assert_eq!(n, 2);
}

#[sqlx::test(migrator = "infra::db::MIGRATOR")]
async fn mms_template_draft_preview_test_send_publish_rollback(pool: PgPool) {
    let t = T::new(pool).await;
    let ops = t.admin("ops@example.com", Role::Ops).await;
    let sup = t.admin("super@example.com", Role::Super).await;

    let (s, d) = t
        .json(
            "POST",
            "/api/admin/v1/mms-templates",
            Some(&ops),
            json!({ "name": "카페 QR", "preset": "brand_color", "barcodeFormat": "qr" }),
        )
        .await;
    assert_eq!(s, 200, "{d}");
    let id = d["id"].as_str().unwrap().to_string();
    assert_eq!(
        (d["status"].as_str(), d["draftChanged"].as_bool()),
        (Some("draft"), Some(true))
    );
    assert_eq!(
        t.json(
            "POST",
            "/api/admin/v1/mms-templates",
            Some(&ops),
            json!({ "name": "카페 QR", "preset": "image_top", "barcodeFormat": "qr" })
        )
        .await
        .1["code"],
        "NAME_TAKEN"
    );

    // 저장 시 검사: 바코드 칸을 줄이면 422
    let mut draft = d["draft"].clone();
    for e in draft["layout"]["elements"].as_array_mut().unwrap() {
        if e["type"] == "barcode" {
            e["w"] = 60.into();
            e["h"] = 60.into();
        }
    }
    let base = format!("/api/admin/v1/mms-templates/{id}");
    let (s, e) = t
        .json("PUT", &base, Some(&ops), json!({ "draft": draft }))
        .await;
    assert_eq!((s, e["code"].as_str()), (422, Some("BARCODE_TOO_SMALL")));
    // 저장 전 초안으로 미리보기도 같은 검사
    assert_eq!(
        t.json(
            "POST",
            &format!("{base}/preview"),
            Some(&ops),
            json!({ "draft": draft })
        )
        .await
        .1["code"],
        "BARCODE_TOO_SMALL"
    );

    // 이름 바꿔 저장 → 미리보기(상품 값) → 테스트 발송
    let (s, saved) = t
        .json(
            "PUT",
            &base,
            Some(&ops),
            json!({ "name": "카페 QR v1", "draft": d["draft"] }),
        )
        .await;
    assert_eq!((s, saved["name"].as_str()), (200, Some("카페 QR v1")));
    let (s, pv) = t
        .json(
            "POST",
            &format!("{base}/preview"),
            Some(&ops),
            json!({ "productId": BAKERY }),
        )
        .await;
    assert_eq!(s, 200, "{pv}");
    assert_eq!(pv["code"], mms_render::SAMPLE_CODE);
    assert!(pv["bytes"].as_u64().unwrap() <= mms_render::MAX_JPG_BYTES as u64);
    assert_eq!(
        t.json(
            "POST",
            &format!("{base}/test-send"),
            Some(&ops),
            json!({ "phone": "123" })
        )
        .await
        .1["code"],
        "INVALID_PHONE"
    );
    let (s, sent) = t
        .json(
            "POST",
            &format!("{base}/test-send"),
            Some(&ops),
            json!({ "phone": "010-9999-8888" }),
        )
        .await;
    assert_eq!((s, sent["toMasked"].as_str()), (200, Some("010-****-8888")));
    let Msg::Mms { image_id, .. } = t.sms.last_to("01099998888").unwrap().body else {
        panic!("MMS가 아님")
    };
    assert!(t.sms.image(&image_id).is_some());

    // 게시: 관리자만, 스캔 확인 필수
    let publish = |tok: String, checked: bool| {
        let (t, url) = (&t, format!("{base}/publish"));
        async move {
            t.json("POST", &url, Some(&tok), json!({ "scanChecked": checked }))
                .await
        }
    };
    assert_eq!(publish(ops.clone(), true).await.1["code"], "FORBIDDEN");
    assert_eq!(
        publish(sup.clone(), false).await.1["code"],
        "SCAN_NOT_CHECKED"
    );
    let (s, p1) = publish(sup.clone(), true).await;
    assert_eq!(
        (
            s,
            p1["publishedVersion"].as_i64(),
            p1["draftChanged"].as_bool()
        ),
        (200, Some(1), Some(false))
    );

    // 초안 바꿔 v2 게시 → 버전 2개 → v1로 되돌리기
    let mut d2 = p1["draft"].clone();
    d2["barcodeFormat"] = "code128".into();
    let (_, s2) = t
        .json("PUT", &base, Some(&ops), json!({ "draft": d2 }))
        .await;
    assert_eq!(s2["draftChanged"], true);
    assert_eq!(publish(sup.clone(), true).await.1["publishedVersion"], 2);
    let (_, vs) = t
        .call("GET", &format!("{base}/versions"), Some(&ops), None, "")
        .await;
    assert_eq!(vs.as_array().unwrap().len(), 2);
    assert_eq!(
        (
            vs[0]["version"].as_i64(),
            vs[0]["current"].as_bool(),
            vs[0]["publishedBy"].as_str()
        ),
        (Some(2), Some(true), Some("super@example.com"))
    );
    assert_eq!(
        t.call(
            "POST",
            &format!("{base}/republish?version=1"),
            Some(&ops),
            None,
            ""
        )
        .await
        .1["code"],
        "FORBIDDEN"
    );
    let (s, back) = t
        .call(
            "POST",
            &format!("{base}/republish?version=1"),
            Some(&sup),
            None,
            "",
        )
        .await;
    assert_eq!(
        (
            s,
            back["publishedVersion"].as_i64(),
            back["draft"]["barcodeFormat"].as_str()
        ),
        (200, Some(1), Some("qr"))
    );
    assert_eq!(
        t.call(
            "POST",
            &format!("{base}/republish?version=9"),
            Some(&sup),
            None,
            ""
        )
        .await
        .0,
        404
    );

    let (_, list) = t
        .call("GET", "/api/admin/v1/mms-templates", Some(&ops), None, "")
        .await;
    assert_eq!(list.as_array().unwrap().len(), 2, "시드 1 + 새로 1");
    let (n,): (i64,) = sqlx::query_as("SELECT count(*) FROM admin_audit_logs WHERE target_id = $1")
        .bind(&id)
        .fetch_one(&t.st.pool)
        .await
        .unwrap();
    assert_eq!(n, 7, "만들기·저장 2·테스트 발송·게시 2·되돌리기");
}

const SURF: &str = "01940000-0000-7000-8004-000000000001";
const CAFE: &str = "01940000-0000-7000-8004-000000000003";
const IMAGE_TOP: &str = "01940000-0000-7000-800a-000000000001";
const PHONE: &str = "01012345678";

/// 발송 설정 (BR-25b·25c·77): 그 설정으로 테스트 발송 → 저장. 판매 중이면 테스트 필수
#[sqlx::test(migrator = "infra::db::MIGRATOR")]
async fn product_delivery_test_send_then_save(pool: PgPool) {
    let t = T::new(pool).await;
    let ops = t.admin("ops@example.com", Role::Ops).await;
    let viewer = t.admin("viewer@example.com", Role::Viewer).await;
    let test_uri = |id: &str| format!("/api/admin/v1/products/{id}/test-send");
    let put_uri = |id: &str| format!("/api/admin/v1/products/{id}/delivery");

    // 직접 계약 이용권은 링크만 (BR-25c)
    let (s, b) = t
        .json(
            "POST",
            &test_uri(SURF),
            Some(&ops),
            json!({ "phone": PHONE, "deliveryMode": "text_code" }),
        )
        .await;
    assert_eq!(
        (s, b["code"].as_str()),
        (422, Some("DELIVERY_MODE_NOT_ALLOWED"))
    );
    // 판매 중 상품은 테스트 없이 못 바꾼다
    let (s, b) = t
        .json(
            "PUT",
            &put_uri(CAFE),
            Some(&ops),
            json!({ "deliveryMode": "text_code" }),
        )
        .await;
    assert_eq!(
        (s, b["code"].as_str()),
        (422, Some("DELIVERY_TEST_REQUIRED"))
    );
    // 보기 전용은 테스트 발송 불가
    let (_, b) = t
        .json(
            "POST",
            &test_uri(CAFE),
            Some(&viewer),
            json!({ "phone": PHONE, "deliveryMode": "text_code" }),
        )
        .await;
    assert_eq!(b["code"], "FORBIDDEN");

    // 문자 방식 테스트 → 실제 쿠폰 도착 문구(M-02-text)에 샘플 쿠폰번호
    let cfg = json!({ "phone": PHONE, "deliveryMode": "text_code", "mmsUsagePlace": "  전국 로스터리 매장 " });
    let (s, sent) = t.json("POST", &test_uri(CAFE), Some(&ops), cfg).await;
    assert_eq!(s, 200, "{sent}");
    assert_eq!(sent["toMasked"], "010-****-5678");
    assert_eq!(sent["channel"], "lms");
    let text = sent["text"].as_str().unwrap();
    assert!(
        text.contains("1234-5678-9012") || text.contains("1234 5678 9012"),
        "{text}"
    );
    assert!(text.contains("사용처 전국 로스터리 매장"), "{text}");
    match t.sms.last_to(PHONE).unwrap().body {
        Msg::Lms {
            text: sent_text, ..
        } => assert_eq!(sent_text, text),
        other => panic!("LMS가 아님: {other:?}"),
    }
    let test_id = sent["testId"].as_str().unwrap().to_string();

    // 설정이 다르면 그 테스트로는 저장 못 한다
    let (s, b) = t
        .json(
            "PUT",
            &put_uri(CAFE),
            Some(&ops),
            json!({ "deliveryMode": "text_code", "mmsUsagePlace": "다른 문구", "testId": test_id }),
        )
        .await;
    assert_eq!(
        (s, b["code"].as_str()),
        (422, Some("DELIVERY_TEST_MISMATCH"))
    );
    let (s, p) = t
        .json("PUT", &put_uri(CAFE), Some(&ops),
              json!({ "deliveryMode": "text_code", "mmsUsagePlace": "전국 로스터리 매장", "testId": test_id }))
        .await;
    assert_eq!(s, 200, "{p}");
    assert_eq!(p["deliveryMode"], "text_code");
    assert_eq!(p["mmsUsagePlace"], "전국 로스터리 매장");
    assert!(p["deliveryTestedAt"].is_string());

    // 바코드 이미지: 템플릿에 상품 이미지 칸이 있으면 업체 이미지 먼저
    let mms = json!({ "phone": PHONE, "deliveryMode": "mms_image", "mmsTemplateId": IMAGE_TOP });
    let (s, b) = t
        .json("POST", &test_uri(CAFE), Some(&ops), mms.clone())
        .await;
    assert_eq!((s, b["code"].as_str()), (422, Some("MMS_IMAGE_REQUIRED")));
    let (s, _) = t
        .call(
            "POST",
            &format!("/api/admin/v1/products/{CAFE}/mms-image"),
            Some(&ops),
            Some(Body::from(png(640, 400))),
            "image/png",
        )
        .await;
    assert_eq!(s, 200);
    let (s, sent) = t.json("POST", &test_uri(CAFE), Some(&ops), mms).await;
    assert_eq!(s, 200, "{sent}");
    assert_eq!(sent["channel"], "mms");
    assert!(sent["imageBytes"].as_u64().unwrap() > 10_000);
    match t.sms.last_to(PHONE).unwrap().body {
        Msg::Mms { image_id, .. } => assert!(t.sms.image(&image_id).is_some()),
        other => panic!("MMS가 아님: {other:?}"),
    }
    let (s, p) = t
        .json("PUT", &put_uri(CAFE), Some(&ops),
              json!({ "deliveryMode": "mms_image", "mmsTemplateId": IMAGE_TOP, "testId": sent["testId"] }))
        .await;
    assert_eq!(s, 200, "{p}");
    assert_eq!(p["mmsTemplateName"], "기본 · 이미지 위");
    assert_eq!(p["mmsUsagePlace"], Value::Null);

    // 게시 전 템플릿은 고를 수 없다
    let (s, draft) = t
        .json(
            "POST",
            "/api/admin/v1/mms-templates",
            Some(&ops),
            json!({ "name": "게시 전", "preset": "image_top", "barcodeFormat": "qr" }),
        )
        .await;
    assert_eq!(s, 200, "{draft}");
    let (s, b) = t
        .json(
            "POST",
            &test_uri(CAFE),
            Some(&ops),
            json!({ "phone": PHONE, "deliveryMode": "mms_image", "mmsTemplateId": draft["id"] }),
        )
        .await;
    assert_eq!(
        (s, b["code"].as_str()),
        (422, Some("TEMPLATE_NOT_PUBLISHED"))
    );

    // 링크 방식 = 알림톡 + 대체 문자, 테스트 링크는 상품 페이지
    let (s, sent) = t
        .json(
            "POST",
            &test_uri(SURF),
            Some(&ops),
            json!({ "phone": PHONE, "deliveryMode": "link" }),
        )
        .await;
    assert_eq!(s, 200, "{sent}");
    assert_eq!(sent["channel"], "alimtalk");
    assert!(sent["fallbackText"]
        .as_str()
        .unwrap()
        .contains(&format!("/products/{SURF}")));

    // 판매 전 상품은 테스트 없이 바꿀 수 있지만 판매 시작 조건(테스트 발송)이 지워진다
    sqlx::query("UPDATE products SET status = 'draft' WHERE id = $1::uuid")
        .bind(SURF)
        .execute(&t.st.ctx.pool)
        .await
        .unwrap();
    let (s, p) = t
        .json(
            "PUT",
            &put_uri(SURF),
            Some(&ops),
            json!({ "deliveryMode": "link", "mmsDisplayName": "서핑 2시간" }),
        )
        .await;
    assert_eq!(s, 200, "{p}");
    assert_eq!(p["deliveryTestedAt"], Value::Null);
    // 같은 설정 그대로 저장하면 아무것도 안 바뀐다
    let (s, p2) = t
        .json(
            "PUT",
            &put_uri(SURF),
            Some(&ops),
            json!({ "deliveryMode": "link", "mmsDisplayName": "서핑 2시간" }),
        )
        .await;
    assert_eq!((s, &p2["deliveryTestedAt"]), (200, &Value::Null));

    let (n,): (i64,) = sqlx::query_as(
        "SELECT count(*) FROM admin_audit_logs WHERE action IN ('product.delivery_test_send','product.delivery_update')",
    )
    .fetch_one(&t.st.ctx.pool)
    .await
    .unwrap();
    assert_eq!(n, 3 + 3, "테스트 발송 3 + 저장 3");
}

/// 추가 이미지 순서·빼기, 상세 블록 (BR-77·78). 판매 중 상품은 초안 → 다른 운영자가 확인해야 고객 화면에 반영.
/// 아무도 쓰지 않게 된 파일은 저장소에서 지운다
#[sqlx::test(migrator = "infra::db::MIGRATOR")]
async fn product_gallery_and_detail_blocks(pool: PgPool) {
    let t = T::new(pool).await;
    let ops = t.admin("ops@example.com", Role::Ops).await;
    let ops2 = t.admin("ops2@example.com", Role::Ops).await;
    let viewer = t.admin("viewer@example.com", Role::Viewer).await;
    let up = |slot: &'static str| {
        let t = &t;
        let ops = ops.clone();
        async move {
            let (s, b) = t
                .call(
                    "POST",
                    &format!("/api/admin/v1/products/{SURF}/images?slot={slot}"),
                    Some(&ops),
                    Some(Body::from(png(800, 600))),
                    "image/png",
                )
                .await;
            assert_eq!(s, 200, "{b}");
            b["key"].as_str().unwrap().to_string()
        }
    };
    let get = || async {
        t.call(
            "GET",
            &format!("/api/admin/v1/products/{SURF}"),
            Some(&viewer),
            None,
            "",
        )
        .await
        .1
    };
    let shop = || async {
        t.call("GET", &format!("/api/v1/products/{SURF}"), None, None, "")
            .await
            .1
    };
    let file = |k: String| {
        let t = &t;
        async move {
            t.call("GET", &format!("/files/{k}"), None, None, "")
                .await
                .0
        }
    };
    let g1 = up("gallery").await;
    let g2 = up("gallery").await;
    let d1 = up("detail").await;
    assert!(d1.starts_with(&format!("products/{SURF}/detail/")));
    let p = get().await;
    assert_eq!(p["status"], "on_sale");
    assert_eq!(
        (p["gallery"].clone(), p["detailBlocks"].clone()),
        (json!([]), json!([])),
        "추가·상세 이미지는 상세를 저장해야 붙는다"
    );

    let uri = format!("/api/admin/v1/products/{SURF}/detail");
    let blocks = json!([
        { "type": "image", "key": d1, "alt": "강습 장면" },
        { "type": "text", "text": "**준비물**\n- 수영복\n- 수건" },
        { "type": "notice", "title": "안전", "text": "기상 악화 시 일정이 바뀌어요" },
    ]);
    let (_, b) = t
        .json(
            "PUT",
            &uri,
            Some(&viewer),
            json!({ "gallery": [g2, g1], "detailBlocks": blocks }),
        )
        .await;
    assert_eq!(b["code"], "FORBIDDEN");
    for (bad, code) in [
        (
            json!({ "gallery": [], "detailBlocks": [{ "type": "image", "key": d1, "alt": "" }] }),
            "ALT_REQUIRED",
        ),
        (
            json!({ "gallery": [], "detailBlocks": [{ "type": "text", "text": "예약 https://example.com" }] }),
            "LINK_NOT_ALLOWED",
        ),
        (
            json!({ "gallery": ["products/x/gallery/a.png"], "detailBlocks": [] }),
            "UNKNOWN_IMAGE",
        ),
        (
            json!({ "gallery": [format!("products/{SURF}/gallery/none.png")], "detailBlocks": [] }),
            "UNKNOWN_IMAGE",
        ),
        (
            json!({ "gallery": [g1, g1], "detailBlocks": [] }),
            "DUPLICATE_IMAGE",
        ),
        (
            json!({ "gallery": [], "detailBlocks": [{ "type": "image", "key": format!("products/{CAFE}/detail/x.png"), "alt": "a" }] }),
            "UNKNOWN_IMAGE",
        ),
    ] {
        let (s, b) = t.json("PUT", &uri, Some(&ops), bad).await;
        assert_eq!((s, b["code"].as_str()), (422, Some(code)), "{b}");
    }

    // 판매 중 → 초안. 고객 화면은 그대로
    let (s, p) = t
        .json(
            "PUT",
            &uri,
            Some(&ops),
            json!({ "gallery": [g2, g1], "detailBlocks": blocks }),
        )
        .await;
    assert_eq!(s, 200, "{p}");
    assert_eq!(p["gallery"], json!([]));
    let draft = &p["detailDraft"];
    assert_eq!(draft["gallery"][0]["key"], g2.as_str());
    assert_eq!(draft["detailBlocks"][0]["url"], format!("/files/{d1}"));
    assert_eq!(draft["detailBlocks"][2]["title"], "안전");
    assert_eq!(draft["savedBy"], "ops@example.com");
    let saved_at = draft["savedAt"].clone();
    assert_eq!(shop().await["detailBlocks"], json!([]));

    // 고친 사람은 확인할 수 없고, 다른 운영자도 보던 초안이 바뀌었으면 막힌다
    let review = format!("{uri}/review");
    let (s, b) = t
        .json("POST", &review, Some(&ops), json!({ "draftAt": saved_at }))
        .await;
    assert_eq!((s, b["code"].as_str()), (409, Some("SAME_ADMIN")));
    let (s, b) = t
        .json("POST", &review, Some(&ops2), json!({ "draftAt": null }))
        .await;
    assert_eq!((s, b["code"].as_str()), (409, Some("DRAFT_CHANGED")));
    let (_, b) = t
        .json(
            "POST",
            &review,
            Some(&viewer),
            json!({ "draftAt": saved_at }),
        )
        .await;
    assert_eq!(b["code"], "FORBIDDEN");

    // 반려: 사유 필수, 초안은 남는다
    let reject = format!("{uri}/reject");
    let (s, b) = t
        .json(
            "POST",
            &reject,
            Some(&ops2),
            json!({ "draftAt": saved_at, "reason": " " }),
        )
        .await;
    assert_eq!((s, b["code"].as_str()), (422, Some("REASON_REQUIRED")));
    let (s, p) = t
        .json(
            "POST",
            &reject,
            Some(&ops2),
            json!({ "draftAt": saved_at, "reason": "안전 문구를 더 크게" }),
        )
        .await;
    assert_eq!(s, 200, "{p}");
    assert_eq!(
        (
            p["detailDraft"]["rejectedReason"].as_str(),
            p["detailDraft"]["rejectedBy"].as_str()
        ),
        (Some("안전 문구를 더 크게"), Some("ops2@example.com"))
    );

    // 고쳐 다시 저장 → 반려 사유가 지워지고 새 저장 시각
    let (_, p) = t
        .json(
            "PUT",
            &uri,
            Some(&ops),
            json!({ "gallery": [g2, g1], "detailBlocks": blocks }),
        )
        .await;
    assert_eq!(p["detailDraft"]["rejectedReason"], Value::Null);
    let saved_at = p["detailDraft"]["savedAt"].clone();
    let (s, p) = t
        .json("POST", &review, Some(&ops2), json!({ "draftAt": saved_at }))
        .await;
    assert_eq!(s, 200, "{p}");
    assert_eq!(p["detailDraft"], Value::Null);
    assert_eq!(p["gallery"][0]["key"], g2.as_str());
    assert_eq!(p["detailReviewedBy"], "ops2@example.com");
    assert_eq!(p["detailEditedBy"], "ops@example.com");
    let (s, b) = t
        .json("POST", &review, Some(&ops2), json!({ "draftAt": null }))
        .await;
    assert_eq!((s, b["code"].as_str()), (409, Some("NOTHING_TO_REVIEW")));

    // 고객 상품 상세에 순서대로 나온다
    let c = shop().await;
    assert_eq!(
        c["gallery"],
        json!([format!("/files/{g2}"), format!("/files/{g1}")])
    );
    assert_eq!(c["detailBlocks"][0]["alt"], "강습 장면");
    assert_eq!(c["detailBlocks"][0]["url"], format!("/files/{d1}"));

    // 초안에서 빼도 고객 화면이 쓰는 파일은 남고, 확인해 반영할 때 지운다
    let (_, p) = t
        .json(
            "PUT",
            &uri,
            Some(&ops),
            json!({ "gallery": [g1], "detailBlocks": [blocks[1]] }),
        )
        .await;
    assert_eq!(file(g2.clone()).await, 200);
    let (s, _) = t
        .json(
            "POST",
            &review,
            Some(&ops2),
            json!({ "draftAt": p["detailDraft"]["savedAt"] }),
        )
        .await;
    assert_eq!(s, 200);
    for gone in [&g2, &d1] {
        assert_eq!(file(gone.clone()).await, 404, "{gone}");
    }
    assert_eq!(file(g1.clone()).await, 200);
    // 지운 상세 이미지는 다시 붙일 수 없다
    let (s, b) = t
        .json("PUT", &uri, Some(&ops), json!({ "gallery": [g1], "detailBlocks": [{ "type": "image", "key": d1, "alt": "a" }] }))
        .await;
    assert_eq!((s, b["code"].as_str()), (422, Some("UNKNOWN_IMAGE")));

    // 초안 버리기: 초안에만 있던 파일은 지우고 고객 화면은 그대로
    let d2 = up("detail").await;
    let (_, p) = t
        .json("PUT", &uri, Some(&ops), json!({ "gallery": [g1], "detailBlocks": [{ "type": "image", "key": d2, "alt": "새 사진" }] }))
        .await;
    assert!(p["detailDraft"].is_object());
    let (s, p) = t
        .call("DELETE", &format!("{uri}/draft"), Some(&ops), None, "")
        .await;
    assert_eq!(s, 200, "{p}");
    assert_eq!(p["detailDraft"], Value::Null);
    assert_eq!(file(d2).await, 404);
    assert_eq!(file(g1.clone()).await, 200);
    let (s, b) = t
        .call("DELETE", &format!("{uri}/draft"), Some(&ops), None, "")
        .await;
    assert_eq!((s, b["code"].as_str()), (409, Some("NO_DRAFT")));

    // 고객 화면과 같게 저장하면 초안이 생기지 않는다
    let (_, p) = t
        .json(
            "PUT",
            &uri,
            Some(&ops),
            json!({ "gallery": [g1], "detailBlocks": [blocks[1]] }),
        )
        .await;
    assert_eq!(p["detailDraft"], Value::Null);

    // 판매 전 상품: 바로 반영되고 검수 표시가 지워진다 → 다른 운영자가 확인
    sqlx::query("UPDATE products SET status = 'paused' WHERE id = $1::uuid")
        .bind(SURF)
        .execute(&t.st.ctx.pool)
        .await
        .unwrap();
    let (_, p) = t
        .json(
            "PUT",
            &uri,
            Some(&ops),
            json!({ "gallery": [], "detailBlocks": [blocks[1]] }),
        )
        .await;
    assert_eq!(
        (
            p["detailDraft"].clone(),
            p["gallery"].clone(),
            p["detailReviewedAt"].clone()
        ),
        (Value::Null, json!([]), Value::Null)
    );
    assert_eq!(file(g1).await, 404);
    let (s, b) = t.json("POST", &review, Some(&ops), json!({})).await;
    assert_eq!((s, b["code"].as_str()), (409, Some("SAME_ADMIN")));
    let (s, p) = t.json("POST", &review, Some(&ops2), json!({})).await;
    assert_eq!(s, 200, "{p}");
    assert!(p["detailReviewedAt"].is_string());

    let (n,): (i64,) = sqlx::query_as(
        "SELECT count(*) FROM admin_audit_logs WHERE action IN ('product.detail_review','product.detail_reject','product.detail_discard')",
    )
    .fetch_one(&t.st.ctx.pool)
    .await
    .unwrap();
    assert_eq!(n, 3 + 1 + 1);
}

/// 저장하지 않고 떠난 추가·상세 이미지: 24시간 지나도 상품 어디에도 없으면 지운다. 초안·고객 화면에 있으면 남긴다
#[sqlx::test(migrator = "infra::db::MIGRATOR")]
async fn unattached_uploads_are_swept(pool: PgPool) {
    use infra::process::media::{sweep_unattached, UNATTACHED_TTL_HOURS};
    let t = T::new(pool).await;
    let ops = t.admin("ops@example.com", Role::Ops).await;
    let mut keys = Vec::new();
    for slot in ["gallery", "detail", "detail", "gallery"] {
        let (s, b) = t
            .call(
                "POST",
                &format!("/api/admin/v1/products/{SURF}/images?slot={slot}"),
                Some(&ops),
                Some(Body::from(png(800, 600))),
                "image/png",
            )
            .await;
        assert_eq!(s, 200, "{b}");
        keys.push(b["key"].as_str().unwrap().to_string());
    }
    let [g_used, d_used, d_orphan, g_new] = keys.as_slice() else {
        unreachable!()
    };
    // 판매 중 → 초안에 붙는다
    let (s, _) = t
        .json(
            "PUT",
            &format!("/api/admin/v1/products/{SURF}/detail"),
            Some(&ops),
            json!({ "gallery": [g_used], "detailBlocks": [{ "type": "image", "key": d_used, "alt": "a" }] }),
        )
        .await;
    assert_eq!(s, 200);
    let ctx = &t.st.ctx;
    assert_eq!(
        sweep_unattached(ctx, UNATTACHED_TTL_HOURS).await.unwrap(),
        0,
        "24시간 전엔 그대로"
    );
    // g_new 만 최근, 나머지는 하루 넘게 지났다고 치자
    sqlx::query(
        "UPDATE product_uploads SET created_at = now() - interval '25 hours' WHERE key <> $1",
    )
    .bind(g_new)
    .execute(&ctx.pool)
    .await
    .unwrap();
    assert_eq!(
        sweep_unattached(ctx, UNATTACHED_TTL_HOURS).await.unwrap(),
        1
    );
    let status = |k: &String| {
        let k = k.clone();
        let t = &t;
        async move {
            t.call("GET", &format!("/files/{k}"), None, None, "")
                .await
                .0
        }
    };
    assert_eq!(status(d_orphan).await, 404);
    for k in [g_used, d_used, g_new] {
        assert_eq!(status(k).await, 200, "{k}");
    }
    let (left,): (Vec<String>,) =
        sqlx::query_as("SELECT COALESCE(array_agg(key), '{}') FROM product_uploads")
            .fetch_one(&ctx.pool)
            .await
            .unwrap();
    assert_eq!(left, vec![g_new.clone()], "확인한 기록은 지운다");
}

/// 금칙어 등록·삭제와 적용 (BR-30·78): 상세 블록, 발송 문구, 템플릿 고정 문구
#[sqlx::test(migrator = "infra::db::MIGRATOR")]
async fn banned_words_register_and_apply(pool: PgPool) {
    let t = T::new(pool).await;
    let ops = t.admin("ops@example.com", Role::Ops).await;
    let viewer = t.admin("viewer@example.com", Role::Viewer).await;
    let uri = "/api/admin/v1/banned-words";

    let (_, b) = t
        .json("POST", uri, Some(&viewer), json!({ "word": "최저가 보장" }))
        .await;
    assert_eq!(b["code"], "FORBIDDEN");
    let (s, w) = t
        .json(
            "POST",
            uri,
            Some(&ops),
            json!({ "word": " 최저가 보장 ", "note": "표시광고법" }),
        )
        .await;
    assert_eq!(s, 200, "{w}");
    assert_eq!(w["word"], "최저가 보장");
    assert_eq!(w["createdBy"], "ops@example.com");
    let (s, b) = t
        .json("POST", uri, Some(&ops), json!({ "word": "최저가-보장!" }))
        .await;
    assert_eq!((s, b["code"].as_str()), (409, Some("BANNED_WORD_EXISTS")));
    let (s, b) = t
        .json("POST", uri, Some(&ops), json!({ "word": "a!" }))
        .await;
    assert_eq!((s, b["code"].as_str()), (422, Some("BANNED_WORD_LENGTH")));
    let (s, list) = t.call("GET", uri, Some(&viewer), None, "").await;
    assert_eq!((s, list.as_array().unwrap().len()), (200, 1));
    let (_, c) = t
        .json(
            "POST",
            &format!("{uri}/check"),
            Some(&viewer),
            json!({ "text": "전국 최저가  보장해요" }),
        )
        .await;
    assert_eq!(c["matched"], "최저가 보장");

    // 상세 블록
    let (s, b) = t
        .json("PUT", &format!("/api/admin/v1/products/{SURF}/detail"), Some(&ops),
              json!({ "gallery": [], "detailBlocks": [{ "type": "notice", "title": "최저가보장", "text": "안내" }] }))
        .await;
    assert_eq!((s, b["code"].as_str()), (422, Some("BANNED_WORD")), "{b}");
    assert!(b["detail"].as_str().unwrap().contains("최저가 보장"));
    // 발송 문구 (테스트 발송 전에 막힌다)
    let (s, b) = t
        .json("POST", &format!("/api/admin/v1/products/{CAFE}/test-send"), Some(&ops),
              json!({ "phone": PHONE, "deliveryMode": "text_code", "mmsDisplayName": "최저가 보장 커피" }))
        .await;
    assert_eq!((s, b["code"].as_str()), (422, Some("BANNED_WORD")));
    assert!(t.sms.sent().is_empty());
    // 템플릿 고정 문구는 걸리고, 값 넣기 자리는 검사하지 않는다
    let (_, tpl) = t
        .json(
            "GET",
            &format!("/api/admin/v1/mms-templates/{IMAGE_TOP}"),
            Some(&ops),
            Value::Null,
        )
        .await;
    let mut draft = tpl["draft"].clone();
    let els = draft["layout"]["elements"].as_array_mut().unwrap();
    let i = els.iter().position(|e| e["type"] == "text").unwrap();
    els[i]["value"] = json!("{brand} 최저가 보장");
    let (s, b) = t
        .json(
            "PUT",
            &format!("/api/admin/v1/mms-templates/{IMAGE_TOP}"),
            Some(&ops),
            json!({ "draft": draft }),
        )
        .await;
    assert_eq!((s, b["code"].as_str()), (422, Some("BANNED_WORD")), "{b}");
    draft["layout"]["elements"][i]["value"] = json!("{brand} 오늘의 빵");
    let (s, b) = t
        .json(
            "PUT",
            &format!("/api/admin/v1/mms-templates/{IMAGE_TOP}"),
            Some(&ops),
            json!({ "draft": draft }),
        )
        .await;
    assert_eq!(s, 200, "{b}");

    // 지우면 바로 풀린다
    let (s, _) = t
        .call(
            "DELETE",
            &format!("{uri}/{}", w["id"].as_str().unwrap()),
            Some(&ops),
            None,
            "",
        )
        .await;
    assert_eq!(s, 204);
    let (s, b) = t
        .json("PUT", &format!("/api/admin/v1/products/{SURF}/detail"), Some(&ops),
              json!({ "gallery": [], "detailBlocks": [{ "type": "notice", "title": "최저가보장", "text": "안내" }] }))
        .await;
    assert_eq!(s, 200, "{b}");
    let (n,): (i64,) =
        sqlx::query_as("SELECT count(*) FROM admin_audit_logs WHERE action LIKE 'banned_word.%'")
            .fetch_one(&t.st.ctx.pool)
            .await
            .unwrap();
    assert_eq!(n, 2);
}

#[sqlx::test(migrator = "infra::db::MIGRATOR")]
async fn expiry_notice_settings_toggle_and_run(pool: PgPool) {
    let t = T::new(pool).await;
    let ops = t.admin("ops@example.com", Role::Ops).await;
    let viewer = t.admin("viewer@example.com", Role::Viewer).await;
    let uri = "/api/admin/v1/settings/expiry-notice";

    let (s, o) = t.call("GET", uri, Some(&viewer), None, "").await;
    assert_eq!(s, 200, "{o}");
    assert_eq!(o["settings"]["enabled"], true);
    assert_eq!(o["settings"]["rounds"]["d7"], true);
    assert!(o["updatedBy"].is_null());

    let off = json!({ "enabled": false, "recipient": true, "buyer": false,
                      "rounds": { "d30": false, "d7": true, "d1": true } });
    let (s, b) = t.json("PUT", uri, Some(&viewer), off.clone()).await;
    assert_eq!((s, b["code"].as_str()), (403, Some("FORBIDDEN")));
    let (s, b) = t
        .json("POST", &format!("{uri}/run"), Some(&viewer), Value::Null)
        .await;
    assert_eq!((s, b["code"].as_str()), (403, Some("FORBIDDEN")));

    let (s, o) = t.json("PUT", uri, Some(&ops), off.clone()).await;
    assert_eq!(s, 200, "{o}");
    assert_eq!(o["settings"], off);
    assert_eq!(o["updatedBy"], "ops@example.com");
    assert_eq!(o["dueNow"], json!({ "recipient": 0, "buyer": 0 }));
    let (s, b) = t
        .json("PUT", uri, Some(&ops), json!({ "enabled": true }))
        .await;
    assert_eq!(s, 422, "형식이 틀리면 거절: {b}");

    let (s, r) = t
        .json("POST", &format!("{uri}/run"), Some(&ops), Value::Null)
        .await;
    assert_eq!(s, 200, "{r}");
    assert_eq!(r["enabled"], false);
    let (_, o) = t.call("GET", uri, Some(&viewer), None, "").await;
    assert_eq!(o["lastRun"]["trigger"], "admin");

    let (actions,): (Vec<String>,) = sqlx::query_as(
        "SELECT array_agg(action ORDER BY created_at) FROM admin_audit_logs WHERE target_type = 'app_settings'",
    )
    .fetch_one(&t.st.ctx.pool)
    .await
    .unwrap();
    assert_eq!(
        actions,
        vec!["settings.expiry_notice", "settings.expiry_notice_run"]
    );
}

#[sqlx::test(migrator = "infra::db::MIGRATOR")]
async fn merchant_refund_routes_and_roles(pool: PgPool) {
    let t = T::new(pool).await;
    let viewer = t.admin("viewer@example.com", Role::Viewer).await;
    let ops = t.admin("ops@example.com", Role::Ops).await;
    let (s, list) = t
        .call(
            "GET",
            "/api/admin/v1/merchants?q=%EC%84%9C%ED%95%91",
            Some(&viewer),
            None,
            "",
        )
        .await;
    assert_eq!(s, 200, "{list}");
    assert_eq!(list["items"].as_array().unwrap().len(), 1);
    let id = list["items"][0]["id"].as_str().unwrap().to_string();
    let uri = format!("/api/admin/v1/merchants/{id}/refund-all");
    let (s, p) = t.call("GET", &uri, Some(&viewer), None, "").await;
    assert_eq!(s, 200, "{p}");
    assert_eq!(
        (p["couponCount"].as_i64(), p["merchant"]["status"].as_str()),
        (Some(0), Some("active"))
    );
    let body = json!({ "reason": "폐업 확인", "expectedCount": 0 });
    let (s, b) = t.json("POST", &uri, Some(&viewer), body.clone()).await;
    assert_eq!((s, b["code"].as_str()), (403, Some("FORBIDDEN")));
    let (s, b) = t.json("POST", &uri, Some(&ops), body).await;
    assert_eq!((s, b["code"].as_str()), (409, Some("NOTHING_TO_REFUND")));
    let (s, _) = t
        .call(
            "GET",
            "/api/admin/v1/merchants/01940000-0000-7000-8003-0000000000ff/refund-all",
            Some(&viewer),
            None,
            "",
        )
        .await;
    assert_eq!(s, 404);

    // 벤더 단위
    let (s, vs) = t
        .call("GET", "/api/admin/v1/vendors", Some(&viewer), None, "")
        .await;
    assert_eq!(s, 200, "{vs}");
    let vid = vs[0]["id"].as_str().unwrap().to_string();
    let vuri = format!("/api/admin/v1/vendors/{vid}/refund-all");
    let (s, p) = t.call("GET", &vuri, Some(&viewer), None, "").await;
    assert_eq!(
        (s, p["vendor"]["active"].as_bool()),
        (200, Some(true)),
        "{p}"
    );
    let (s, b) = t
        .json(
            "POST",
            &vuri,
            Some(&ops),
            json!({ "reason": "벤더 도산", "expectedCount": 0, "skipVendorCancel": true }),
        )
        .await;
    assert_eq!(
        (s, b["code"].as_str()),
        (403, Some("FORBIDDEN")),
        "PIN 취소 생략은 재무만"
    );
    let (s, b) = t
        .json(
            "POST",
            &vuri,
            Some(&ops),
            json!({ "reason": "벤더 도산", "expectedCount": 0 }),
        )
        .await;
    assert_eq!((s, b["code"].as_str()), (409, Some("NOTHING_TO_REFUND")));
}

#[sqlx::test(migrator = "infra::db::MIGRATOR")]
async fn settlement_routes_csv_and_roles(pool: PgPool) {
    let t = T::new(pool).await;
    let viewer = t.admin("viewer@example.com", Role::Viewer).await;
    let fin = t.admin("fin@example.com", Role::Finance).await;
    let cs = t.admin("cs@example.com", Role::Cs).await;
    let (s, _) = t
        .call("GET", "/api/admin/v1/settlements", Some(&cs), None, "")
        .await;
    assert_eq!(s, 403, "상담은 정산을 보지 않는다");
    let (s, list) = t
        .call(
            "GET",
            "/api/admin/v1/settlements?month=2026-11",
            Some(&viewer),
            None,
            "",
        )
        .await;
    assert_eq!(
        (
            s,
            list["items"].as_array().map(|a| a.len()),
            list["payoutAmount"].as_i64()
        ),
        (200, Some(0), Some(0))
    );
    let (s, b) = t
        .json(
            "POST",
            "/api/admin/v1/settlements/generate?month=2026-11",
            Some(&viewer),
            Value::Null,
        )
        .await;
    assert_eq!((s, b["code"].as_str()), (403, Some("FORBIDDEN")));
    let (s, b) = t
        .json(
            "POST",
            "/api/admin/v1/settlements/generate?month=2999-01",
            Some(&fin),
            Value::Null,
        )
        .await;
    assert_eq!((s, b["code"].as_str()), (422, Some("MONTH_NOT_CLOSED")));
    let (s, b) = t
        .json(
            "POST",
            "/api/admin/v1/settlements/generate?month=2020-01",
            Some(&fin),
            Value::Null,
        )
        .await;
    assert_eq!((s, b["created"].as_i64()), (200, Some(0)), "{b}");

    // 이체 목록 CSV: 재무만, BOM·첨부 파일 이름
    let (s, _) = t
        .call(
            "GET",
            "/api/admin/v1/settlements/transfers.csv?month=2020-01",
            Some(&viewer),
            None,
            "",
        )
        .await;
    assert_eq!(s, 403);
    let res = api::router(t.st.clone(), &api::Config::default())
        .oneshot(
            Request::builder()
                .uri("/api/admin/v1/settlements/transfers.csv?month=2020-01")
                .header("authorization", format!("Bearer {fin}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status().as_u16(), 200);
    assert_eq!(res.headers()["content-type"], "text/csv; charset=utf-8");
    assert!(res.headers()["content-disposition"]
        .to_str()
        .unwrap()
        .contains("settlement-transfers-2020-01.csv"));
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    let body = String::from_utf8(bytes.to_vec()).unwrap();
    assert!(
        body.starts_with('\u{feff}') && body.contains("가맹점,사업자번호,은행,계좌번호"),
        "{body}"
    );

    // 정산 계좌: 조회는 viewer, 등록은 재무
    let m = "01940000-0000-7000-8003-000000000001";
    let (s, v) = t
        .call(
            "GET",
            &format!("/api/admin/v1/merchants/{m}/settle-account"),
            Some(&viewer),
            None,
            "",
        )
        .await;
    assert_eq!((s, v.is_null()), (200, true));
    let body =
        json!({ "bankCode": "088", "account": "100-200-300400", "holder": "속초 서핑 스쿨" });
    let (s, _) = t
        .json(
            "PUT",
            &format!("/api/admin/v1/merchants/{m}/settle-account"),
            Some(&viewer),
            body.clone(),
        )
        .await;
    assert_eq!(s, 403);
    let (s, v) = t
        .json(
            "PUT",
            &format!("/api/admin/v1/merchants/{m}/settle-account"),
            Some(&fin),
            body,
        )
        .await;
    assert_eq!(
        (s, v["accountMasked"].as_str()),
        (200, Some("********0400")),
        "{v}"
    );
}

/// 로그아웃은 서버 세션을 끊는다: 그 토큰은 바로 막히고, 모든 기기 로그아웃은 다른 세션까지. 유휴 60분이면 끊긴다
#[sqlx::test(migrator = "infra::db::MIGRATOR")]
async fn admin_logout_all_and_idle_timeout(pool: PgPool) {
    let t = T::new(pool).await;
    let a = t.admin("ops@example.com", Role::Ops).await;
    let id = {
        let (_, me) = t.call("GET", "/api/admin/v1/me", Some(&a), None, "").await;
        uuid::Uuid::parse_str(me["id"].as_str().unwrap()).unwrap()
    };
    let b = t.st.jwt.admin_token(&t.st.ctx, id).await.unwrap();
    let me = |tok: String| {
        let t = &t;
        async move {
            t.call("GET", "/api/admin/v1/me", Some(&tok), None, "")
                .await
                .0
        }
    };
    assert_eq!((me(a.clone()).await, me(b.clone()).await), (200, 200));

    // 이 기기만 로그아웃: a는 막히고 b는 그대로. 두 번 로그아웃해도 401
    let (s, r) = t
        .call("POST", "/api/admin/v1/auth/logout", Some(&a), None, "")
        .await;
    assert_eq!((s, r["revoked"].as_i64()), (200, Some(1)), "{r}");
    assert_eq!(me(a.clone()).await, 401);
    assert_eq!(me(b.clone()).await, 200);
    assert_eq!(
        t.call("POST", "/api/admin/v1/auth/logout", Some(&a), None, "")
            .await
            .0,
        401
    );

    // 모든 기기 로그아웃
    let c = t.st.jwt.admin_token(&t.st.ctx, id).await.unwrap();
    let (s, r) = t
        .call(
            "POST",
            "/api/admin/v1/auth/logout?all=true",
            Some(&c),
            None,
            "",
        )
        .await;
    assert_eq!((s, r["revoked"].as_i64()), (200, Some(2)), "{r}");
    assert_eq!((me(b.clone()).await, me(c.clone()).await), (401, 401));

    // 유휴 60분: 마지막 사용이 61분 전이면 끊긴다
    let d = t.st.jwt.admin_token(&t.st.ctx, id).await.unwrap();
    assert_eq!(me(d.clone()).await, 200);
    sqlx::query("UPDATE admin_sessions SET last_seen_at = now() - interval '61 minutes' WHERE revoked_at IS NULL")
        .execute(&t.st.pool)
        .await
        .unwrap();
    assert_eq!(me(d.clone()).await, 401);

    // 세션 없는 예전 형식 토큰, 남의 세션 ID를 붙인 토큰은 받지 않는다
    let e = t.st.jwt.admin_token(&t.st.ctx, id).await.unwrap();
    let claims = t.st.jwt.verify(&e).unwrap();
    let other = create_admin(&t.st.ctx, "cs@example.com", Role::Cs)
        .await
        .unwrap()
        .user
        .id;
    let sid = uuid::Uuid::parse_str(claims.sid.as_deref().unwrap()).unwrap();
    assert_eq!(me(t.st.jwt.admin(other, sid)).await, 401);
    let no_sid = api::auth::Claims {
        sid: None,
        ..claims
    };
    let legacy = jsonwebtoken::encode(
        &jsonwebtoken::Header::new(jsonwebtoken::Algorithm::HS256),
        &no_sid,
        &jsonwebtoken::EncodingKey::from_secret(b"test-secret-test-secret-test-secret"),
    )
    .unwrap();
    assert_eq!(me(legacy).await, 401);
    assert_eq!(me(e).await, 200);

    let (logs,): (i64,) = sqlx::query_as(
        "SELECT count(*) FROM admin_audit_logs WHERE action IN ('logout', 'logout_all')",
    )
    .fetch_one(&t.st.pool)
    .await
    .unwrap();
    assert_eq!(logs, 2);
}

/// 어드민 목록 쪽 나누기: `page`·`size`(100까지), `total`은 조건 전체
#[sqlx::test(migrator = "infra::db::MIGRATOR")]
async fn admin_lists_are_paged(pool: PgPool) {
    let t = T::new(pool).await;
    let viewer = t.admin("viewer@example.com", Role::Viewer).await;
    let (n,): (i64,) = sqlx::query_as("SELECT count(*) FROM products")
        .fetch_one(&t.st.ctx.pool)
        .await
        .unwrap();
    assert!(n >= 3);
    let get = |q: &'static str| {
        let t = &t;
        let v = viewer.clone();
        async move {
            let (s, b) = t
                .call(
                    "GET",
                    &format!("/api/admin/v1/products{q}"),
                    Some(&v),
                    None,
                    "",
                )
                .await;
            assert_eq!(s, 200, "{b}");
            b
        }
    };
    let p1 = get("?size=2").await;
    assert_eq!(
        (
            p1["page"].as_i64(),
            p1["size"].as_i64(),
            p1["total"].as_i64(),
            p1["items"].as_array().unwrap().len()
        ),
        (Some(1), Some(2), Some(n), 2)
    );
    let p2 = get("?size=2&page=2").await;
    assert_ne!(p2["items"][0]["id"], p1["items"][0]["id"]);
    assert_ne!(p2["items"][0]["id"], p1["items"][1]["id"]);
    let all = get("?size=500&page=0").await;
    assert_eq!(
        (all["size"].as_i64(), all["page"].as_i64()),
        (Some(100), Some(1))
    );
    assert_eq!(all["items"].as_array().unwrap().len() as i64, n.min(100));
    let past = get("?size=2&page=999").await;
    assert_eq!(past["items"], json!([]));
    let (s, _) = t
        .call(
            "GET",
            "/api/admin/v1/products?page=-1",
            Some(&viewer),
            None,
            "",
        )
        .await;
    assert_eq!(s, 400, "음수 쪽은 거절");
}

/// 운영 기준 데이터: 코드가 보내는 템플릿 목록·검사·법무 승인 기록·이력, 약관 새 판 등록(저장소·sha256)
#[sqlx::test(migrator = "infra::db::MIGRATOR")]
async fn message_templates_and_terms_admin(pool: PgPool) {
    let t = T::new(pool).await;
    let ops = t.admin("ops@example.com", Role::Ops).await;
    let cs = t.admin("cs@example.com", Role::Cs).await;
    let get = |tok: String, uri: &'static str| {
        let t = &t;
        async move { t.call("GET", uri, Some(&tok), None, "").await }
    };

    // 개발 시드는 카탈로그 전부를 덮고, 모두 검사를 통과한다 (변수 목록이 코드와 맞는지)
    let (s, list) = get(ops.clone(), "/api/admin/v1/message-templates").await;
    assert_eq!(s, 200, "{list}");
    let items = list.as_array().unwrap();
    assert_eq!(items.len(), infra::process::reference_data::CATALOG.len());
    for it in items {
        assert_eq!(it["missing"], false, "{}", it["code"]);
        let (s, b) = t
            .json(
                "POST",
                &format!("/api/admin/v1/message-templates/{}/preview", it["code"].as_str().unwrap()),
                Some(&ops),
                json!({ "channel": it["channel"], "kakaoTemplateId": "TPL-TEST", "body": it["body"], "fallbackBody": it["fallbackBody"] }),
            )
            .await;
        assert_eq!(s, 200, "{} {b}", it["code"]);
    }

    let uri = "/api/admin/v1/message-templates/M-12";
    let body = json!({ "channel": "sms", "body": "[{service}] {item} 예약이 확정됐어요. 예약번호 {booking_no}", "legalNote": "" });
    let (s, b) = t.json("PUT", uri, Some(&ops), body.clone()).await;
    assert_eq!((s, b["code"].as_str()), (422, Some("LEGAL_NOTE_REQUIRED")));
    let (s, b) = t
        .json(
            "PUT",
            uri,
            Some(&ops),
            json!({ "channel": "sms", "body": "{code_fmt}", "legalNote": "법무 검토 #1" }),
        )
        .await;
    assert_eq!((s, b["code"].as_str()), (422, Some("UNKNOWN_VAR")));
    let (s, b) = t
        .json(
            "PUT",
            uri,
            Some(&ops),
            json!({ "channel": "alimtalk", "body": "{item}", "legalNote": "법무 검토 #1" }),
        )
        .await;
    assert_eq!(
        (s, b["code"].as_str()),
        (422, Some("KAKAO_TEMPLATE_REQUIRED"))
    );
    let mut ok = body.clone();
    ok["legalNote"] = json!("법무팀 2027-01-05 검토 #12");
    let (s, _) = t.json("PUT", uri, Some(&cs), ok.clone()).await;
    assert_eq!(s, 403);
    let (s, b) = t.json("PUT", uri, Some(&ops), ok).await;
    assert_eq!(s, 200, "{b}");
    assert_eq!(b["version"], 2);
    assert_eq!(b["versions"][0]["legalNote"], "법무팀 2027-01-05 검토 #12");
    assert_eq!(b["versions"][0]["changedBy"], "ops@example.com");
    let (s, _) = t
        .call(
            "GET",
            "/api/admin/v1/message-templates/M-99",
            Some(&ops),
            None,
            "",
        )
        .await;
    assert_eq!(s, 404);

    // 약관: 지난 시행 시각 422 → 등록(저장소 원문 sha256 일치) → 같은 판 409
    let future = (chrono::Utc::now() + chrono::Duration::days(7)).to_rfc3339();
    let term = |eff: &str| json!({ "kind": "service", "version": "2027.01", "required": true, "effectiveAt": eff, "bodyHtml": "<h1>서비스 이용약관</h1><p>제1조 목적 …</p>" });
    let (s, b) = t
        .json(
            "POST",
            "/api/admin/v1/terms",
            Some(&ops),
            term("2020-01-01T00:00:00Z"),
        )
        .await;
    assert_eq!((s, b["code"].as_str()), (422, Some("INVALID_EFFECTIVE_AT")));
    let (s, b) = t
        .json("POST", "/api/admin/v1/terms", Some(&ops), term(&future))
        .await;
    assert_eq!(s, 200, "{b}");
    assert_eq!(b["current"], false, "시행 전");
    let url = b["bodyUrl"].as_str().unwrap();
    let key = url
        .split_once("terms/")
        .map(|(_, k)| format!("terms/{k}"))
        .unwrap();
    let stored = t.st.ctx.ext.storage.get(&key).await.unwrap().unwrap();
    use sha2::Digest;
    assert_eq!(
        hex::encode(sha2::Sha256::digest(&stored)),
        b["bodySha256"].as_str().unwrap()
    );
    let (s, b) = t
        .json("POST", "/api/admin/v1/terms", Some(&ops), term(&future))
        .await;
    assert_eq!((s, b["code"].as_str()), (409, Some("VERSION_EXISTS")));
    let (s, list) = get(cs.clone(), "/api/admin/v1/terms").await;
    assert_eq!(s, 200);
    assert!(list
        .as_array()
        .unwrap()
        .iter()
        .any(|x| x["version"] == "2027.01"));
}

#[sqlx::test(migrator = "infra::db::MIGRATOR")]
async fn launch_check_lists_mock_and_local_setup(pool: PgPool) {
    let t = T::new(pool.clone()).await;
    let ops = t.admin("ops@example.com", Role::Ops).await;
    let cs = t.admin("cs@example.com", Role::Cs).await;
    let uri = "/api/admin/v1/launch-check";
    let (s, _) = t.call("GET", uri, Some(&cs), None, "").await;
    assert_eq!(s, 403);
    let (s, b) = t.call("GET", uri, Some(&ops), None, "").await;
    assert_eq!(s, 200, "{b}");
    let level = |key: &str| {
        b["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|i| i["key"] == key)
            .unwrap_or_else(|| panic!("{key} 없음: {b}"))["level"]
            .as_str()
            .unwrap()
            .to_string()
    };
    // 테스트는 가짜 연동 + 메모리 저장소 → 운영 불가
    assert_eq!(b["ready"], false);
    assert_eq!(level("payments"), "fail");
    assert_eq!(level("storage"), "fail");
    assert_eq!(level("templates"), "ok");

    // 템플릿을 지우면 빠진 코드가 보인다
    sqlx::query("DELETE FROM message_templates WHERE code = 'M-12'")
        .execute(&pool)
        .await
        .unwrap();
    let (_, b) = t.call("GET", uri, Some(&ops), None, "").await;
    let tpl = b["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["key"] == "templates")
        .unwrap()
        .clone();
    assert_eq!(tpl["level"], "fail");
    assert!(tpl["detail"].as_str().unwrap().contains("M-12"), "{tpl}");
}

/// 운영 지표(Prometheus): 토큰이 있어야 열리고, 없으면 없는 주소처럼 404
#[sqlx::test(migrator = "infra::db::MIGRATOR")]
async fn internal_metrics_require_token(pool: PgPool) {
    let t = T::new(pool.clone()).await;
    let token = "m".repeat(40);
    let get = |cfg: Config, auth: Option<String>| {
        let st = t.st.clone();
        async move {
            let mut req = Request::builder().uri("/internal/metrics");
            if let Some(a) = auth {
                req = req.header("authorization", a);
            }
            let res = router(st, &cfg)
                .oneshot(req.body(Body::empty()).unwrap())
                .await
                .unwrap();
            let s = res.status().as_u16();
            let b = res.into_body().collect().await.unwrap().to_bytes();
            (s, String::from_utf8_lossy(&b).to_string())
        }
    };
    let on = Config {
        metrics_token: Some(token.clone()),
        ..Default::default()
    };
    assert_eq!(
        get(Config::default(), Some(format!("Bearer {token}")))
            .await
            .0,
        404
    );
    assert_eq!(get(on.clone(), None).await.0, 404);
    assert_eq!(get(on.clone(), Some("Bearer wrong".into())).await.0, 404);
    sqlx::query("INSERT INTO outbox (topic, aggregate_id, payload, status, max_attempts) VALUES ('t', gen_random_uuid(), '{}', 'dead', 1)")
        .execute(&pool)
        .await
        .unwrap();
    let (s, body) = get(on, Some(format!("Bearer {token}"))).await;
    assert_eq!(s, 200, "{body}");
    assert!(
        body.contains("booking_outbox_jobs{status=\"dead\"} 1"),
        "{body}"
    );
    assert!(body.contains("booking_outbox_ready_lag_seconds"), "{body}");
    assert!(
        body.contains("booking_notifications_last_hour{status=\"failed\"}"),
        "{body}"
    );
    assert!(body.contains("booking_refunds_overdue 0"), "{body}");
}

/// 보존 기간 정리 (04-data-model §4): 기간 지난 것만 지우고 dead 작업·최근 행은 남긴다
#[sqlx::test(migrator = "infra::db::MIGRATOR")]
async fn housekeeping_deletes_only_expired_rows(pool: PgPool) {
    let q = |sql: &'static str| {
        let pool = pool.clone();
        async move {
            sqlx::query(sql).execute(&pool).await.unwrap();
        }
    };
    q(
        "INSERT INTO outbox (topic, aggregate_id, payload, status, max_attempts, done_at) VALUES
        ('old', gen_random_uuid(), '{}', 'done', 1, now() - interval '15 days'),
        ('new', gen_random_uuid(), '{}', 'done', 1, now() - interval '1 day'),
        ('dead', gen_random_uuid(), '{}', 'dead', 1, NULL)",
    )
    .await;
    q("INSERT INTO phone_verifications (id, phone_hash, purpose, code_hash, expires_at, created_at) VALUES
        (gen_random_uuid(), '\\x01', 'purchase', '\\x02', now() - interval '2 days', now() - interval '2 days'),
        (gen_random_uuid(), '\\x01', 'purchase', '\\x02', now(), now() - interval '1 hour')").await;
    q(
        "INSERT INTO idempotency_keys (scope, principal, key, request_hash, expires_at) VALUES
        ('s', 'p', 'old', '\\x00', now() - interval '1 minute'),
        ('s', 'p', 'new', '\\x00', now() + interval '1 day')",
    )
    .await;
    let r = infra::process::housekeeping::run(&pool).await.unwrap();
    assert_eq!(
        (r.outbox_done, r.phone_verifications, r.idempotency_keys),
        (1, 1, 1),
        "{r:?}"
    );
    let left: Vec<String> = sqlx::query_scalar("SELECT topic FROM outbox ORDER BY topic")
        .fetch_all(&pool)
        .await
        .unwrap();
    assert_eq!(left, ["dead", "new"]);
    let again = infra::process::housekeeping::run(&pool).await.unwrap();
    assert_eq!(again, Default::default());
}
