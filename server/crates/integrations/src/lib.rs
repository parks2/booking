//! 외부 연동 어댑터 (03-architecture §1 외부 서비스).
//!
//! 호환성 원칙
//! - 업무 코드는 이 크레이트의 **trait만** 안다. 업체가 바뀌면 trait 구현만 새로 만들고 설정으로 고른다.
//! - 모든 오류는 [`IntegrationError`]의 세 종류로 나눈다. 호출한 쪽은 종류만 보고 재시도·조회·포기를 정한다.
//!   (`Unknown` = 요청이 상대에게 갔는지 모름 → 반드시 조회 후 재시도)
//! - 상태를 바꾸는 호출은 모두 우리 쪽 멱등키를 받는다. 같은 키로 다시 불러도 결과가 한 번만 생겨야 한다.
//! - 각 어댑터는 [`AdapterInfo`]로 업체 이름과 API 버전을 밝힌다. 업체 API 버전이 바뀌면 새 버전 어댑터를 나란히 두고 설정으로 옮긴다.
//! - `contract` 모듈의 계약 테스트를 모든 구현이 통과해야 한다 (mock과 실제 HTTP 클라이언트 모두).
pub mod bank;
pub mod config;
pub mod contract;
pub mod error;
pub mod messaging;
pub mod payment;
pub mod storage;
pub mod supplier;
pub mod voucher;
pub mod webhook;

mod http;

pub use config::Integrations;
pub use error::{ErrorKind, IntegrationError, Result};

/// 어댑터 식별 정보 — 로그·DB(`payments.provider`, `notifications.provider`)에 남긴다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AdapterInfo {
    pub provider: &'static str,
    pub api_version: &'static str,
}
