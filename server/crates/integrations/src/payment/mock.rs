//! 개발·테스트용 PG. 결제창 없이 `confirm`이 곧바로 승인한다. 장애를 흉내 낼 수 있다.
use super::*;
use crate::{error::ErrorKind, IntegrationError};
use std::collections::{HashMap, VecDeque};
use std::sync::Mutex;

const PROVIDER: &str = "mock_pg";

#[derive(Default)]
pub struct MockPayments {
    payments: Mutex<HashMap<String, PaymentResult>>, // order_no → 결과
    cancels: Mutex<HashMap<String, CancelResult>>,   // idempotency key → 결과
    faults: Mutex<VecDeque<Fault>>,
    /// 로컬 실행용: api와 worker가 다른 프로세스라 승인 기록을 공유하지 못한다.
    /// 모르는 결제 키의 취소도 받아 준다(잔액은 확인하지 않음). 테스트는 엄격한 `new()`를 쓴다
    accept_unknown_cancel: bool,
}

/// 다음 호출에 넣을 장애
#[derive(Debug, Clone)]
pub enum Fault {
    /// 오류를 돌려준다 (요청은 처리하지 않음)
    Error(ErrorKind, &'static str),
    /// 승인은 해 놓고 응답만 잃어버린다 (타임아웃 흉내) → 조회하면 승인돼 있다
    ProcessThenTimeout,
}

impl MockPayments {
    pub fn new() -> Self {
        Self::default()
    }

    /// `from_env`(로컬·개발 서버)용. 다른 프로세스가 승인한 결제도 취소할 수 있다
    pub fn for_local() -> Self {
        MockPayments {
            accept_unknown_cancel: true,
            ..Self::default()
        }
    }

    pub fn push_fault(&self, f: Fault) {
        self.faults.lock().unwrap().push_back(f);
    }

    fn next_fault(&self) -> Option<Fault> {
        self.faults.lock().unwrap().pop_front()
    }
}

#[async_trait]
impl PaymentGateway for MockPayments {
    fn info(&self) -> AdapterInfo {
        AdapterInfo {
            provider: PROVIDER,
            api_version: "mock-1",
        }
    }

    async fn confirm(&self, req: &ConfirmRequest) -> Result<PaymentResult> {
        let fault = self.next_fault();
        if let Some(Fault::Error(kind, code)) = fault {
            return Err(IntegrationError::new(kind, PROVIDER, code, "mock fault"));
        }
        if req.amount <= 0 {
            return Err(IntegrationError::permanent(
                PROVIDER,
                "INVALID_AMOUNT",
                "금액 오류",
            ));
        }
        let result = {
            let mut map = self.payments.lock().unwrap();
            if let Some(existing) = map.get(&req.order_no) {
                if existing.payment_key != req.payment_key || existing.total_amount != req.amount {
                    return Err(IntegrationError::permanent(
                        PROVIDER,
                        "ALREADY_PROCESSED_PAYMENT",
                        "이미 처리된 결제",
                    ));
                }
                existing.clone()
            } else {
                let r = PaymentResult {
                    payment_key: req.payment_key.clone(),
                    order_no: req.order_no.clone(),
                    status: PaymentStatus::Done,
                    total_amount: req.amount,
                    balance_amount: req.amount,
                    method: Some("카드".into()),
                    approved_at: Some(Utc::now()),
                    raw: serde_json::json!({ "mock": true, "orderId": req.order_no, "totalAmount": req.amount }),
                };
                map.insert(req.order_no.clone(), r.clone());
                r
            }
        };
        if matches!(fault, Some(Fault::ProcessThenTimeout)) {
            return Err(IntegrationError::unknown(
                PROVIDER,
                "TIMEOUT",
                "응답 없음 (mock)",
            ));
        }
        Ok(result)
    }

    async fn find_by_order(&self, order_no: &str) -> Result<Option<PaymentResult>> {
        if let Some(Fault::Error(kind, code)) = self.next_fault() {
            return Err(IntegrationError::new(kind, PROVIDER, code, "mock fault"));
        }
        Ok(self.payments.lock().unwrap().get(order_no).cloned())
    }

    async fn cancel(&self, req: &CancelRequest) -> Result<CancelResult> {
        if let Some(Fault::Error(kind, code)) = self.next_fault() {
            return Err(IntegrationError::new(kind, PROVIDER, code, "mock fault"));
        }
        if let Some(done) = self.cancels.lock().unwrap().get(&req.idempotency_key) {
            return Ok(done.clone());
        }
        let mut map = self.payments.lock().unwrap();
        let Some(p) = map.values_mut().find(|p| p.payment_key == req.payment_key) else {
            if self.accept_unknown_cancel && req.amount > 0 {
                let r = CancelResult {
                    transaction_key: format!("mock_tx_{}", req.idempotency_key),
                    cancelled_amount: req.amount,
                    balance_amount: 0,
                    raw: serde_json::json!({ "mock": true, "unknownPayment": true }),
                };
                self.cancels
                    .lock()
                    .unwrap()
                    .insert(req.idempotency_key.clone(), r.clone());
                return Ok(r);
            }
            return Err(IntegrationError::permanent(
                PROVIDER,
                "NOT_FOUND_PAYMENT",
                "결제 없음",
            ));
        };
        if req.amount <= 0 || req.amount > p.balance_amount {
            return Err(IntegrationError::permanent(
                PROVIDER,
                "INVALID_CANCEL_AMOUNT",
                "취소 금액 오류",
            ));
        }
        p.balance_amount -= req.amount;
        p.status = if p.balance_amount == 0 {
            PaymentStatus::Cancelled
        } else {
            PaymentStatus::PartiallyCancelled
        };
        let r = CancelResult {
            transaction_key: format!("mock_tx_{}", req.idempotency_key),
            cancelled_amount: req.amount,
            balance_amount: p.balance_amount,
            raw: serde_json::json!({ "mock": true }),
        };
        self.cancels
            .lock()
            .unwrap()
            .insert(req.idempotency_key.clone(), r.clone());
        Ok(r)
    }
}
