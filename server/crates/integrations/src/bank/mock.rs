use super::*;
use crate::IntegrationError;
use std::collections::HashMap;
use std::sync::Mutex;

const PROVIDER: &str = "mock_account";

/// 기본은 모두 일치. 로컬에서 다른 결과를 보려면 계좌번호 끝자리로 고른다:
/// `…0000` 예금주 불일치, `…9999` 없는 계좌, `…5555` 업체 장애(재시도 가능)
#[derive(Default)]
pub struct MockAccountVerifier {
    holders: Mutex<HashMap<String, String>>,
    calls: Mutex<Vec<String>>,
}

impl MockAccountVerifier {
    pub fn new() -> Self {
        Self::default()
    }
    /// 이 계좌의 예금주를 정해 둔다 (다른 이름이면 Mismatch)
    pub fn set_holder(&self, bank_code: &str, account_no: &str, holder: &str) {
        self.holders
            .lock()
            .unwrap()
            .insert(format!("{bank_code}:{account_no}"), holder.into());
    }
    /// 지금까지 받은 멱등키
    pub fn calls(&self) -> Vec<String> {
        self.calls.lock().unwrap().clone()
    }
}

#[async_trait]
impl AccountVerifier for MockAccountVerifier {
    fn info(&self) -> AdapterInfo {
        AdapterInfo {
            provider: PROVIDER,
            api_version: "mock-1",
        }
    }

    async fn verify_holder(&self, q: &HolderQuery) -> Result<HolderResult> {
        self.calls.lock().unwrap().push(q.idempotency_key.clone());
        if q.account_no.ends_with("5555") {
            return Err(IntegrationError::retryable(
                PROVIDER,
                "BANK_BUSY",
                "mock 은행 점검",
            ));
        }
        if q.account_no.ends_with("9999") {
            return Ok(HolderResult::AccountNotFound);
        }
        if q.account_no.ends_with("0000") {
            return Ok(HolderResult::Mismatch);
        }
        let key = format!("{}:{}", q.bank_code, q.account_no);
        Ok(match self.holders.lock().unwrap().get(&key) {
            Some(h) if h != q.holder_name.trim() => HolderResult::Mismatch,
            _ => HolderResult::Matched,
        })
    }
}
