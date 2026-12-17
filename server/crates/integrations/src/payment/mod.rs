//! 결제(PG). 1단계 구현: 토스페이먼츠, mock.

mod toss;

pub mod mock;
pub use mock::MockPayments;
pub use toss::TossPayments;

use crate::{AdapterInfo, Result};
use async_trait::async_trait;
use chrono::{DateTime, Utc};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaymentStatus {
    /// 결제창만 열렸거나 승인 전
    Pending,
    /// 승인 완료
    Done,
    PartiallyCancelled,
    Cancelled,
    /// 승인 실패·만료
    Failed,
}

#[derive(Debug, Clone)]
pub struct PaymentResult {
    pub payment_key: String,
    pub order_no: String,
    pub status: PaymentStatus,
    pub total_amount: i64,
    pub balance_amount: i64,
    pub method: Option<String>,
    pub approved_at: Option<DateTime<Utc>>,
    /// 업체 원문 (카드번호는 업체가 마스킹해서 준다). `payments.raw_response`에 저장
    pub raw: serde_json::Value,
}

#[derive(Debug, Clone)]
pub struct ConfirmRequest {
    pub payment_key: String,
    pub order_no: String,
    pub amount: i64,
    /// 같은 주문은 같은 키 → 업체가 두 번 승인하지 않는다
    pub idempotency_key: String,
}

#[derive(Debug, Clone)]
pub struct CancelRequest {
    pub payment_key: String,
    /// 부분취소 금액
    pub amount: i64,
    pub reason: String,
    /// `refunds.pg_idempotency_key`
    pub idempotency_key: String,
}

#[derive(Debug, Clone)]
pub struct CancelResult {
    /// 업체 취소 거래 키 (`refunds.pg_transaction_key`)
    pub transaction_key: String,
    pub cancelled_amount: i64,
    pub balance_amount: i64,
    pub raw: serde_json::Value,
}

#[async_trait]
pub trait PaymentGateway: Send + Sync {
    fn info(&self) -> AdapterInfo;
    /// 결제 승인. `Unknown` 오류면 [`find_by_order`](Self::find_by_order)로 확인한다 (BR-07)
    async fn confirm(&self, req: &ConfirmRequest) -> Result<PaymentResult>;
    /// 주문번호로 결제 조회. 결제가 없으면 `None`
    async fn find_by_order(&self, order_no: &str) -> Result<Option<PaymentResult>>;
    /// (부분)취소
    async fn cancel(&self, req: &CancelRequest) -> Result<CancelResult>;
}
