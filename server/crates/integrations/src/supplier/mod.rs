//! 숙소·렌터카 공급사 (07-booking.md §3 BookingSupplier). 1단계 시작은 mock만 있다.
//! ONDA·렌터카 어댑터는 계약·연동 심사 후 이 trait을 구현한다. 직접 계약 숙소(`DirectSupplier`)는
//! 우리 DB 재고를 쓰므로 외부 연동이 아니라 infra에서 같은 trait을 구현한다.
mod mock;

pub use mock::MockSupplier;

use crate::{AdapterInfo, Result};
use async_trait::async_trait;
use chrono::{DateTime, Utc};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SupplierKind {
    Stay,
    Car,
}

/// 공급사마다 다른 기능 — 업무 코드는 이 값을 보고 흐름을 고른다
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Capabilities {
    /// 결제 전 재고 잡기(hold)를 지원
    pub supports_hold: bool,
    /// 예약 요청 즉시 확정 (false면 확정 대기 → 웹훅·조회)
    pub instant_confirm: bool,
}

#[derive(Debug, Clone)]
pub struct SearchQuery {
    pub region: Option<String>,
    pub start_at: DateTime<Utc>,
    pub end_at: DateTime<Utc>,
    pub guests: i16,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CancelRule {
    /// 이 시각까지 취소하면
    pub until: DateTime<Utc>,
    /// 환불 비율 (bps)
    pub refund_bps: i32,
}

#[derive(Debug, Clone)]
pub struct Offer {
    /// 공급사 상품·요금 식별자 (`booking_quotes.offer_ref`)
    pub offer_ref: String,
    pub item_name: String,
    pub option_name: String,
    pub amount: i64,
}

#[derive(Debug, Clone)]
pub struct Quote {
    pub offer_ref: String,
    pub item_name: String,
    pub option_name: String,
    pub start_at: DateTime<Utc>,
    pub end_at: DateTime<Utc>,
    pub guests: i16,
    /// 세금·수수료 포함 총액
    pub amount: i64,
    pub net_cost: Option<i64>,
    pub cancel_policy: Vec<CancelRule>,
    pub hold_ref: Option<String>,
}

#[derive(Debug, Clone)]
pub struct Guest {
    pub name: String,
    /// 숫자만
    pub phone: String,
    pub driver_birth_year: Option<i16>,
}

#[derive(Debug, Clone)]
pub struct BookRequest {
    /// 멱등키 = bookings.id (BR-83)
    pub booking_id: String,
    pub quote: Quote,
    pub guest: Guest,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SupplierBookingStatus {
    Confirmed,
    Pending,
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SupplierBooking {
    pub supplier_ref: String,
    pub status: SupplierBookingStatus,
}

#[async_trait]
pub trait BookingSupplier: Send + Sync {
    fn info(&self) -> AdapterInfo;
    fn kind(&self) -> SupplierKind;
    fn capabilities(&self) -> Capabilities;
    async fn search(&self, q: &SearchQuery) -> Result<Vec<Offer>>;
    /// 결제 직전 재확인 견적 (BR-82). 금액이 바뀌었을 수 있다
    async fn quote(&self, offer_ref: &str, q: &SearchQuery) -> Result<Quote>;
    async fn book(&self, req: &BookRequest) -> Result<SupplierBooking>;
    /// 예약 요청 타임아웃 뒤 우리 멱등키로 찾기
    async fn find_by_ref(&self, booking_id: &str) -> Result<Option<SupplierBooking>>;
    async fn cancel(&self, supplier_ref: &str) -> Result<SupplierBooking>;
}
