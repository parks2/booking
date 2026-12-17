//! 쿠폰 벤더 (기프티쇼 비즈 등). 계약 전이라 1단계 시작은 mock만 있다 (03-architecture §5: 9주차까지 mock).
//! 실제 벤더 어댑터는 이 trait을 구현해 `Integrations::vendors`에 벤더 코드(`vendors.code`)로 등록한다.
mod mock;

pub use mock::MockVendor;

use crate::{AdapterInfo, Result};
use async_trait::async_trait;
use chrono::NaiveDate;

#[derive(Debug, Clone)]
pub struct IssueRequest {
    /// 멱등키 = 쿠폰 ID에서 만든 거래 ID (BR-21). 같은 값으로 다시 부르면 같은 쿠폰이 와야 한다
    pub tr_id: String,
    pub goods_code: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IssuedCoupon {
    /// 쿠폰번호(PIN). DB에는 암호문·해시로만 저장
    pub code: String,
    /// 벤더가 준 유효기간 (R-14)
    pub valid_until: NaiveDate,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VendorCouponStatus {
    Unused,
    Used,
    Cancelled,
    Expired,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CancelOutcome {
    Cancelled,
    /// 이미 사용돼 취소할 수 없다 (BR-40·42: `failed_used`)
    AlreadyUsed,
}

#[async_trait]
pub trait CouponVendor: Send + Sync {
    fn info(&self) -> AdapterInfo;
    async fn issue(&self, req: &IssueRequest) -> Result<IssuedCoupon>;
    /// 거래 ID로 조회. 발급된 적 없으면 `None` (발급 타임아웃 뒤 확인용)
    async fn find(&self, tr_id: &str) -> Result<Option<(IssuedCoupon, VendorCouponStatus)>>;
    async fn cancel(&self, tr_id: &str) -> Result<CancelOutcome>;
    async fn extend(&self, tr_id: &str, until: NaiveDate) -> Result<NaiveDate>;
}
