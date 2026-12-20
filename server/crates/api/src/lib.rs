//! shop·가맹점·어드민 HTTP API (axum). 라우터를 라이브러리로 두어 통합 테스트에서 그대로 쓴다.
pub mod admin;
pub mod auth;
pub mod booking;
pub mod catalog;
pub mod client_ip;
pub mod commerce;
pub mod coupon;
pub mod error;
pub mod files;
pub mod mine;
pub mod openapi;
pub mod partner;

use axum::{
    routing::{get, post, put},
    Json, Router,
};
use http::{header, HeaderValue, Method};
use sqlx::PgPool;
use tower_http::{
    cors::CorsLayer,
    request_id::{MakeRequestUuid, PropagateRequestIdLayer, SetRequestIdLayer},
    trace::TraceLayer,
};

pub use axum::http;

#[derive(Clone)]
pub struct AppState {
    pub pool: PgPool,
    pub ctx: infra::Ctx,
    pub jwt: auth::Jwt,
    /// 믿는 프록시 수 (`X-Forwarded-For`, [`client_ip`])
    pub trusted_proxy_hops: usize,
    /// 가맹점 안내 실시간 전달 (첫 SSE 연결 때 LISTEN 시작, [`partner::NoticeHub`])
    pub notices: std::sync::Arc<partner::NoticeHub>,
}

impl AppState {
    pub fn new(ctx: infra::Ctx, jwt: auth::Jwt) -> Self {
        AppState {
            pool: ctx.pool.clone(),
            ctx,
            jwt,
            trusted_proxy_hops: 0,
            notices: Default::default(),
        }
    }

    pub fn with_trusted_proxy_hops(mut self, hops: usize) -> Self {
        self.trusted_proxy_hops = hops;
        self
    }
}

#[derive(Clone, Debug, Default)]
pub struct Config {
    /// CORS 허용 목록 (웹 앱 주소). 앱(React Native)은 브라우저가 아니라 CORS와 관계없다.
    pub cors_origins: Vec<String>,
    /// HTTPS 뒤에서 운영할 때 HSTS 헤더 (`APP_ENV`가 local이 아니면 켠다)
    pub hsts: bool,
    /// 있으면 `/internal/metrics`를 연다 (`Authorization: Bearer <값>`, 32자 이상). 앞단에서 외부 접근을 막는다
    pub metrics_token: Option<String>,
}

pub fn router(state: AppState, config: &Config) -> Router {
    let x_request_id = http::HeaderName::from_static("x-request-id");
    let origins: Vec<HeaderValue> = config
        .cors_origins
        .iter()
        .filter_map(|o| o.parse().ok())
        .collect();
    let cors = CorsLayer::new()
        .allow_origin(origins)
        .allow_methods([
            Method::GET,
            Method::POST,
            Method::PUT,
            Method::PATCH,
            Method::DELETE,
        ])
        .allow_headers([
            header::AUTHORIZATION,
            header::CONTENT_TYPE,
            http::HeaderName::from_static("idempotency-key"),
        ]);

    let v1 = Router::new()
        .route("/home", get(catalog::home))
        .route("/categories", get(catalog::categories))
        .route("/curations/{code}", get(catalog::curation))
        .route("/products", get(catalog::list_products))
        .route("/products/{id}", get(catalog::product))
        .route("/terms/current", get(commerce::current_terms))
        .route("/auth/otp", post(commerce::send_otp))
        .route("/auth/otp/verify", post(commerce::verify_otp))
        .route("/orders", post(commerce::create_order))
        .route("/orders/{order_no}", get(commerce::get_order))
        .route("/payments/toss/confirm", post(commerce::confirm_payment))
        .route("/stays", get(booking::stays))
        .route("/cars", get(booking::cars))
        .route("/booking-quotes", post(booking::create_quote))
        .route("/bookings/{booking_no}", get(booking::get_booking))
        .route(
            "/bookings/{booking_no}/cancel-preview",
            get(booking::cancel_preview),
        )
        .route("/bookings/{booking_no}/cancel", post(booking::cancel))
        .route(
            "/webhooks/suppliers/{code}",
            post(booking::supplier_webhook),
        )
        .route("/flights/handoff", get(booking::flight_handoff))
        .route(
            "/orders/{order_no}/coupons/{coupon_id}/withdraw",
            post(coupon::withdraw),
        )
        .route("/g/{token}", get(coupon::page))
        .route("/g/{token}/extend", post(coupon::extend))
        .route("/g/{token}/resend", post(coupon::resend))
        .route("/g/{token}/refund-preview", get(coupon::refund_preview))
        .route("/g/{token}/refund-requests", post(coupon::refund_request))
        .route("/g/{token}/refund-account", put(coupon::refund_account))
        .route("/banks", get(coupon::banks))
        .route("/me/orders", get(mine::orders))
        .route("/me/trips", get(mine::trips));

    let mut app = Router::new()
        .route("/healthz", get(healthz))
        .route("/api/openapi.json", get(|| async { Json(openapi::spec()) }))
        .nest("/api/v1", v1)
        .nest("/api/admin/v1", admin::routes())
        .nest("/api/partner/v1", partner::routes());
    if let Some(token) = config.metrics_token.clone() {
        app = app.route(
            "/internal/metrics",
            get(
                move |s: axum::extract::State<AppState>, h: http::HeaderMap| {
                    metrics(s, h, token.clone())
                },
            ),
        );
    }
    if matches!(state.ctx.ext.storage.info().provider, "local" | "memory") {
        app = app.route("/files/{*key}", get(files::get));
    }
    let mut app = app
        .with_state(state)
        .layer(security_header(header::X_CONTENT_TYPE_OPTIONS, "nosniff"))
        .layer(security_header(header::X_FRAME_OPTIONS, "DENY"))
        .layer(security_header(header::REFERRER_POLICY, "no-referrer"))
        // API는 HTML을 내지 않는다: 응답이 문서로 열려도 스크립트·프레임 금지
        .layer(security_header(
            header::CONTENT_SECURITY_POLICY,
            "default-src 'none'; frame-ancestors 'none'",
        ))
        // 개인정보가 섞인 응답이 중간 캐시·브라우저에 남지 않게. 이미지(/files)·CSV처럼 직접 정한 응답은 그대로
        .layer(security_header(header::CACHE_CONTROL, "no-store"));
    if config.hsts {
        app = app.layer(security_header(
            header::STRICT_TRANSPORT_SECURITY,
            "max-age=31536000; includeSubDomains",
        ));
    }
    app.layer(cors)
        .layer(PropagateRequestIdLayer::new(x_request_id.clone()))
        .layer(TraceLayer::new_for_http())
        .layer(SetRequestIdLayer::new(x_request_id, MakeRequestUuid))
}

/// 응답에 이미 없을 때만 붙이는 보안 헤더
fn security_header(
    name: http::HeaderName,
    value: &'static str,
) -> tower_http::set_header::SetResponseHeaderLayer<HeaderValue> {
    tower_http::set_header::SetResponseHeaderLayer::if_not_present(
        name,
        HeaderValue::from_static(value),
    )
}

/// Prometheus 지표. 토큰이 틀리면 없는 주소처럼 404
async fn metrics(
    axum::extract::State(s): axum::extract::State<AppState>,
    headers: http::HeaderMap,
    token: String,
) -> axum::response::Response {
    use axum::response::IntoResponse;
    let given = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .unwrap_or("");
    if !ct_eq(given.as_bytes(), token.as_bytes()) {
        return http::StatusCode::NOT_FOUND.into_response();
    }
    match infra::process::metrics::render(&s.pool).await {
        Ok(body) => (
            [(
                header::CONTENT_TYPE,
                "text/plain; version=0.0.4; charset=utf-8",
            )],
            body,
        )
            .into_response(),
        Err(e) => error::ApiError::from(e).into_response(),
    }
}

/// 길이가 같을 때 상수 시간 비교
fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

async fn healthz(
    axum::extract::State(s): axum::extract::State<AppState>,
) -> Result<&'static str, error::ApiError> {
    sqlx::query("SELECT 1").execute(&s.pool).await?;
    Ok("ok")
}
