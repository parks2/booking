//! 설정으로 어댑터를 고른다. 업체를 바꾸거나 새 API 버전으로 옮길 때 코드 대신 환경 변수를 바꾼다.
//!
//! | 변수 | 값 |
//! |---|---|
//! | `PAYMENT_PROVIDER` | `mock`(기본) · `toss` (+ `TOSS_SECRET_KEY`, `TOSS_BASE_URL`) |
//! | `MESSAGING_PROVIDER` | `mock`(기본) · `solapi` (+ `SOLAPI_API_KEY`, `SOLAPI_API_SECRET`, `SOLAPI_SENDER`, `SOLAPI_PF_ID`, `SOLAPI_BASE_URL`) |
//! | `STORAGE_PROVIDER` | `local`(기본, + `STORAGE_DIR`=`var/storage`, `STORAGE_PUBLIC_URL`=`/files`(api 기준 상대 주소)) · `s3` (+ `S3_ENDPOINT`, `S3_REGION`, `S3_BUCKET`, `S3_ACCESS_KEY_ID`, `S3_SECRET_ACCESS_KEY`, `S3_PATH_STYLE`, `STORAGE_PUBLIC_URL`) · `memory` |
//! | `ACCOUNT_VERIFY_PROVIDER` | `mock`(기본) · `manual`(업체 계약 전: 운영자가 통장 사본으로 직접 확인). 예금주 조회 업체 계약 후 추가 (BR-42) |
//! | 쿠폰 벤더 | `vendors.code`별 등록. 계약 전에는 `mock`만 |
//! | 공급사 | `suppliers.code`별 등록. 계약 전에는 `mock_stay`, `mock_car`만 |
//!
//! 결제·발송·예금주 확인이 mock이면 `APP_ENV=local`이거나 `ALLOW_MOCK_INTEGRATIONS=true`일 때만 시작한다.
//! mock 결제는 모든 승인·취소를 통과시키므로, 설정을 빠뜨린 운영 배포가 돈 없이 쿠폰을 내주지 않게 막는다.
use crate::bank::{AccountVerifier, ManualAccountVerifier, MockAccountVerifier};
use crate::messaging::{Messenger, MockMessenger, Solapi};
use crate::payment::{MockPayments, PaymentGateway, TossPayments};
use crate::storage::{LocalStore, MemoryStore, ObjectStore, S3Config, S3Store};
use crate::supplier::{BookingSupplier, Capabilities, MockSupplier, SupplierKind};
use crate::voucher::{CouponVendor, MockVendor};
use std::collections::HashMap;
use std::sync::Arc;

#[derive(Clone)]
pub struct Integrations {
    pub payments: Arc<dyn PaymentGateway>,
    pub messenger: Arc<dyn Messenger>,
    pub storage: Arc<dyn ObjectStore>,
    /// 예금주 확인 (계좌 환불)
    pub accounts: Arc<dyn AccountVerifier>,
    vendors: HashMap<String, Arc<dyn CouponVendor>>,
    suppliers: HashMap<String, Arc<dyn BookingSupplier>>,
}

#[derive(Debug, thiserror::Error)]
#[error("외부 연동 설정 오류: {0}")]
pub struct ConfigError(String);

fn var(name: &str) -> Result<String, ConfigError> {
    std::env::var(name).map_err(|_| ConfigError(format!("{name} 환경 변수가 필요해요")))
}

/// 운영은 서버가 여러 대라 로컬 폴더 저장소를 쓸 수 없고, 화면 주소는 https CDN이어야 한다
pub fn check_production_storage(provider: &str, public_url: &str) -> Result<(), ConfigError> {
    if provider != "s3" {
        return Err(ConfigError(format!(
            "운영(production)에서는 STORAGE_PROVIDER=s3 만 쓸 수 있어요 (지금 {provider}). 서버가 여러 대라 로컬 폴더에 둔 사진은 다른 서버에서 안 보여요"
        )));
    }
    if !public_url.starts_with("https://") {
        return Err(ConfigError(
            "운영(production)에서는 STORAGE_PUBLIC_URL이 https CDN 주소여야 해요".into(),
        ));
    }
    Ok(())
}

impl Integrations {
    pub fn builder() -> IntegrationsBuilder {
        IntegrationsBuilder::default()
    }

    /// 모두 mock — 로컬 개발·테스트
    pub fn mock() -> Self {
        Self::builder().build()
    }

    /// mock으로 정해진 돈·개인정보 관련 연동 (변수가 없으면 mock)
    fn mock_providers(get: impl Fn(&str) -> Option<String>) -> Vec<&'static str> {
        [
            "PAYMENT_PROVIDER",
            "MESSAGING_PROVIDER",
            "ACCOUNT_VERIFY_PROVIDER",
        ]
        .into_iter()
        .filter(|k| get(k).as_deref().unwrap_or("mock") == "mock")
        .collect()
    }

    pub fn from_env() -> Result<Self, ConfigError> {
        let mocks = Self::mock_providers(|k| std::env::var(k).ok());
        let local = std::env::var("APP_ENV").as_deref() == Ok("local");
        let allowed = std::env::var("ALLOW_MOCK_INTEGRATIONS").as_deref() == Ok("true");
        if !mocks.is_empty() && !local && !allowed {
            return Err(ConfigError(format!(
                "{}가 mock이에요. 운영에서는 실제 업체를 설정하고, 내부 테스트 서버라면 ALLOW_MOCK_INTEGRATIONS=true로 시작해 주세요",
                mocks.join(", ")
            )));
        }
        let mut b = Self::builder();
        match std::env::var("PAYMENT_PROVIDER")
            .as_deref()
            .unwrap_or("mock")
        {
            "mock" => {}
            "toss" => {
                let base = std::env::var("TOSS_BASE_URL")
                    .unwrap_or_else(|_| "https://api.tosspayments.com".into());
                b = b.payments(Arc::new(TossPayments::new(base, &var("TOSS_SECRET_KEY")?)));
            }
            other => {
                return Err(ConfigError(format!(
                    "PAYMENT_PROVIDER={other} 는 지원하지 않아요"
                )))
            }
        }
        match std::env::var("MESSAGING_PROVIDER")
            .as_deref()
            .unwrap_or("mock")
        {
            "mock" => {}
            "solapi" => {
                let base = std::env::var("SOLAPI_BASE_URL")
                    .unwrap_or_else(|_| "https://api.solapi.com".into());
                b = b.messenger(Arc::new(Solapi::new(
                    base,
                    &var("SOLAPI_API_KEY")?,
                    &var("SOLAPI_API_SECRET")?,
                    &var("SOLAPI_SENDER")?,
                    &var("SOLAPI_PF_ID")?,
                )));
            }
            other => {
                return Err(ConfigError(format!(
                    "MESSAGING_PROVIDER={other} 는 지원하지 않아요"
                )))
            }
        }
        match std::env::var("ACCOUNT_VERIFY_PROVIDER")
            .as_deref()
            .unwrap_or("mock")
        {
            "mock" => {}
            // 예금주 조회 업체 계약 전: 운영자가 직접 확인해 기록한다
            "manual" => b = b.accounts(Arc::new(ManualAccountVerifier)),
            other => {
                return Err(ConfigError(format!(
                    "ACCOUNT_VERIFY_PROVIDER={other} 는 지원하지 않아요 (mock · manual)"
                )))
            }
        }
        let public = std::env::var("STORAGE_PUBLIC_URL");
        if std::env::var("APP_ENV").as_deref() == Ok("production") {
            check_production_storage(
                std::env::var("STORAGE_PROVIDER")
                    .as_deref()
                    .unwrap_or("local"),
                public.as_deref().unwrap_or(""),
            )?;
        }
        match std::env::var("STORAGE_PROVIDER")
            .as_deref()
            .unwrap_or("local")
        {
            "memory" => {}
            "local" => {
                b = b.storage(Arc::new(LocalStore::new(
                    std::env::var("STORAGE_DIR").unwrap_or_else(|_| "var/storage".into()),
                    public.as_deref().unwrap_or("/files"),
                )));
            }
            "s3" => {
                b = b.storage(Arc::new(S3Store::new(S3Config {
                    endpoint: var("S3_ENDPOINT")?,
                    region: var("S3_REGION")?,
                    bucket: var("S3_BUCKET")?,
                    access_key_id: var("S3_ACCESS_KEY_ID")?,
                    secret_access_key: var("S3_SECRET_ACCESS_KEY")?,
                    path_style: std::env::var("S3_PATH_STYLE").as_deref() == Ok("true"),
                    public_base_url: var("STORAGE_PUBLIC_URL")?,
                })));
            }
            other => {
                return Err(ConfigError(format!(
                    "STORAGE_PROVIDER={other} 는 지원하지 않아요"
                )))
            }
        }
        Ok(b.build())
    }

    pub fn vendor(&self, code: &str) -> Option<Arc<dyn CouponVendor>> {
        self.vendors.get(code).cloned()
    }

    pub fn supplier(&self, code: &str) -> Option<Arc<dyn BookingSupplier>> {
        self.suppliers.get(code).cloned()
    }
}

#[derive(Default)]
pub struct IntegrationsBuilder {
    payments: Option<Arc<dyn PaymentGateway>>,
    messenger: Option<Arc<dyn Messenger>>,
    storage: Option<Arc<dyn ObjectStore>>,
    accounts: Option<Arc<dyn AccountVerifier>>,
    vendors: HashMap<String, Arc<dyn CouponVendor>>,
    suppliers: HashMap<String, Arc<dyn BookingSupplier>>,
}

impl IntegrationsBuilder {
    pub fn payments(mut self, p: Arc<dyn PaymentGateway>) -> Self {
        self.payments = Some(p);
        self
    }
    pub fn messenger(mut self, m: Arc<dyn Messenger>) -> Self {
        self.messenger = Some(m);
        self
    }
    pub fn storage(mut self, s: Arc<dyn ObjectStore>) -> Self {
        self.storage = Some(s);
        self
    }
    pub fn accounts(mut self, a: Arc<dyn AccountVerifier>) -> Self {
        self.accounts = Some(a);
        self
    }
    pub fn vendor(mut self, code: &str, v: Arc<dyn CouponVendor>) -> Self {
        self.vendors.insert(code.into(), v);
        self
    }
    pub fn supplier(mut self, code: &str, s: Arc<dyn BookingSupplier>) -> Self {
        self.suppliers.insert(code.into(), s);
        self
    }
    pub fn build(mut self) -> Integrations {
        self.vendors
            .entry("mock".into())
            .or_insert_with(|| Arc::new(MockVendor::new()));
        self.suppliers.entry("mock_stay".into()).or_insert_with(|| {
            Arc::new(MockSupplier::new(
                SupplierKind::Stay,
                Capabilities {
                    supports_hold: false,
                    instant_confirm: true,
                },
            ))
        });
        self.suppliers.entry("mock_car".into()).or_insert_with(|| {
            Arc::new(MockSupplier::new(
                SupplierKind::Car,
                Capabilities {
                    supports_hold: false,
                    instant_confirm: false,
                },
            ))
        });
        Integrations {
            payments: self
                .payments
                .unwrap_or_else(|| Arc::new(MockPayments::for_local())),
            messenger: self
                .messenger
                .unwrap_or_else(|| Arc::new(MockMessenger::new())),
            storage: self
                .storage
                .unwrap_or_else(|| Arc::new(MemoryStore::default())),
            accounts: self
                .accounts
                .unwrap_or_else(|| Arc::new(MockAccountVerifier::new())),
            vendors: self.vendors,
            suppliers: self.suppliers,
        }
    }
}

#[cfg(test)]
mod guard_tests {
    use super::{check_production_storage, Integrations};

    #[test]
    fn production_storage_must_be_s3_behind_https() {
        assert!(check_production_storage("local", "https://cdn.example.com").is_err());
        assert!(check_production_storage("s3", "http://cdn.example.com").is_err());
        assert!(check_production_storage("s3", "").is_err());
        assert!(check_production_storage("s3", "https://cdn.example.com").is_ok());
    }

    #[test]
    fn mock_providers_default_to_mock() {
        let none = Integrations::mock_providers(|_| None);
        assert_eq!(
            none,
            [
                "PAYMENT_PROVIDER",
                "MESSAGING_PROVIDER",
                "ACCOUNT_VERIFY_PROVIDER"
            ]
        );
        let real = Integrations::mock_providers(|k| match k {
            "PAYMENT_PROVIDER" => Some("toss".into()),
            "MESSAGING_PROVIDER" => Some("solapi".into()),
            _ => None,
        });
        assert_eq!(real, ["ACCOUNT_VERIFY_PROVIDER"]);
    }
}
