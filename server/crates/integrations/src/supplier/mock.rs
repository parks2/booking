use super::*;
use crate::{ErrorKind, IntegrationError};
use std::collections::{HashMap, VecDeque};
use std::sync::Mutex;

/// 테스트용 장애 (07 §5: 지연·거절·타임아웃 후 실제 확정·가격 변동·공급사 취소)
#[derive(Debug, Clone)]
pub enum SupplierFault {
    /// 다음 예약 요청을 거절 (영구 오류)
    Reject,
    /// 예약은 됐는데 응답이 끊김 (Unknown)
    BookThenTimeout,
    /// 다음 예약·취소 요청에서 이 종류의 오류
    Error(ErrorKind),
}

const PROVIDER: &str = "mock_supplier";

pub struct MockSupplier {
    kind: SupplierKind,
    caps: Capabilities,
    bookings: Mutex<HashMap<String, SupplierBooking>>, // booking_id → 예약
    /// 다음 견적 금액에 더할 값 (가격 변동 흉내, BR-82)
    price_drift: Mutex<i64>,
    faults: Mutex<VecDeque<SupplierFault>>,
    book_calls: Mutex<usize>,
    /// 웹훅 서명 비밀값 (실제 공급사는 계약 때 받는 값)
    webhook_secret: Vec<u8>,
}

/// mock 공급사의 기본 웹훅 비밀값 (개발·테스트 전용)
pub const MOCK_WEBHOOK_SECRET: &[u8] = b"mock-supplier-webhook-secret";

impl MockSupplier {
    pub fn new(kind: SupplierKind, caps: Capabilities) -> Self {
        MockSupplier {
            kind,
            caps,
            bookings: Mutex::default(),
            price_drift: Mutex::new(0),
            faults: Mutex::default(),
            book_calls: Mutex::new(0),
            webhook_secret: MOCK_WEBHOOK_SECRET.to_vec(),
        }
    }

    /// 이 mock에 보낼 웹훅의 서명 헤더 (지금 시각)
    pub fn webhook_headers(&self, body: &[u8]) -> Vec<(String, String)> {
        crate::webhook::signed_headers(&self.webhook_secret, body, chrono::Utc::now().timestamp())
    }
    pub fn push_fault(&self, f: SupplierFault) {
        self.faults.lock().unwrap().push_back(f);
    }
    /// 공급사 쪽에서 예약을 취소한 상황 (오버부킹 등, BR-87)
    pub fn cancel_by_supplier(&self, booking_id: &str) {
        if let Some(b) = self.bookings.lock().unwrap().get_mut(booking_id) {
            b.status = SupplierBookingStatus::Cancelled;
        }
    }
    /// 확정 대기 예약을 확정 (수동 확정 공급사 흉내)
    pub fn confirm_pending(&self, booking_id: &str) {
        if let Some(b) = self.bookings.lock().unwrap().get_mut(booking_id) {
            b.status = SupplierBookingStatus::Confirmed;
        }
    }
    /// book 호출 횟수 (중복 예약 요청 확인용)
    pub fn book_calls(&self) -> usize {
        *self.book_calls.lock().unwrap()
    }
    fn next_fault(&self) -> Option<SupplierFault> {
        self.faults.lock().unwrap().pop_front()
    }
    pub fn set_price_drift(&self, won: i64) {
        *self.price_drift.lock().unwrap() = won;
    }
    fn nights(q: &SearchQuery) -> i64 {
        ((q.end_at - q.start_at).num_hours() as f64 / 24.0)
            .ceil()
            .max(1.0) as i64
    }
}

#[async_trait]
impl BookingSupplier for MockSupplier {
    fn info(&self) -> AdapterInfo {
        AdapterInfo {
            provider: PROVIDER,
            api_version: "mock-1",
        }
    }
    fn kind(&self) -> SupplierKind {
        self.kind
    }
    fn capabilities(&self) -> Capabilities {
        self.caps
    }

    async fn search(&self, q: &SearchQuery) -> Result<Vec<Offer>> {
        let n = Self::nights(q);
        let (item, options) = match self.kind {
            SupplierKind::Stay => (
                "속초 바다뷰 호텔",
                [("오션뷰 더블", 128_000), ("패밀리 트윈", 158_000)],
            ),
            SupplierKind::Car => (
                "제주 OO렌터카",
                [("아반떼 CN7", 39_000), ("카니발", 89_000)],
            ),
        };
        Ok(options
            .iter()
            .map(|(opt, price)| Offer {
                offer_ref: format!("mock:{opt}"),
                item_name: item.into(),
                option_name: (*opt).into(),
                amount: price * n,
            })
            .collect())
    }

    async fn quote(&self, offer_ref: &str, q: &SearchQuery) -> Result<Quote> {
        let offer = self
            .search(q)
            .await?
            .into_iter()
            .find(|o| o.offer_ref == offer_ref)
            .ok_or_else(|| IntegrationError::permanent(PROVIDER, "SOLD_OUT", "판매 종료"))?;
        let amount = offer.amount + *self.price_drift.lock().unwrap();
        Ok(Quote {
            offer_ref: offer.offer_ref,
            item_name: offer.item_name,
            option_name: offer.option_name,
            start_at: q.start_at,
            end_at: q.end_at,
            guests: q.guests,
            amount,
            net_cost: Some(amount * 85 / 100),
            cancel_policy: vec![
                CancelRule {
                    until: q.start_at - chrono::Duration::days(3),
                    refund_bps: 10_000,
                },
                CancelRule {
                    until: q.start_at - chrono::Duration::days(1),
                    refund_bps: 5_000,
                },
            ],
            hold_ref: None,
        })
    }

    async fn book(&self, req: &BookRequest) -> Result<SupplierBooking> {
        *self.book_calls.lock().unwrap() += 1;
        let fault = self.next_fault();
        match &fault {
            Some(SupplierFault::Reject) => {
                return Err(IntegrationError::permanent(
                    PROVIDER,
                    "NO_AVAILABILITY",
                    "객실 없음",
                ))
            }
            Some(SupplierFault::Error(kind)) => {
                return Err(IntegrationError::new(
                    *kind,
                    PROVIDER,
                    "MOCK_ERROR",
                    "일부러 낸 오류",
                ))
            }
            _ => {}
        }
        let mut map = self.bookings.lock().unwrap();
        let b = map
            .entry(req.booking_id.clone())
            .or_insert_with(|| SupplierBooking {
                supplier_ref: format!("MS{}", req.booking_id.replace('-', "").to_uppercase()),
                status: if self.caps.instant_confirm {
                    SupplierBookingStatus::Confirmed
                } else {
                    SupplierBookingStatus::Pending
                },
            });
        let b = b.clone();
        if let Some(SupplierFault::BookThenTimeout) = fault {
            return Err(IntegrationError::new(
                ErrorKind::Unknown,
                PROVIDER,
                "TIMEOUT",
                "응답 없음",
            ));
        }
        Ok(b)
    }

    async fn find_by_ref(&self, booking_id: &str) -> Result<Option<SupplierBooking>> {
        Ok(self.bookings.lock().unwrap().get(booking_id).cloned())
    }

    async fn cancel(&self, supplier_ref: &str) -> Result<SupplierBooking> {
        if let Some(SupplierFault::Error(kind)) = self.next_fault() {
            return Err(IntegrationError::new(
                kind,
                PROVIDER,
                "MOCK_ERROR",
                "일부러 낸 오류",
            ));
        }
        let mut map = self.bookings.lock().unwrap();
        let b = map
            .values_mut()
            .find(|b| b.supplier_ref == supplier_ref)
            .ok_or_else(|| IntegrationError::permanent(PROVIDER, "NOT_FOUND", "예약 없음"))?;
        b.status = SupplierBookingStatus::Cancelled;
        Ok(b.clone())
    }

    /// mock 웹훅 본문: `{"eventKey": "...", "bookingId": "..."}`, 서명은 [`crate::webhook`] 형식 (HMAC·5분 창)
    fn parse_webhook(
        &self,
        headers: &[(String, String)],
        body: &[u8],
    ) -> Result<Option<WebhookEvent>> {
        if let Err(e) = crate::webhook::verify(
            &self.webhook_secret,
            headers,
            body,
            chrono::Utc::now().timestamp(),
        ) {
            return Err(IntegrationError::permanent(
                PROVIDER,
                "BAD_SIGNATURE",
                e.to_string(),
            ));
        }
        let v: serde_json::Value = serde_json::from_slice(body)
            .map_err(|e| IntegrationError::permanent(PROVIDER, "BAD_BODY", e.to_string()))?;
        let get = |k: &str| v.get(k).and_then(|x| x.as_str()).map(str::to_string);
        match (get("eventKey"), get("bookingId")) {
            (Some(event_key), Some(booking_id)) => Ok(Some(WebhookEvent {
                event_key,
                booking_id,
            })),
            _ => Err(IntegrationError::permanent(
                PROVIDER,
                "BAD_BODY",
                "eventKey·bookingId 필요",
            )),
        }
    }
}
