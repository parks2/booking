use super::*;
use crate::IntegrationError;

/// 업체 계약 전 운영용: 조회하지 않고 "직접 확인 필요"를 돌려준다.
/// 운영자가 통장 사본·은행 앱으로 확인한 결과를 기록한다 (환불: 직접 확인 기록, 정산 계좌: 확인 체크).
pub const PROVIDER: &str = "manual";
pub const MANUAL_REQUIRED: &str = "MANUAL_REQUIRED";

#[derive(Default)]
pub struct ManualAccountVerifier;

#[async_trait]
impl AccountVerifier for ManualAccountVerifier {
    fn info(&self) -> AdapterInfo {
        AdapterInfo {
            provider: PROVIDER,
            api_version: "manual-1",
        }
    }
    async fn verify_holder(&self, _q: &HolderQuery) -> Result<HolderResult> {
        Err(IntegrationError::permanent(
            PROVIDER,
            MANUAL_REQUIRED,
            "예금주 조회 업체가 없어 운영자가 직접 확인해야 해요",
        ))
    }
}
