//! 예금주 확인 (BR-42, R-21). 만료 후 환불처럼 계좌로 돌려줄 때, 지급 전에 계좌 주인과 입력한 이름이 같은지 본다.
//! 업체(예금주 조회 API 또는 1원 인증)는 계약 전이라 mock만 있다. 실제 업체는 이 trait을 구현해
//! `Integrations::accounts`로 넣는다 (`ACCOUNT_VERIFY_PROVIDER`).
pub mod manual;
mod mock;

pub use manual::ManualAccountVerifier;
pub use mock::MockAccountVerifier;

use crate::{AdapterInfo, Result};
use async_trait::async_trait;

#[derive(Debug, Clone)]
pub struct HolderQuery {
    /// 금융결제원 은행 코드 3자리 (예: 004 국민)
    pub bank_code: String,
    /// 숫자만
    pub account_no: String,
    pub holder_name: String,
    /// 같은 키로 다시 불러도 조회 1건으로 센다 (과금 업체 대비)
    pub idempotency_key: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HolderResult {
    /// 계좌가 있고 예금주가 같다
    Matched,
    /// 계좌는 있지만 예금주가 다르다
    Mismatch,
    /// 없는 계좌·해지 계좌
    AccountNotFound,
}

#[async_trait]
pub trait AccountVerifier: Send + Sync {
    fn info(&self) -> AdapterInfo;
    async fn verify_holder(&self, q: &HolderQuery) -> Result<HolderResult>;
}
