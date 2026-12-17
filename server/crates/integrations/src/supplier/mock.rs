use super::*;
use crate::IntegrationError;
use std::collections::HashMap;
use std::sync::Mutex;

const PROVIDER: &str = "mock_supplier";

pub struct MockSupplier {
    kind: SupplierKind,
    caps: Capabilities,
    bookings: Mutex<HashMap<String, SupplierBooking>>, // booking_id → 예약
    /// 다음 견적 금액에 더할 값 (가격 변동 흉내, BR-82)
    price_drift: Mutex<i64>,
}

impl MockSupplier {
    pub fn new(kind: SupplierKind, caps: Capabilities) -> Self {
        MockSupplier {
            kind,
            caps,
            bookings: Mutex::default(),
            price_drift: Mutex::new(0),
        }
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
        let mut map = self.bookings.lock().unwrap();
        let b = map
            .entry(req.booking_id.clone())
            .or_insert_with(|| SupplierBooking {
                supplier_ref: format!("MS{}", req.booking_id.replace('-', "")[..10].to_uppercase()),
                status: if self.caps.instant_confirm {
                    SupplierBookingStatus::Confirmed
                } else {
                    SupplierBookingStatus::Pending
                },
            });
        Ok(b.clone())
    }

    async fn find_by_ref(&self, booking_id: &str) -> Result<Option<SupplierBooking>> {
        Ok(self.bookings.lock().unwrap().get(booking_id).cloned())
    }

    async fn cancel(&self, supplier_ref: &str) -> Result<SupplierBooking> {
        let mut map = self.bookings.lock().unwrap();
        let b = map
            .values_mut()
            .find(|b| b.supplier_ref == supplier_ref)
            .ok_or_else(|| IntegrationError::permanent(PROVIDER, "NOT_FOUND", "예약 없음"))?;
        b.status = SupplierBookingStatus::Cancelled;
        Ok(b.clone())
    }
}
