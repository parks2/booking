use super::*;
use crate::IntegrationError;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::sync::Mutex;

const PROVIDER: &str = "mock_vendor";

/// 거래 ID로 쿠폰번호를 결정적으로 만든다 (같은 거래 ID → 같은 번호)
#[derive(Default)]
pub struct MockVendor {
    coupons: Mutex<HashMap<String, (IssuedCoupon, VendorCouponStatus)>>,
    fail_issue: Mutex<u32>,
}

impl MockVendor {
    pub fn new() -> Self {
        Self::default()
    }
    /// 다음 n번 발급을 Retryable 오류로
    pub fn fail_next_issues(&self, n: u32) {
        *self.fail_issue.lock().unwrap() = n;
    }
    /// 매장에서 사용된 것처럼
    pub fn mark_used(&self, tr_id: &str) {
        if let Some(c) = self.coupons.lock().unwrap().get_mut(tr_id) {
            c.1 = VendorCouponStatus::Used;
        }
    }
}

#[async_trait]
impl CouponVendor for MockVendor {
    fn info(&self) -> AdapterInfo {
        AdapterInfo {
            provider: PROVIDER,
            api_version: "mock-1",
        }
    }

    async fn issue(&self, req: &IssueRequest) -> Result<IssuedCoupon> {
        {
            let mut f = self.fail_issue.lock().unwrap();
            if *f > 0 {
                *f -= 1;
                return Err(IntegrationError::retryable(
                    PROVIDER,
                    "VENDOR_BUSY",
                    "mock busy",
                ));
            }
        }
        if req.goods_code.is_empty() {
            return Err(IntegrationError::permanent(
                PROVIDER,
                "NO_GOODS",
                "상품 코드 없음",
            ));
        }
        let mut map = self.coupons.lock().unwrap();
        let c = map
            .entry(req.tr_id.clone())
            .or_insert_with(|| {
                let digest = Sha256::digest(req.tr_id.as_bytes());
                let n = u64::from_be_bytes(digest[..8].try_into().unwrap()) % 1_000_000_000_000;
                let valid = (chrono::Utc::now() + chrono::Duration::days(365)).date_naive();
                (
                    IssuedCoupon {
                        code: format!("{n:012}"),
                        valid_until: valid,
                    },
                    VendorCouponStatus::Unused,
                )
            })
            .0
            .clone();
        Ok(c)
    }

    async fn find(&self, tr_id: &str) -> Result<Option<(IssuedCoupon, VendorCouponStatus)>> {
        Ok(self.coupons.lock().unwrap().get(tr_id).cloned())
    }

    async fn cancel(&self, tr_id: &str) -> Result<CancelOutcome> {
        let mut map = self.coupons.lock().unwrap();
        let c = map
            .get_mut(tr_id)
            .ok_or_else(|| IntegrationError::permanent(PROVIDER, "NOT_FOUND", "거래 없음"))?;
        match c.1 {
            VendorCouponStatus::Used => Ok(CancelOutcome::AlreadyUsed),
            _ => {
                c.1 = VendorCouponStatus::Cancelled;
                Ok(CancelOutcome::Cancelled)
            }
        }
    }

    async fn extend(&self, tr_id: &str, until: NaiveDate) -> Result<NaiveDate> {
        let mut map = self.coupons.lock().unwrap();
        let c = map
            .get_mut(tr_id)
            .ok_or_else(|| IntegrationError::permanent(PROVIDER, "NOT_FOUND", "거래 없음"))?;
        c.0.valid_until = until;
        Ok(until)
    }
}
