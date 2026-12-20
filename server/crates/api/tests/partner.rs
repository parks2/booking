//! 가맹점 어드민 API (05-api §3): 운영자가 계정 발급 → 임시 비밀번호로 로그인 → 비밀번호 바꾸기 → 내 가맹점 정산(대표만)
use api::{router, AppState, Config};
use axum::{body::Body, http::Request};
use http_body_util::BodyExt;
use infra::process::admin_auth::{base32_decode, create_admin, totp, Role};
use integrations::messaging::MockMessenger;
use serde_json::{json, Value};
use sqlx::PgPool;
use std::sync::Arc;
use tower::ServiceExt;

const SEED: &str = include_str!("../../../seeds/dev.sql");
const SURF: &str = "01940000-0000-7000-8003-000000000001";
const KAYAK: &str = "01940000-0000-7000-8003-000000000002";

struct T {
    st: AppState,
    mm: Arc<MockMessenger>,
}

impl T {
    async fn new(pool: PgPool) -> Self {
        sqlx::raw_sql(SEED).execute(&pool).await.unwrap();
        let mm = Arc::new(MockMessenger::new());
        let ext = integrations::Integrations::builder()
            .messenger(mm.clone())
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
            mm,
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

    async fn get(&self, uri: &str, token: &str) -> (u16, Value) {
        self.call("GET", uri, Some(token), None, "").await
    }

    async fn partner_login(&self, login_id: &str, password: &str) -> (u16, Value) {
        self.json(
            "POST",
            "/api/partner/v1/auth/login",
            None,
            json!({ "loginId": login_id, "password": password }),
        )
        .await
    }
}

/// 정산 행 넣기 (생성·확정 흐름은 settlement 테스트에서 따로 본다)
async fn settlement(
    t: &T,
    merchant: &str,
    month: &str,
    status: &str,
    by: uuid::Uuid,
) -> uuid::Uuid {
    let payer: uuid::Uuid =
        sqlx::query_scalar("SELECT id FROM admin_users WHERE id <> $1 ORDER BY created_at LIMIT 1")
            .bind(by)
            .fetch_one(&t.st.ctx.pool)
            .await
            .unwrap();
    let id = uuid::Uuid::now_v7();
    sqlx::query(
        "INSERT INTO merchant_settlements (id, merchant_id, period_start, period_end, used_count, gross_amount, commission, payout_amount,
                                          status, commission_bps, generated_by, confirmed_by, confirmed_at, bank_code, account_masked,
                                          account_enc, account_holder, paid_by, paid_at)
         VALUES ($1, $2::uuid, ($3 || '-01')::date, (($3 || '-01')::date + interval '1 month' - interval '1 day')::date, 2, 90000, 9000, 81000,
                 $4, 1000, $5, CASE WHEN $4 <> 'draft' THEN $5 END, CASE WHEN $4 <> 'draft' THEN now() END,
                 CASE WHEN $4 <> 'draft' THEN '004' END, CASE WHEN $4 <> 'draft' THEN '****5678' END,
                 CASE WHEN $4 <> 'draft' THEN decode('00', 'hex') END, CASE WHEN $4 <> 'draft' THEN '예금주' END,
                 CASE WHEN $4 = 'paid' THEN $6 END, CASE WHEN $4 = 'paid' THEN now() END)",
    )
    .bind(id)
    .bind(merchant)
    .bind(month)
    .bind(status)
    .bind(by)
    .bind(payer)
    .execute(&t.st.ctx.pool)
    .await
    .unwrap();
    id
}

#[sqlx::test(migrator = "infra::db::MIGRATOR")]
async fn partner_accounts_login_and_own_settlements(pool: PgPool) {
    let t = T::new(pool).await;
    let ops = t.admin("ops@example.com", Role::Ops).await;
    let viewer = t.admin("viewer@example.com", Role::Viewer).await;
    let fin = create_admin(&t.st.ctx, "fin@example.com", Role::Finance)
        .await
        .unwrap()
        .user;

    // 계정 발급: 운영만, 아이디 규칙·중복
    let path = format!("/api/admin/v1/merchants/{SURF}/accounts");
    let (s, b) = t
        .json(
            "POST",
            &path,
            Some(&viewer),
            json!({ "loginId": "surf-owner", "name": "김사장", "role": "owner" }),
        )
        .await;
    assert_eq!((s, b["code"].as_str()), (403, Some("FORBIDDEN")));
    let (s, b) = t
        .json(
            "POST",
            &path,
            Some(&ops),
            json!({ "loginId": "Surf Owner!", "name": "김사장", "role": "owner" }),
        )
        .await;
    assert_eq!((s, b["code"].as_str()), (422, Some("INVALID_LOGIN_ID")));
    let (s, owner) = t
        .json(
            "POST",
            &path,
            Some(&ops),
            json!({ "loginId": "Surf-Owner", "name": "김사장", "role": "owner" }),
        )
        .await;
    assert_eq!(s, 200, "{owner}");
    assert_eq!(owner["account"]["loginId"], "surf-owner", "소문자로");
    assert_eq!(owner["account"]["mustChangePassword"], true);
    let temp = owner["temporaryPassword"].as_str().unwrap().to_string();
    let (s, b) = t
        .json(
            "POST",
            &path,
            Some(&ops),
            json!({ "loginId": "surf-owner", "name": "다른 사람", "role": "staff" }),
        )
        .await;
    assert_eq!((s, b["code"].as_str()), (409, Some("LOGIN_ID_TAKEN")));
    let (s, staff) = t
        .json(
            "POST",
            &path,
            Some(&ops),
            json!({ "loginId": "surf-staff", "name": "이직원", "role": "staff" }),
        )
        .await;
    assert_eq!(s, 200);
    let (s, list) = t.get(&path, &viewer).await;
    assert_eq!((s, list.as_array().map(|a| a.len())), (200, Some(2)));
    assert!(
        !list.to_string().contains("password"),
        "목록에 비밀번호 해시 없음"
    );

    // 로그인: 틀리면 이유를 말하지 않는다. 운영자 토큰으로는 가맹점 API를 못 쓴다
    let (s, b) = t.partner_login("surf-owner", "wrong-pass-1").await;
    assert_eq!((s, b["code"].as_str()), (401, Some("LOGIN_FAILED")));
    let (s, _) = t.get("/api/partner/v1/me", &ops).await;
    assert_eq!(s, 401, "운영자 토큰 거절");
    let (s, b) = t.partner_login("SURF-OWNER", &temp).await;
    assert_eq!(s, 200, "{b}");
    assert_eq!(
        (
            b["user"]["merchantName"].as_str(),
            b["user"]["role"].as_str()
        ),
        (Some("속초 서핑 스쿨"), Some("owner"))
    );
    let tok = b["token"].as_str().unwrap().to_string();
    let (s, _) = t.get("/api/admin/v1/me", &tok).await;
    assert_eq!(s, 401, "가맹점 토큰으로 운영 어드민 거절");

    // 임시 비밀번호인 동안 정산은 막힌다 → 바꾸기 (규칙 검사)
    let (s, b) = t.get("/api/partner/v1/settlements", &tok).await;
    assert_eq!(
        (s, b["code"].as_str()),
        (403, Some("PASSWORD_CHANGE_REQUIRED"))
    );
    let (s, b) = t
        .json(
            "PUT",
            "/api/partner/v1/me/password",
            Some(&tok),
            json!({ "currentPassword": "nope", "newPassword": "wave-2026-ride" }),
        )
        .await;
    assert_eq!((s, b["code"].as_str()), (422, Some("WRONG_PASSWORD")));
    let (s, b) = t
        .json(
            "PUT",
            "/api/partner/v1/me/password",
            Some(&tok),
            json!({ "currentPassword": temp, "newPassword": "surf-owner-2026" }),
        )
        .await;
    assert_eq!(
        (s, b["code"].as_str()),
        (422, Some("WEAK_PASSWORD")),
        "아이디 포함"
    );
    // 다른 기기 세션은 비밀번호를 바꾸면 끊긴다
    let (_, other) = t.partner_login("surf-owner", &temp).await;
    let other = other["token"].as_str().unwrap().to_string();
    let (s, b) = t
        .json(
            "PUT",
            "/api/partner/v1/me/password",
            Some(&tok),
            json!({ "currentPassword": temp, "newPassword": "wave-2026-ride" }),
        )
        .await;
    assert_eq!(
        (s, b["mustChangePassword"].as_bool()),
        (200, Some(false)),
        "{b}"
    );
    let (s, _) = t.get("/api/partner/v1/me", &other).await;
    assert_eq!(s, 401, "다른 기기 끊김");
    let (s, _) = t.get("/api/partner/v1/me", &tok).await;
    assert_eq!(s, 200, "지금 기기는 유지");
    let (s, _) = t.partner_login("surf-owner", &temp).await;
    assert_eq!(s, 401, "임시 비밀번호는 이제 안 됨");

    // 정산: 내 가맹점의 확정·지급분만, 최근 달부터. 내부 정보(운영자 이메일)는 없다
    let paid = settlement(&t, SURF, "2026-10", "paid", fin.id).await;
    let confirmed = settlement(&t, SURF, "2026-11", "confirmed", fin.id).await;
    let draft = settlement(&t, SURF, "2026-12", "draft", fin.id).await;
    let others = settlement(&t, KAYAK, "2026-11", "confirmed", fin.id).await;
    let (s, list) = t.get("/api/partner/v1/settlements", &tok).await;
    assert_eq!(s, 200, "{list}");
    let ids: Vec<&str> = list["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, vec![confirmed.to_string(), paid.to_string()]);
    assert_eq!(list["total"], 2);
    assert_eq!(list["items"][0]["payoutAmount"], 81000);
    assert_eq!(list["items"][0]["accountMasked"], "****5678");
    assert!(
        !list.to_string().contains("fin@example.com"),
        "운영자 이메일 없음"
    );
    let (_, y) = t.get("/api/partner/v1/settlements?year=2025", &tok).await;
    assert_eq!(y["total"], 0);
    let (s, d) = t
        .get(&format!("/api/partner/v1/settlements/{confirmed}"), &tok)
        .await;
    assert_eq!(
        (
            s,
            d["status"].as_str(),
            d["items"].as_array().map(|a| a.len())
        ),
        (200, Some("confirmed"), Some(0))
    );
    for hidden in [draft, others] {
        let (s, _) = t
            .get(&format!("/api/partner/v1/settlements/{hidden}"), &tok)
            .await;
        assert_eq!(s, 404, "작성 중·다른 가맹점은 없는 것처럼");
        let (s, _) = t
            .get(
                &format!("/api/partner/v1/settlements/{hidden}/export.csv"),
                &tok,
            )
            .await;
        assert_eq!(s, 404);
    }
    let req = Request::builder()
        .uri(format!("/api/partner/v1/settlements/{paid}/export.csv"))
        .header("authorization", format!("Bearer {tok}"))
        .body(Body::empty())
        .unwrap();
    let res = router(t.st.clone(), &Config::default())
        .oneshot(req)
        .await
        .unwrap();
    assert_eq!(res.status(), 200);
    let csv =
        String::from_utf8(res.into_body().collect().await.unwrap().to_bytes().to_vec()).unwrap();
    assert!(
        csv.starts_with('\u{feff}') && csv.contains("속초 서핑 스쿨"),
        "{csv}"
    );

    // 직원 계정: 정산은 대표만
    let staff_temp = staff["temporaryPassword"].as_str().unwrap();
    let (_, b) = t.partner_login("surf-staff", staff_temp).await;
    let st = b["token"].as_str().unwrap().to_string();
    t.json(
        "PUT",
        "/api/partner/v1/me/password",
        Some(&st),
        json!({ "currentPassword": staff_temp, "newPassword": "counter-77-desk" }),
    )
    .await;
    let (s, b) = t.get("/api/partner/v1/settlements", &st).await;
    assert_eq!((s, b["code"].as_str()), (403, Some("FORBIDDEN")));

    // 운영자가 비밀번호 초기화 → 모든 세션 끊김, 다시 바꿔야 함 / 정지 → 로그인 불가
    let acc = owner["account"]["id"].as_str().unwrap();
    let (s, r) = t
        .json(
            "POST",
            &format!("{path}/{acc}/reset-password"),
            Some(&ops),
            Value::Null,
        )
        .await;
    assert_eq!(
        (s, r["account"]["mustChangePassword"].as_bool()),
        (200, Some(true)),
        "{r}"
    );
    let (s, _) = t.get("/api/partner/v1/me", &tok).await;
    assert_eq!(s, 401, "초기화하면 끊김");
    let (s, b) = t
        .partner_login("surf-owner", r["temporaryPassword"].as_str().unwrap())
        .await;
    assert_eq!(
        (s, b["user"]["mustChangePassword"].as_bool()),
        (200, Some(true))
    );
    let tok2 = b["token"].as_str().unwrap().to_string();
    let (s, a) = t
        .json(
            "PUT",
            &format!("{path}/{acc}/active"),
            Some(&ops),
            json!({ "active": false }),
        )
        .await;
    assert_eq!((s, a["active"].as_bool()), (200, Some(false)));
    let (s, _) = t.get("/api/partner/v1/me", &tok2).await;
    assert_eq!(s, 401, "정지하면 바로 끊김");
    let (s, _) = t
        .partner_login("surf-owner", r["temporaryPassword"].as_str().unwrap())
        .await;
    assert_eq!(s, 401);
    // 다른 가맹점 경로로는 이 계정을 건드릴 수 없다
    let (s, _) = t
        .json(
            "PUT",
            &format!("/api/admin/v1/merchants/{KAYAK}/accounts/{acc}/active"),
            Some(&ops),
            json!({ "active": true }),
        )
        .await;
    assert_eq!(s, 404);
    let (n,): (i64,) =
        sqlx::query_as("SELECT count(*) FROM admin_audit_logs WHERE action LIKE 'merchant_user.%'")
            .fetch_one(&t.st.ctx.pool)
            .await
            .unwrap();
    assert_eq!(n, 4, "발급 2·초기화·정지");
}

#[sqlx::test(migrator = "infra::db::MIGRATOR")]
async fn partner_login_lock_and_logout(pool: PgPool) {
    let t = T::new(pool).await;
    let ops = t.admin("ops@example.com", Role::Ops).await;
    let (_, b) = t
        .json(
            "POST",
            &format!("/api/admin/v1/merchants/{SURF}/accounts"),
            Some(&ops),
            json!({ "loginId": "surf-owner", "name": "김사장", "role": "owner" }),
        )
        .await;
    let temp = b["temporaryPassword"].as_str().unwrap().to_string();
    for _ in 0..5 {
        let (s, _) = t.partner_login("surf-owner", "wrong-pass-1").await;
        assert_eq!(s, 401);
    }
    let (s, b) = t.partner_login("surf-owner", &temp).await;
    assert_eq!(
        (s, b["code"].as_str()),
        (429, Some("LOGIN_LOCKED")),
        "맞는 비밀번호도 15분 잠금"
    );
    sqlx::query(
        "UPDATE merchant_login_attempts SET created_at = created_at - interval '16 minutes'",
    )
    .execute(&t.st.ctx.pool)
    .await
    .unwrap();
    let (s, b) = t.partner_login("surf-owner", &temp).await;
    assert_eq!(s, 200, "{b}");
    let a = b["token"].as_str().unwrap().to_string();
    let (_, b) = t.partner_login("surf-owner", &temp).await;
    let c = b["token"].as_str().unwrap().to_string();
    let (s, b) = t
        .json("POST", "/api/partner/v1/auth/logout", Some(&a), Value::Null)
        .await;
    assert_eq!((s, b["revoked"].as_i64()), (200, Some(1)));
    assert_eq!(t.get("/api/partner/v1/me", &a).await.0, 401);
    assert_eq!(
        t.get("/api/partner/v1/me", &c).await.0,
        200,
        "다른 기기는 그대로"
    );
    let (_, b) = t
        .json(
            "POST",
            "/api/partner/v1/auth/logout?all=true",
            Some(&c),
            Value::Null,
        )
        .await;
    assert_eq!(b["revoked"].as_i64(), Some(1));
    assert_eq!(t.get("/api/partner/v1/me", &c).await.0, 401);
}

/// 대표 계정 발급 → 첫 로그인·비밀번호 바꾸기 → 토큰
async fn owner_token(t: &T, ops: &str, merchant: &str, login_id: &str) -> String {
    let (s, b) = t
        .json(
            "POST",
            &format!("/api/admin/v1/merchants/{merchant}/accounts"),
            Some(ops),
            json!({ "loginId": login_id, "name": "대표", "role": "owner" }),
        )
        .await;
    assert_eq!(s, 200, "{b}");
    let temp = b["temporaryPassword"].as_str().unwrap().to_string();
    let (_, b) = t.partner_login(login_id, &temp).await;
    let tok = b["token"].as_str().unwrap().to_string();
    let (s, _) = t
        .json(
            "PUT",
            "/api/partner/v1/me/password",
            Some(&tok),
            json!({ "currentPassword": temp, "newPassword": "owner-2026-pass" }),
        )
        .await;
    assert_eq!(s, 200);
    tok
}

#[sqlx::test(migrator = "infra::db::MIGRATOR")]
async fn br107_owner_manages_staff_accounts(pool: PgPool) {
    let t = T::new(pool).await;
    let ops = t.admin("ops@example.com", Role::Ops).await;
    let owner = owner_token(&t, &ops, SURF, "surf-boss").await;
    let other = owner_token(&t, &ops, KAYAK, "kayak-boss").await;

    // 직원 만들기 → 임시 비밀번호 한 번, 대표가 아닌 역할은 못 만듦(직원 고정)
    let (s, b) = t
        .json(
            "POST",
            "/api/partner/v1/staff",
            Some(&owner),
            json!({ "loginId": "surf-new", "name": "새직원", "role": "owner" }),
        )
        .await;
    assert_eq!(s, 200, "{b}");
    assert_eq!(b["account"]["role"], "staff");
    let staff_id = b["account"]["id"].as_str().unwrap().to_string();
    let temp = b["temporaryPassword"].as_str().unwrap().to_string();
    let (s, b) = t
        .json(
            "POST",
            "/api/partner/v1/staff",
            Some(&owner),
            json!({ "loginId": "surf-new", "name": "중복" }),
        )
        .await;
    assert_eq!((s, b["code"].as_str()), (409, Some("LOGIN_ID_TAKEN")));
    let (_, list) = t.get("/api/partner/v1/staff", &owner).await;
    assert_eq!(list.as_array().unwrap().len(), 2);

    // 직원 로그인 → 직원은 계정 관리 403
    let (s, b) = t.partner_login("surf-new", &temp).await;
    assert_eq!(s, 200);
    let staff_tok = b["token"].as_str().unwrap().to_string();
    let (s, _) = t
        .json(
            "PUT",
            "/api/partner/v1/me/password",
            Some(&staff_tok),
            json!({ "currentPassword": temp, "newPassword": "staff-2026-pass" }),
        )
        .await;
    assert_eq!(s, 200);
    let (s, _) = t.get("/api/partner/v1/staff", &staff_tok).await;
    assert_eq!(s, 403);

    // 대표 자신·다른 가맹점 직원은 못 건드림
    let (_, me) = t.get("/api/partner/v1/me", &owner).await;
    let (s, _) = t
        .json(
            "PUT",
            &format!(
                "/api/partner/v1/staff/{}/active",
                me["id"].as_str().unwrap()
            ),
            Some(&owner),
            json!({ "active": false }),
        )
        .await;
    assert_eq!(s, 403);
    let (s, _) = t
        .json(
            "PUT",
            &format!("/api/partner/v1/staff/{staff_id}/active"),
            Some(&other),
            json!({ "active": false }),
        )
        .await;
    assert_eq!(s, 404);

    // 정지 → 직원 세션 끊김, 초기화 → 새 임시 비밀번호
    let (s, b) = t
        .json(
            "PUT",
            &format!("/api/partner/v1/staff/{staff_id}/active"),
            Some(&owner),
            json!({ "active": false }),
        )
        .await;
    assert_eq!((s, b["active"].as_bool()), (200, Some(false)));
    let (s, _) = t.get("/api/partner/v1/me", &staff_tok).await;
    assert_eq!(s, 401);
    let (s, b) = t
        .json(
            "POST",
            &format!("/api/partner/v1/staff/{staff_id}/reset-password"),
            Some(&owner),
            json!({}),
        )
        .await;
    assert_eq!(s, 200);
    assert_ne!(b["temporaryPassword"].as_str().unwrap(), temp);
    let (n,): (i64,) = sqlx::query_as(
        "SELECT count(*) FROM merchant_account_events WHERE target_user_id = $1::uuid",
    )
    .bind(&staff_id)
    .fetch_one(&t.st.ctx.pool)
    .await
    .unwrap();
    assert_eq!(n, 3, "만들기·정지·초기화");
}

#[sqlx::test(migrator = "infra::db::MIGRATOR")]
async fn br113_notice_sse_list_and_ack(pool: PgPool) {
    let t = T::new(pool).await;
    let ops = t.admin("ops@example.com", Role::Ops).await;
    let owner = owner_token(&t, &ops, SURF, "surf-boss").await;
    let other = owner_token(&t, &ops, KAYAK, "kayak-boss").await;
    let add = |title: &'static str, merchant: &'static str| {
        let pool = t.st.ctx.pool.clone();
        async move {
            let id = uuid::Uuid::now_v7();
            sqlx::query(
                "INSERT INTO partner_notices (id, merchant_id, event, title, body, via_popup, via_sms)
                 VALUES ($1, $2::uuid, 'checkin_tomorrow', $3, '내일 체크인 1건', true, false)",
            )
            .bind(id)
            .bind(merchant)
            .bind(title)
            .execute(&pool)
            .await
            .unwrap();
            id
        }
    };
    let first = add("첫 안내", SURF).await;

    // SSE: 처음 한 번 → 다른 가맹점 안내는 안 옴 → 내 안내가 오면 다음 이벤트
    let req = Request::builder()
        .uri("/api/partner/v1/events")
        .header("authorization", format!("Bearer {owner}"))
        .body(Body::empty())
        .unwrap();
    let res = router(t.st.clone(), &Config::default())
        .oneshot(req)
        .await
        .unwrap();
    assert_eq!(res.status(), 200);
    assert!(res.headers()["content-type"]
        .to_str()
        .unwrap()
        .starts_with("text/event-stream"));
    let mut body = res.into_body();
    let e = next_event(&mut body).await;
    assert!(
        e.contains("event: notice") && e.contains(r#""unacked":1"#),
        "{e}"
    );
    add("다른 가맹점", KAYAK).await;
    add("둘째 안내", SURF).await;
    let e = next_event(&mut body).await;
    assert!(e.contains(r#""unacked":2"#), "{e}");

    // 목록: 확인 안 한 것만은 오래된 것부터
    let (_, b) = t.get("/api/partner/v1/notices?unacked=true", &owner).await;
    assert_eq!(b["total"], 2);
    assert_eq!(b["items"][0]["title"], "첫 안내");
    // 확인 → 모든 화면에 알림, 다시 확인해도 그대로, 다른 가맹점은 404
    let (s, b) = t
        .json(
            "POST",
            &format!("/api/partner/v1/notices/{first}/ack"),
            Some(&owner),
            json!({}),
        )
        .await;
    assert_eq!(s, 200);
    assert_eq!(b["ackedByName"], "대표");
    let e = next_event(&mut body).await;
    assert!(e.contains(r#""unacked":1"#), "{e}");
    let (s, _) = t
        .json(
            "POST",
            &format!("/api/partner/v1/notices/{first}/ack"),
            Some(&owner),
            json!({}),
        )
        .await;
    assert_eq!(s, 200);
    let (s, _) = t
        .json(
            "POST",
            &format!("/api/partner/v1/notices/{first}/ack"),
            Some(&other),
            json!({}),
        )
        .await;
    assert_eq!(s, 404);
    let (_, b) = t.get("/api/partner/v1/notices", &owner).await;
    assert_eq!(b["total"], 2, "전체 목록은 확인한 것도");
    // 토큰 없으면 401
    let (s, _) = t
        .call("GET", "/api/partner/v1/events", None, None, "")
        .await;
    assert_eq!(s, 401);
}

async fn next_event(b: &mut Body) -> String {
    let f = tokio::time::timeout(std::time::Duration::from_secs(5), b.frame())
        .await
        .expect("이벤트가 와야 함")
        .unwrap()
        .unwrap();
    String::from_utf8(f.into_data().unwrap().to_vec()).unwrap()
}

/// 마지막으로 그 번호로 보낸 인증번호
fn otp_to(t: &T, phone: &str) -> String {
    let m = t.mm.last_to(phone).expect("문자 없음");
    let text = match m.body {
        integrations::messaging::Body::Sms { text } => text,
        other => format!("{other:?}"),
    };
    text.split('[')
        .nth(2)
        .unwrap()
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .collect()
}

#[sqlx::test(migrator = "infra::db::MIGRATOR")]
async fn br114_115_contacts_settings_and_admin_notice(pool: PgPool) {
    let t = T::new(pool).await;
    let ops = t.admin("ops@example.com", Role::Ops).await;
    let finance = t.admin("fin@example.com", Role::Finance).await;
    let owner = owner_token(&t, &ops, SURF, "surf-boss").await;

    // 기본 설정: 6종, 승인 필요·마감 임박은 문자 강제
    let (s, b) = t.get("/api/partner/v1/notify-settings", &owner).await;
    assert_eq!(s, 200, "{b}");
    let events = b["events"].as_array().unwrap();
    assert_eq!(events.len(), 6);
    assert!(events
        .iter()
        .any(|e| e["event"] == "approval_due_soon" && e["smsForced"] == true && e["sms"] == true));
    assert_eq!(b["contactCount"], 0);
    let (s, b) = t
        .json(
            "PUT",
            "/api/partner/v1/notify-settings",
            Some(&owner),
            json!({ "events": [{ "event": "booking_cancelled", "popup": false, "sms": false }], "quietFrom": null, "quietTo": null }),
        )
        .await;
    assert_eq!((s, b["code"].as_str()), (422, Some("INVALID_SETTING")));
    let (s, b) = t
        .json(
            "PUT",
            "/api/partner/v1/notify-settings",
            Some(&owner),
            json!({ "events": [], "quietFrom": "22:00", "quietTo": null }),
        )
        .await;
    assert_eq!((s, b["code"].as_str()), (422, Some("INVALID_SETTING")));
    let (s, b) = t
        .json(
            "PUT",
            "/api/partner/v1/notify-settings",
            Some(&owner),
            json!({ "events": [{ "event": "admin_notice", "popup": true, "sms": true }], "quietFrom": "23:00", "quietTo": "06:30" }),
        )
        .await;
    assert_eq!(s, 200, "{b}");
    assert_eq!(
        (b["quietFrom"].as_str(), b["quietTo"].as_str()),
        (Some("23:00"), Some("06:30"))
    );

    // 가맹점 알림 인증은 공개 인증 API로 받을 수 없다
    let (s, b) = t
        .json(
            "POST",
            "/api/v1/auth/otp",
            None,
            json!({ "phone": "010-5555-0001", "purpose": "partner_contact" }),
        )
        .await;
    assert_eq!(
        (s, b["code"].as_str()),
        (400, Some("INVALID_PURPOSE")),
        "{b}"
    );

    // 번호 3개 등록(OTP 확인) → 4번째는 409, 하나 지우면 다시 가능
    let mut ids = vec![];
    for i in 1..=3 {
        let phone = format!("0105555000{i}");
        let (s, b) = t
            .json(
                "POST",
                "/api/partner/v1/contacts",
                Some(&owner),
                json!({ "name": format!("번호{i}"), "phone": phone }),
            )
            .await;
        assert_eq!(s, 200, "{b}");
        let id = b["id"].as_str().unwrap().to_string();
        if i == 1 {
            let (s, b) = t
                .json(
                    "POST",
                    &format!("/api/partner/v1/contacts/{id}/verify"),
                    Some(&owner),
                    json!({ "code": "000000" }),
                )
                .await;
            assert_eq!((s, b["code"].as_str()), (400, Some("OTP_INVALID")));
        }
        let code = otp_to(&t, &phone);
        let (s, b) = t
            .json(
                "POST",
                &format!("/api/partner/v1/contacts/{id}/verify"),
                Some(&owner),
                json!({ "code": code }),
            )
            .await;
        assert_eq!(s, 200, "{b}");
        assert_eq!(b["verified"], true);
        ids.push(id);
    }
    let (s, b) = t
        .json(
            "POST",
            "/api/partner/v1/contacts",
            Some(&owner),
            json!({ "name": "넷째", "phone": "010-5555-0009" }),
        )
        .await;
    assert_eq!((s, b["code"].as_str()), (409, Some("CONTACT_LIMIT")));
    let (s, b) = t
        .json(
            "POST",
            "/api/partner/v1/contacts",
            Some(&owner),
            json!({ "name": "중복", "phone": "010-5555-0001" }),
        )
        .await;
    assert_eq!((s, b["code"].as_str()), (409, Some("CONTACT_EXISTS")));
    let (s, _) = t
        .call(
            "DELETE",
            &format!("/api/partner/v1/contacts/{}", ids[2]),
            Some(&owner),
            None,
            "",
        )
        .await;
    assert_eq!(s, 204);
    let (_, list) = t.get("/api/partner/v1/contacts", &owner).await;
    assert_eq!(list.as_array().unwrap().len(), 2);
    assert_eq!(list[0]["phoneMasked"], "010-****-0001");

    // 운영자 수동 안내: 팝업 + 문자(확인된 번호 2개), 10분 안 같은 안내는 확인을 묻고 force로 보냄 (BR-114)
    let uri = format!("/api/admin/v1/merchants/{SURF}/partner-notices");
    let notice =
        json!({ "memo": "오늘 오후 정산 계좌 확인 부탁드려요", "popup": true, "sms": true });
    let (s, _) = t.json("POST", &uri, Some(&finance), notice.clone()).await;
    assert_eq!(s, 403);
    let (s, b) = t
        .json(
            "POST",
            &uri,
            Some(&ops),
            json!({ "memo": "짧", "popup": true, "sms": false }),
        )
        .await;
    assert_eq!((s, b["code"].as_str()), (422, Some("INVALID_MEMO")));
    let (s, b) = t
        .json("POST", &uri, Some(&ops), json!({ "memo": "다른 가맹점 예약", "bookingNo": "B000000000000", "popup": true, "sms": false }))
        .await;
    assert_eq!((s, b["code"].as_str()), (422, Some("INVALID_BOOKING")));
    let (s, b) = t.json("POST", &uri, Some(&ops), notice.clone()).await;
    assert_eq!(s, 200, "{b}");
    assert_eq!(
        (
            b["viaPopup"].as_bool(),
            b["viaSms"].as_bool(),
            b["smsCount"].as_i64()
        ),
        (Some(true), Some(true), Some(2))
    );
    let (s, b) = t.json("POST", &uri, Some(&ops), notice.clone()).await;
    assert_eq!((s, b["code"].as_str()), (409, Some("DUPLICATE_NOTICE")));
    let mut forced = notice.clone();
    forced["force"] = json!(true);
    let (s, _) = t.json("POST", &uri, Some(&ops), forced).await;
    assert_eq!(s, 200);

    // 기록: 보낸 운영자·문자 수, 가맹점 화면 팝업
    let (s, b) = t.get(&uri, &ops).await;
    assert_eq!(s, 200, "{b}");
    assert_eq!(b["total"], 2);
    assert_eq!(b["items"][0]["sentByEmail"], "ops@example.com");
    assert_eq!(b["items"][0]["smsCount"], 2);
    let (_, b) = t.get("/api/partner/v1/notices?unacked=true", &owner).await;
    assert_eq!(b["items"][0]["title"], "운영팀 안내");

    // 문자 발송: 제목·본문을 발송 때 읽어 조립
    let (nid,): (uuid::Uuid,) = sqlx::query_as(
        "SELECT id FROM notifications WHERE template_code = 'M-22' ORDER BY id LIMIT 1",
    )
    .fetch_one(&t.st.ctx.pool)
    .await
    .unwrap();
    infra::process::notifications::send(&t.st.ctx, nid)
        .await
        .unwrap();
    let m = t.mm.last_to("01055550001").unwrap();
    let text = format!("{:?}", m.body);
    assert!(
        text.contains("파트너] 운영팀 안내") && text.contains("정산 계좌 확인"),
        "{text}"
    );
}
