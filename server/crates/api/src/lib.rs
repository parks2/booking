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
}

impl AppState {
    pub fn new(ctx: infra::Ctx, jwt: auth::Jwt) -> Self {
        AppState {
            pool: ctx.pool.clone(),
            ctx,
            jwt,
            trusted_proxy_hops: 0,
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
        .nest("/api/admin/v1", admin::routes());
    if matches!(state.ctx.ext.storage.info().provider, "local" | "memory") {
        app = app.route("/files/{*key}", get(files::get));
    }
    app.with_state(state)
        .layer(cors)
        .layer(PropagateRequestIdLayer::new(x_request_id.clone()))
        .layer(TraceLayer::new_for_http())
        .layer(SetRequestIdLayer::new(x_request_id, MakeRequestUuid))
}

async fn healthz(
    axum::extract::State(s): axum::extract::State<AppState>,
) -> Result<&'static str, error::ApiError> {
    sqlx::query("SELECT 1").execute(&s.pool).await?;
    Ok("ok")
}
