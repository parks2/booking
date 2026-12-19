//! 인증 문자 남용 방지: IP별(서로 다른 번호·10분 건수)·전체 한도, 위조한 X-Forwarded-For 무시, 어드민 현황
use api::{router, AppState, Config};
use axum::{body::Body, http::Request};
use http_body_util::BodyExt;
use infra::process::admin_auth::{base32_decode, create_admin, totp, Role};
use infra::process::auth::OtpLimits;
use infra::process::Settings;
use serde_json::{json, Value};
use sqlx::PgPool;
use tower::ServiceExt;

struct T {
    st: AppState,
}

impl T {
    fn new(pool: PgPool, limits: OtpLimits) -> Self {
        let ctx = infra::Ctx::new(
            pool,
            infra::crypto::Crypto::for_tests(),
            integrations::Integrations::mock(),
            Settings {
                otp_limits: limits,
                ..Default::default()
            },
        );
        T {
            // 앞에 로드밸런서 1대
            st: AppState::new(
                ctx,
                api::auth::Jwt::new(b"test-secret-test-secret-test-secret"),
            )
            .with_trusted_proxy_hops(1),
        }
    }

    async fn call(&self, req: Request<Body>) -> (u16, Value) {
        let res = router(self.st.clone(), &Config::default())
            .oneshot(req)
            .await
            .unwrap();
        let status = res.status().as_u16();
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }

    async fn otp(&self, xff: &str, phone: &str) -> (u16, Value) {
        self.call(
            Request::post("/api/v1/auth/otp")
                .header("content-type", "application/json")
                .header("x-forwarded-for", xff)
                .body(Body::from(
                    json!({ "phone": phone, "purpose": "purchase" }).to_string(),
                ))
                .unwrap(),
        )
        .await
    }

    /// 지난 요청을 2분 앞으로 (번호별 1분 재전송 제한을 넘기려고)
    async fn age(&self) {
        sqlx::query(
            "UPDATE phone_verifications SET created_at = created_at - interval '2 minutes'",
        )
        .execute(&self.st.pool)
        .await
        .unwrap();
    }
}

fn limits(burst: i64, phones: i64, global: i64) -> OtpLimits {
    OtpLimits {
        ip_per_10min: burst,
        ip_phones_per_hour: phones,
        ip_per_day: 100,
        global_per_minute: global,
    }
}

#[sqlx::test(migrator = "infra::db::MIGRATOR")]
async fn otp_ip_limits_and_admin_overview(pool: PgPool) {
    let t = T::new(pool, limits(4, 3, 1000));
    let a = "1.2.3.4";
    for p in ["010-1000-0001", "010-1000-0002", "010-1000-0003"] {
        assert_eq!(t.otp(a, p).await.0, 200);
    }
    // 같은 IP에서 네 번째 다른 번호는 막힌다
    let (s, b) = t.otp(a, "010-1000-0004").await;
    assert_eq!((s, b["code"].as_str()), (429, Some("OTP_IP_LIMIT")), "{b}");
    // 클라이언트가 앞에 가짜 주소를 넣어도 로드밸런서가 붙인 실제 주소로 센다
    assert_eq!(
        t.otp(&format!("9.9.9.9, {a}"), "010-1000-0005").await.1["code"],
        "OTP_IP_LIMIT"
    );
    // 다른 IP는 영향 없음
    assert_eq!(t.otp("5.6.7.8", "010-1000-0004").await.0, 200);

    // 10분 안 건수: 이미 받은 번호라도 4번째부터 막힌다
    t.age().await;
    assert_eq!(t.otp(a, "010-1000-0001").await.0, 200); // 4건째 (1·2·3 + 1)
    t.age().await;
    let (s, b) = t.otp(a, "010-1000-0002").await;
    assert_eq!((s, b["code"].as_str()), (429, Some("OTP_IP_LIMIT")), "{b}");

    // 어드민 현황: 사유별 차단, 차단 많은 IP
    let n = create_admin(&t.st.ctx, "ops@example.com", Role::Ops)
        .await
        .unwrap();
    let otp = totp(
        &base32_decode(&n.totp_secret).unwrap(),
        chrono::Utc::now().timestamp(),
    );
    let (_, login) = t
        .call(
            Request::post("/api/admin/v1/auth/login")
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({ "email": "ops@example.com", "password": n.password, "otp": otp })
                        .to_string(),
                ))
                .unwrap(),
        )
        .await;
    let token = login["token"].as_str().unwrap();
    let (s, ov) = t
        .call(
            Request::get("/api/admin/v1/otp-overview")
                .header("authorization", format!("Bearer {token}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(s, 200, "{ov}");
    assert_eq!(ov["blockedLastHour"], 3, "{ov}");
    assert_eq!(ov["blockedByReason"]["ip_phones"], 2, "{ov}");
    assert_eq!(ov["blockedByReason"]["ip_burst"], 1, "{ov}");
    assert_eq!(ov["topIps"].as_array().unwrap().len(), 1, "{ov}");
    assert_eq!(ov["topIps"][0]["blocked"], 3, "{ov}");
    assert_eq!(ov["limits"]["ipPhonesPerHour"], 3);
    // IP 원문은 어디에도 없다
    assert!(!ov.to_string().contains(a));
    let (raw,): (i64,) = sqlx::query_as(
        "SELECT count(*) FROM phone_verifications WHERE encode(ip_hash, 'escape') LIKE '%1.2.3.4%'",
    )
    .fetch_one(&t.st.pool)
    .await
    .unwrap();
    assert_eq!(raw, 0);
}

#[sqlx::test(migrator = "infra::db::MIGRATOR")]
async fn otp_global_limit_and_ipv6_grouping(pool: PgPool) {
    let t = T::new(pool, limits(100, 2, 3));
    // IPv6 같은 /64는 한 IP로: 서로 다른 번호 2개까지
    assert_eq!(t.otp("2001:db8:1:2::a", "010-2000-0001").await.0, 200);
    assert_eq!(t.otp("2001:db8:1:2::b", "010-2000-0002").await.0, 200);
    assert_eq!(
        t.otp("2001:db8:1:2::c", "010-2000-0003").await.1["code"],
        "OTP_IP_LIMIT"
    );
    // 전체 분당 3건: 세 번째까지 통과, 네 번째는 다른 IP여도 막힌다
    assert_eq!(t.otp("7.7.7.7", "010-2000-0004").await.0, 200);
    let (s, b) = t.otp("8.8.8.8", "010-2000-0005").await;
    assert_eq!((s, b["code"].as_str()), (429, Some("OTP_BUSY")), "{b}");
}

impl T {
    async fn admin_login(&self, xff: &str, email: &str, pw: &str, otp: &str) -> (u16, Value) {
        self.call(
            Request::post("/api/admin/v1/auth/login")
                .header("content-type", "application/json")
                .header("x-forwarded-for", xff)
                .body(Body::from(
                    json!({ "email": email, "password": pw, "otp": otp }).to_string(),
                ))
                .unwrap(),
        )
        .await
    }
}

/// 운영자 로그인 잠금: 계정+IP 5번(다른 IP의 운영자는 계속 로그인), IP 전체 20번, 계정 전체 20번
#[sqlx::test(migrator = "infra::db::MIGRATOR")]
async fn admin_login_lock_per_ip_and_account(pool: PgPool) {
    let t = T::new(pool, OtpLimits::default());
    let ops = create_admin(&t.st.ctx, "ops@example.com", Role::Ops)
        .await
        .unwrap();
    let good = totp(
        &base32_decode(&ops.totp_secret).unwrap(),
        chrono::Utc::now().timestamp(),
    );
    // 공격자 IP에서 5번 틀리면 그 IP에서는 맞아도 잠김
    for _ in 0..5 {
        assert_eq!(
            t.admin_login("6.6.6.6", "ops@example.com", "wrong", &good)
                .await
                .0,
            401
        );
    }
    assert_eq!(
        t.admin_login("6.6.6.6", "ops@example.com", &ops.password, &good)
            .await
            .1["code"],
        "LOGIN_LOCKED"
    );
    // 운영자 본인은 다른 IP에서 로그인된다
    assert_eq!(
        t.admin_login("1.2.3.4", "ops@example.com", &ops.password, &good)
            .await
            .0,
        200
    );

    // IP 하나에서 없는 이메일·여러 계정으로 20번 → 그 IP 전체 잠금
    for i in 0..20 {
        let (s, _) = t
            .admin_login("7.7.7.7", &format!("nobody{i}@example.com"), "x", "123456")
            .await;
        assert_eq!(s, 401);
    }
    assert_eq!(
        t.admin_login("7.7.7.7", "ops@example.com", &ops.password, "000000")
            .await
            .1["code"],
        "LOGIN_LOCKED"
    );

    // 계정 하나에 여러 IP로 20번 (IP마다 5번 미만) → 계정 전체 잠금
    let fin = create_admin(&t.st.ctx, "fin@example.com", Role::Finance)
        .await
        .unwrap();
    for i in 0..20 {
        let ip = format!("10.0.{}.{}", i / 4, i % 4);
        assert_eq!(
            t.admin_login(&ip, "fin@example.com", "wrong", "000000")
                .await
                .0,
            401
        );
    }
    let fin_otp = totp(
        &base32_decode(&fin.totp_secret).unwrap(),
        chrono::Utc::now().timestamp(),
    );
    assert_eq!(
        t.admin_login("9.9.9.9", "fin@example.com", &fin.password, &fin_otp)
            .await
            .1["code"],
        "LOGIN_LOCKED"
    );
}

/// API 응답 보안 헤더: nosniff·프레임 금지·CSP·no-store, HSTS는 설정할 때만
#[sqlx::test(migrator = "infra::db::MIGRATOR")]
async fn security_headers_on_api_responses(pool: PgPool) {
    let t = T::new(pool, OtpLimits::default());
    let get = |cfg: Config, uri: &'static str| {
        let st = t.st.clone();
        async move {
            router(st, &cfg)
                .oneshot(Request::get(uri).body(Body::empty()).unwrap())
                .await
                .unwrap()
        }
    };
    for uri in ["/api/v1/terms/current", "/api/admin/v1/me"] {
        let r = get(Config::default(), uri).await;
        let h = r.headers();
        assert_eq!(h["x-content-type-options"], "nosniff", "{uri}");
        assert_eq!(h["x-frame-options"], "DENY", "{uri}");
        assert_eq!(h["referrer-policy"], "no-referrer", "{uri}");
        assert!(h["content-security-policy"]
            .to_str()
            .unwrap()
            .contains("default-src 'none'"));
        assert_eq!(h["cache-control"], "no-store", "{uri}");
        assert!(h.get("strict-transport-security").is_none());
    }
    let r = get(
        Config {
            hsts: true,
            ..Default::default()
        },
        "/api/v1/terms/current",
    )
    .await;
    assert!(r.headers()["strict-transport-security"]
        .to_str()
        .unwrap()
        .starts_with("max-age="));
}
