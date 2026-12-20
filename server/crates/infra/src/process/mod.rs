//! 업무 처리 흐름. api(요청)와 worker(outbox·스케줄)가 같은 함수를 쓴다.
pub mod admin_auth;
pub mod admin_orders;
pub mod admin_products;
pub mod admin_refunds;
pub mod auth;
pub mod bank_refunds;
pub mod banned_words;
pub mod bookings;
pub mod coupon_page;
pub mod coupons;
pub mod direct;
pub mod expiry_notices;
pub mod housekeeping;
pub mod image_meta;
pub mod jobs;
pub mod launch_check;
pub mod media;
pub mod media_migrate;
pub mod merchant_refunds;
pub mod metrics;
pub mod mine;
pub mod mms_templates;
pub mod notifications;
pub mod orders;
pub mod paging;
pub mod partner_alerts;
pub mod partner_auth;
pub mod partner_bookings;
pub mod partner_coupons;
pub mod partner_notices;
pub mod partner_settlements;
pub mod payments;
pub mod product_delivery;
pub mod product_detail;
pub mod reference_data;
pub mod refunds;
pub mod settlements;

use crate::crypto::Crypto;
use integrations::Integrations;
use sqlx::PgPool;
use std::sync::Arc;

#[derive(Clone)]
pub struct Settings {
    pub service_name: String,
    /// 쿠폰 페이지 주소 앞부분 (`{base}/g/{token}`)
    pub shop_base_url: String,
    /// 결제 기한 (BR-04)
    pub payment_window_minutes: i64,
    /// 항공 제휴처 검색 주소 (BR-95)
    pub flight_affiliate_url: String,
    /// 인증 문자 남용 방지 한도
    pub otp_limits: auth::OtpLimits,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            service_name: "여기선물".into(),
            shop_base_url: "http://localhost:5173".into(),
            payment_window_minutes: 30,
            flight_affiliate_url: "https://flights.example.com/search".into(),
            otp_limits: auth::OtpLimits::default(),
        }
    }
}

impl Settings {
    pub fn from_env() -> Self {
        let d = Settings::default();
        Settings {
            service_name: std::env::var("SERVICE_NAME").unwrap_or(d.service_name),
            shop_base_url: std::env::var("SHOP_BASE_URL").unwrap_or(d.shop_base_url),
            payment_window_minutes: d.payment_window_minutes,
            flight_affiliate_url: std::env::var("FLIGHT_AFFILIATE_URL")
                .unwrap_or(d.flight_affiliate_url),
            otp_limits: auth::OtpLimits::from_env(),
        }
    }
}

/// 처리에 필요한 것들. 복제는 싸다(Arc·풀)
#[derive(Clone)]
pub struct Ctx {
    pub pool: PgPool,
    pub crypto: Arc<Crypto>,
    pub ext: Integrations,
    pub settings: Arc<Settings>,
    /// 공급사 검색 결과 캐시 (BR-80, 5분)
    pub search_cache: Arc<bookings::SearchCache>,
}

impl Ctx {
    pub fn new(pool: PgPool, crypto: Crypto, ext: Integrations, settings: Settings) -> Self {
        Ctx {
            pool,
            crypto: Arc::new(crypto),
            ext,
            settings: Arc::new(settings),
            search_cache: Arc::default(),
        }
    }
}

/// 업무 오류 — api가 HTTP 상태·코드로 바꾼다 (05-api §1 오류 코드)
#[derive(Debug, thiserror::Error)]
pub enum ProcessError {
    /// (HTTP 상태, 코드, 사용자 문구)
    #[error("{1}: {2}")]
    Rule(u16, &'static str, String),
    /// 410 `LINK_GONE` 쿠폰 링크 무효 (BR-24). (사유 reissued · revoked · cancelled, 사용자 문구)
    #[error("LINK_GONE {0}: {1}")]
    LinkGone(&'static str, String),
    #[error(transparent)]
    Db(#[from] sqlx::Error),
    #[error(transparent)]
    External(#[from] integrations::IntegrationError),
    #[error(transparent)]
    Other(#[from] anyhow::Error),
}

impl ProcessError {
    pub fn rule(status: u16, code: &'static str, msg: impl Into<String>) -> Self {
        ProcessError::Rule(status, code, msg.into())
    }
}

pub type PResult<T> = Result<T, ProcessError>;
