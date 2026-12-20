//! 예약 (07-booking.md BR-80~95, 시퀀스 S10~S12): 검색·견적·예약 요청·확정/실패·취소·공급사 쪽 변경
//! 외부 공급사는 `integrations::supplier::BookingSupplier`로만 부르고, 직접 계약 숙소는 `direct`가 맡는다.
use super::{direct, notifications, Ctx, PResult, ProcessError};
use crate::outbox;
use chrono::{DateTime, Duration, NaiveDate, NaiveTime, Utc};
use domain::booking::{self as rules, PolicyRule};
use domain::outbox::Topic;
use integrations::supplier::{
    BookRequest, BookingSupplier, CancelRule, Guest, Offer, Quote, SearchQuery, SupplierBooking,
    SupplierBookingStatus,
};
use integrations::{ErrorKind, IntegrationError};
use serde::Serialize;
use sqlx::{Postgres, Transaction};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Instant;
use uuid::Uuid;

/// API 공급사 숙소 체크인·체크아웃 기본 시각 (공급사가 시각을 주지 않을 때)
const STAY_CHECK_IN: (u32, u32) = (15, 0);
const STAY_CHECK_OUT: (u32, u32) = (11, 0);
const SEARCH_TTL_SECS: u64 = 300;

// ---------------------------------------------------------------- 검색 (BR-80·81)

#[derive(Default)]
pub struct SearchCache {
    inner: Mutex<HashMap<String, (Instant, Vec<Offer>)>>,
}

impl SearchCache {
    fn get(&self, key: &str) -> Option<Vec<Offer>> {
        let map = self.inner.lock().unwrap();
        map.get(key)
            .filter(|(at, _)| at.elapsed().as_secs() < SEARCH_TTL_SECS)
            .map(|(_, v)| v.clone())
    }
    fn put(&self, key: String, v: Vec<Offer>) {
        let mut map = self.inner.lock().unwrap();
        map.retain(|_, (at, _)| at.elapsed().as_secs() < SEARCH_TTL_SECS);
        map.insert(key, (Instant::now(), v));
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Stay,
    Car,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Stay => "stay",
            Kind::Car => "car",
        }
    }
}

/// 일정: 숙소는 날짜, 렌터카는 시각
#[derive(Debug, Clone, Copy)]
pub enum Schedule {
    Stay {
        check_in: NaiveDate,
        check_out: NaiveDate,
    },
    Car {
        pickup_at: DateTime<Utc>,
        return_at: DateTime<Utc>,
    },
}

impl Schedule {
    pub fn kind(&self) -> Kind {
        match self {
            Schedule::Stay { .. } => Kind::Stay,
            Schedule::Car { .. } => Kind::Car,
        }
    }
    fn range(&self) -> (DateTime<Utc>, DateTime<Utc>) {
        match *self {
            Schedule::Stay {
                check_in,
                check_out,
            } => (
                rules::kst_at(
                    check_in,
                    NaiveTime::from_hms_opt(STAY_CHECK_IN.0, STAY_CHECK_IN.1, 0).unwrap(),
                ),
                rules::kst_at(
                    check_out,
                    NaiveTime::from_hms_opt(STAY_CHECK_OUT.0, STAY_CHECK_OUT.1, 0).unwrap(),
                ),
            ),
            Schedule::Car {
                pickup_at,
                return_at,
            } => (pickup_at, return_at),
        }
    }
    fn validate(&self) -> PResult<()> {
        let (start, end) = self.range();
        let today = domain::time::kst_date(Utc::now());
        let bad = match *self {
            Schedule::Stay {
                check_in,
                check_out,
            } => {
                check_in < today || check_out <= check_in || (check_out - check_in).num_days() > 30
            }
            Schedule::Car { .. } => {
                start < Utc::now() || end <= start || (end - start).num_days() > 30
            }
        };
        if bad {
            return Err(ProcessError::rule(
                400,
                "INVALID_DATES",
                "날짜를 확인해 주세요",
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct OfferView {
    /// `{공급사 코드}:{공급사 상품 식별자}` — 견적 요청에 그대로 보낸다
    pub offer_id: String,
    pub supplier: String,
    pub kind: &'static str,
    pub item_name: String,
    pub option_name: String,
    /// 세금·수수료 포함 총액 (BR-81)
    pub amount: i64,
    pub free_cancel_until: Option<DateTime<Utc>>,
}

#[derive(sqlx::FromRow)]
struct SupplierRow {
    id: Uuid,
    code: String,
    mode: String,
    region: Option<String>,
}

/// 숙소·렌터카 검색. 공급사 하나가 실패해도 나머지 결과는 보여 준다
pub async fn search(
    ctx: &Ctx,
    schedule: Schedule,
    region: Option<&str>,
    guests: i16,
) -> PResult<Vec<OfferView>> {
    schedule.validate()?;
    let kind = schedule.kind();
    let suppliers: Vec<SupplierRow> = sqlx::query_as(
        "SELECT s.id, s.code, s.mode, r.code AS region FROM suppliers s
         LEFT JOIN merchants m ON m.id = s.merchant_id LEFT JOIN regions r ON r.id = m.region_id
         WHERE s.kind = $1 AND s.mode IN ('api', 'direct') AND NOT s.is_paused ORDER BY s.code",
    )
    .bind(kind.as_str())
    .fetch_all(&ctx.pool)
    .await?;
    let (start_at, end_at) = schedule.range();
    let mut out = Vec::new();
    for s in suppliers {
        if s.mode == "direct" {
            if region.is_some() && s.region.as_deref() != region {
                continue;
            }
            let Schedule::Stay {
                check_in,
                check_out,
            } = schedule
            else {
                continue;
            };
            for q in direct::search(&ctx.pool, s.id, check_in, check_out, guests).await? {
                out.push(OfferView {
                    offer_id: format!("{}:{}", s.code, q.offer_ref),
                    supplier: s.code.clone(),
                    kind: kind.as_str(),
                    free_cancel_until: rules::free_cancel_until(&q.cancel_policy),
                    item_name: q.item_name,
                    option_name: q.option_name,
                    amount: q.amount,
                });
            }
            continue;
        }
        let Some(adapter) = ctx.ext.supplier(&s.code) else {
            tracing::warn!(supplier = %s.code, "어댑터 없음 — 검색 제외");
            continue;
        };
        let key = format!("{}|{:?}|{}|{}|{}", s.code, region, start_at, end_at, guests);
        let offers = match ctx.search_cache.get(&key) {
            Some(v) => v,
            None => {
                let q = SearchQuery {
                    region: region.map(str::to_string),
                    start_at,
                    end_at,
                    guests,
                };
                match adapter.search(&q).await {
                    Ok(v) => {
                        ctx.search_cache.put(key, v.clone());
                        v
                    }
                    Err(e) => {
                        tracing::warn!(supplier = %s.code, error = %e, "공급사 검색 실패 — 결과에서 제외");
                        continue;
                    }
                }
            }
        };
        out.extend(offers.into_iter().map(|o| OfferView {
            offer_id: format!("{}:{}", s.code, o.offer_ref),
            supplier: s.code.clone(),
            kind: kind.as_str(),
            item_name: o.item_name,
            option_name: o.option_name,
            amount: o.amount,
            free_cancel_until: None,
        }));
    }
    out.sort_by_key(|o| o.amount);
    Ok(out)
}

// ---------------------------------------------------------------- 견적 (BR-82)

/// 취소 규정 구간 (화면 표시용): `until`까지 취소하면 `refundBps` 환불
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PolicyRuleView {
    pub until: DateTime<Utc>,
    pub refund_bps: i32,
}

fn policy_view(p: &[PolicyRule]) -> Vec<PolicyRuleView> {
    p.iter()
        .map(|r| PolicyRuleView {
            until: r.until,
            refund_bps: r.refund_bps,
        })
        .collect()
}

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct QuoteView {
    pub quote_id: Uuid,
    pub kind: &'static str,
    pub item_name: String,
    pub option_name: String,
    pub start_at: DateTime<Utc>,
    pub end_at: DateTime<Utc>,
    pub guests: i16,
    pub amount: i64,
    pub previous_amount: Option<i64>,
    /// 검색 때와 금액이 다르면 true → 결제 화면에서 다시 동의 (BR-82)
    pub changed: bool,
    pub cancel_policy: Vec<PolicyRuleView>,
    pub free_cancel_until: Option<DateTime<Utc>>,
    pub expires_at: DateTime<Utc>,
    /// 결제 전에 보여 주고 동의받을 조건 (렌터카 운전자 조건 BR-91)
    pub conditions: Vec<String>,
}

fn split_offer(offer_id: &str) -> PResult<(&str, &str)> {
    offer_id
        .split_once(':')
        .filter(|(c, r)| !c.is_empty() && !r.is_empty())
        .ok_or_else(|| ProcessError::rule(400, "INVALID_OFFER", "상품 식별자를 확인해 주세요"))
}

fn supplier_error(e: IntegrationError) -> ProcessError {
    match (e.kind, e.code.as_str()) {
        (ErrorKind::Permanent, "SOLD_OUT" | "NO_AVAILABILITY") => {
            ProcessError::rule(409, "SOLD_OUT", "남은 객실·차량이 없어요")
        }
        _ => ProcessError::External(e),
    }
}

pub async fn quote(
    ctx: &Ctx,
    offer_id: &str,
    schedule: Schedule,
    guests: i16,
    expected_amount: Option<i64>,
) -> PResult<QuoteView> {
    schedule.validate()?;
    if !(1..=20).contains(&guests) {
        return Err(ProcessError::rule(400, "GUESTS", "인원을 확인해 주세요"));
    }
    let (code, offer_ref) = split_offer(offer_id)?;
    let s: Option<(Uuid, String, String, bool)> =
        sqlx::query_as("SELECT id, mode, kind, is_paused FROM suppliers WHERE code = $1")
            .bind(code)
            .fetch_optional(&ctx.pool)
            .await?;
    let (supplier_id, mode, kind, paused) =
        s.ok_or_else(|| ProcessError::rule(404, "NOT_FOUND", "상품을 찾을 수 없어요"))?;
    if paused {
        return Err(ProcessError::rule(
            409,
            "SUPPLIER_PAUSED",
            "지금은 예약할 수 없는 상품이에요",
        ));
    }
    if kind != schedule.kind().as_str() {
        return Err(ProcessError::rule(
            400,
            "INVALID_OFFER",
            "상품 종류와 일정이 맞지 않아요",
        ));
    }
    let (q, net_cost) = if mode == "direct" {
        let Schedule::Stay {
            check_in,
            check_out,
        } = schedule
        else {
            unreachable!()
        };
        let d = direct::quote(
            &ctx.pool,
            supplier_id,
            offer_ref,
            check_in,
            check_out,
            guests,
        )
        .await?;
        (
            Quote {
                offer_ref: d.offer_ref,
                item_name: d.item_name,
                option_name: d.option_name,
                start_at: d.start_at,
                end_at: d.end_at,
                guests,
                amount: d.amount,
                net_cost: None,
                cancel_policy: d
                    .cancel_policy
                    .iter()
                    .map(|r| CancelRule {
                        until: r.until,
                        refund_bps: r.refund_bps,
                    })
                    .collect(),
                hold_ref: None,
            },
            None,
        )
    } else {
        let adapter = adapter(ctx, code)?;
        let (start_at, end_at) = schedule.range();
        let q = adapter
            .quote(
                offer_ref,
                &SearchQuery {
                    region: None,
                    start_at,
                    end_at,
                    guests,
                },
            )
            .await
            .map_err(supplier_error)?;
        let net = q.net_cost;
        (q, net)
    };
    let policy: Vec<PolicyRule> = q
        .cancel_policy
        .iter()
        .map(|r| PolicyRule {
            until: r.until,
            refund_bps: r.refund_bps,
        })
        .collect();
    let free_until = rules::free_cancel_until(&policy);
    let quote_id = Uuid::now_v7();
    let expires_at = Utc::now() + Duration::minutes(rules::QUOTE_TTL_MINUTES);
    sqlx::query(
        "INSERT INTO booking_quotes (id, supplier_id, kind, offer_ref, item_name, option_name, start_at, end_at, guests,
                                     amount, previous_amount, net_cost, cancel_policy, free_cancel_until, hold_ref, expires_at)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16)",
    )
    .bind(quote_id)
    .bind(supplier_id)
    .bind(&kind)
    .bind(&q.offer_ref)
    .bind(&q.item_name)
    .bind(&q.option_name)
    .bind(q.start_at)
    .bind(q.end_at)
    .bind(guests)
    .bind(q.amount)
    .bind(expected_amount)
    .bind(net_cost)
    .bind(serde_json::to_value(&policy).unwrap())
    .bind(free_until)
    .bind(&q.hold_ref)
    .bind(expires_at)
    .execute(&ctx.pool)
    .await?;
    let conditions = if kind == "car" {
        vec![
            "만 21세 이상, 운전면허 취득 1년 이상".into(),
            "면허증은 대여할 때 현장에서 확인해요".into(),
        ]
    } else {
        vec![]
    };
    Ok(QuoteView {
        quote_id,
        kind: if kind == "car" { "car" } else { "stay" },
        item_name: q.item_name,
        option_name: q.option_name,
        start_at: q.start_at,
        end_at: q.end_at,
        guests,
        amount: q.amount,
        previous_amount: expected_amount,
        changed: expected_amount.is_some_and(|e| e != q.amount),
        cancel_policy: policy_view(&policy),
        free_cancel_until: free_until,
        expires_at,
        conditions,
    })
}

fn adapter(ctx: &Ctx, code: &str) -> PResult<Arc<dyn BookingSupplier>> {
    ctx.ext.supplier(code).ok_or_else(|| {
        ProcessError::External(IntegrationError::permanent(
            "registry",
            "NO_ADAPTER",
            format!("공급사 어댑터 없음: {code}"),
        ))
    })
}

// ---------------------------------------------------------------- 주문에 예약 담기 (orders.rs가 부른다)

/// 주문서의 예약 품목
#[derive(Debug, Clone)]
pub struct BookingItemInput {
    pub quote_id: Uuid,
    /// 투숙객·운전자 이름
    pub guest_name: String,
    /// 없으면 구매자 번호
    pub guest_phone: Option<String>,
    /// 렌터카 필수 (BR-91)
    pub driver_birth_year: Option<i16>,
}

/// 검증을 마친 예약 품목 (주문 트랜잭션 안에서 잠근 견적)
pub struct PreparedBooking {
    input: BookingItemInput,
    phone: domain::phone::Phone,
    quote: QuoteRow,
}

impl PreparedBooking {
    pub fn amount(&self) -> i64 {
        self.quote.amount
    }
    pub fn name(&self) -> String {
        format!("{} {}", self.quote.item_name, self.quote.option_name)
    }
}

#[derive(sqlx::FromRow)]
struct QuoteRow {
    id: Uuid,
    supplier_id: Uuid,
    kind: String,
    offer_ref: String,
    item_name: String,
    option_name: String,
    start_at: DateTime<Utc>,
    end_at: DateTime<Utc>,
    guests: i16,
    amount: i64,
    net_cost: Option<i64>,
    cancel_policy: serde_json::Value,
    free_cancel_until: Option<DateTime<Utc>>,
    hold_ref: Option<String>,
    expired: bool,
    mode: String,
    is_paused: bool,
}

/// 견적 유효성·투숙객 정보 확인 (BR-82·91·94)
pub async fn prepare(
    tx: &mut Transaction<'_, Postgres>,
    items: &[BookingItemInput],
    buyer: &domain::phone::Phone,
) -> PResult<Vec<PreparedBooking>> {
    let mut out = Vec::new();
    for item in items {
        let q: QuoteRow = sqlx::query_as(
            "SELECT q.id, q.supplier_id, q.kind, q.offer_ref, q.item_name, q.option_name, q.start_at, q.end_at, q.guests,
                    q.amount, q.net_cost, q.cancel_policy, q.free_cancel_until, q.hold_ref, q.expires_at < now() AS expired,
                    s.mode, s.is_paused
             FROM booking_quotes q JOIN suppliers s ON s.id = q.supplier_id WHERE q.id = $1",
        )
        .bind(item.quote_id)
        .fetch_optional(&mut **tx)
        .await?
        .ok_or_else(|| ProcessError::rule(404, "NOT_FOUND", "견적을 찾을 수 없어요"))?;
        if q.expired {
            return Err(ProcessError::rule(
                409,
                "QUOTE_EXPIRED",
                "견적 시간이 지났어요. 요금을 다시 확인해 주세요",
            ));
        }
        if q.is_paused {
            return Err(ProcessError::rule(
                409,
                "SUPPLIER_PAUSED",
                "지금은 예약할 수 없는 상품이에요",
            ));
        }
        let name = item.guest_name.trim();
        if name.is_empty() || name.chars().count() > 20 {
            return Err(ProcessError::rule(
                400,
                "GUEST_NAME",
                "투숙객·운전자 이름을 확인해 주세요",
            ));
        }
        if q.kind == "car" {
            let this_year = domain::time::kst_date(Utc::now())
                .format("%Y")
                .to_string()
                .parse::<i16>()
                .unwrap();
            match item.driver_birth_year {
                Some(y) if y >= 1900 && this_year - y >= 21 => {}
                Some(_) => {
                    return Err(ProcessError::rule(
                        400,
                        "DRIVER_AGE",
                        "운전자는 만 21세 이상이어야 해요",
                    ))
                }
                None => {
                    return Err(ProcessError::rule(
                        400,
                        "DRIVER_REQUIRED",
                        "운전자 생년을 입력해 주세요",
                    ))
                }
            }
        }
        let phone = match &item.guest_phone {
            Some(p) => domain::phone::Phone::parse(p)
                .map_err(|e| ProcessError::rule(400, "INVALID_PHONE", e.to_string()))?,
            None => buyer.clone(),
        };
        out.push(PreparedBooking {
            input: item.clone(),
            phone,
            quote: q,
        });
    }
    Ok(out)
}

/// 주문 품목 + 예약(pending_payment) 행 만들기
pub async fn insert_for_order(
    tx: &mut Transaction<'_, Postgres>,
    ctx: &Ctx,
    order_id: Uuid,
    items: &[PreparedBooking],
) -> PResult<()> {
    for b in items {
        let q = &b.quote;
        let item_id = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO order_items (id, order_id, item_type, product_id, unit_price, quantity, product_name, valid_days)
             VALUES ($1, $2, $3, NULL, $4, 1, $5, NULL)",
        )
        .bind(item_id)
        .bind(order_id)
        .bind(&q.kind)
        .bind(q.amount)
        .bind(b.name())
        .execute(&mut **tx)
        .await?;
        let room_type_id = if q.mode == "direct" {
            direct::parse_offer_ref(&q.offer_ref)
        } else {
            None
        };
        let booking_id = Uuid::now_v7();
        // 예약번호가 겹치면 다시 뽑는다 (SAVEPOINT)
        let mut inserted = false;
        for _ in 0..5 {
            use sqlx::Acquire;
            let no = rules::booking_no(Utc::now(), &mut rand::thread_rng());
            let mut sp = (&mut **tx).begin().await?;
            let r = sqlx::query(
                "INSERT INTO bookings (id, booking_no, order_id, order_item_id, supplier_id, quote_id, kind, status, room_type_id,
                                       item_name, option_name, start_at, end_at, guests, amount, net_cost, cancel_policy,
                                       free_cancel_until, hold_ref, guest_name, guest_phone_enc, guest_phone_hash,
                                       guest_phone_masked, driver_birth_year)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, 'pending_payment', $8, $9, $10, $11, $12, $13, $14, $15, $16, $17, $18,
                         $19, $20, $21, $22, $23)",
            )
            .bind(booking_id)
            .bind(&no)
            .bind(order_id)
            .bind(item_id)
            .bind(q.supplier_id)
            .bind(q.id)
            .bind(&q.kind)
            .bind(room_type_id)
            .bind(&q.item_name)
            .bind(&q.option_name)
            .bind(q.start_at)
            .bind(q.end_at)
            .bind(q.guests)
            .bind(q.amount)
            .bind(q.net_cost)
            .bind(&q.cancel_policy)
            .bind(q.free_cancel_until)
            .bind(&q.hold_ref)
            .bind(b.input.guest_name.trim())
            .bind(ctx.crypto.encrypt_str(b.phone.as_str()))
            .bind(ctx.crypto.hash(b.phone.as_str()))
            .bind(b.phone.masked())
            .bind(b.input.driver_birth_year)
            .execute(&mut *sp)
            .await;
            match r {
                Ok(_) => {
                    sp.commit().await?;
                    inserted = true;
                    break;
                }
                Err(sqlx::Error::Database(e)) if e.is_unique_violation() => sp.rollback().await?,
                Err(e) => return Err(e.into()),
            }
        }
        if !inserted {
            return Err(ProcessError::Other(anyhow::anyhow!("예약번호 생성 실패")));
        }
        event(
            tx,
            booking_id,
            None,
            "pending_payment",
            "buyer",
            "order_created",
        )
        .await?;
    }
    Ok(())
}

// ---------------------------------------------------------------- 결제와 연결 (payments.rs가 부른다)

/// 결제 승인 트랜잭션 안에서: 예약 → booking, 매출 원장, outbox `booking.create` (BR-83)
pub async fn on_paid(tx: &mut Transaction<'_, Postgres>, order_id: Uuid) -> PResult<usize> {
    let rows: Vec<(Uuid, i64)> = sqlx::query_as(
        "UPDATE bookings SET status = 'booking' WHERE order_id = $1 AND status = 'pending_payment' RETURNING id, amount",
    )
    .bind(order_id)
    .fetch_all(&mut **tx)
    .await?;
    for (id, amount) in &rows {
        event(
            tx,
            *id,
            Some("pending_payment"),
            "booking",
            "system",
            "payment_approved",
        )
        .await?;
        sqlx::query("INSERT INTO ledger_entries (booking_id, order_id, entry_type, amount) VALUES ($1, $2, 'sale', $3)")
            .bind(id)
            .bind(order_id)
            .bind(amount)
            .execute(&mut **tx)
            .await?;
        outbox::enqueue(
            &mut **tx,
            Topic::BookingCreate,
            *id,
            serde_json::json!({ "bookingId": id }),
        )
        .await?;
    }
    Ok(rows.len())
}

/// 결제 실패·기한 만료: 예약도 만료
pub async fn expire_unpaid(tx: &mut Transaction<'_, Postgres>, order_id: Uuid) -> PResult<()> {
    let rows: Vec<(Uuid,)> = sqlx::query_as(
        "UPDATE bookings SET status = 'expired' WHERE order_id = $1 AND status = 'pending_payment' RETURNING id",
    )
    .bind(order_id)
    .fetch_all(&mut **tx)
    .await?;
    for (id,) in rows {
        event(
            tx,
            id,
            Some("pending_payment"),
            "expired",
            "system",
            "payment_not_completed",
        )
        .await?;
    }
    Ok(())
}

/// 결제 승인 후 쿠폰에 배분할 금액 = 주문 총액 - 예약 금액 (BR-89)
pub async fn booking_total(tx: &mut Transaction<'_, Postgres>, order_id: Uuid) -> PResult<i64> {
    let (sum,): (i64,) =
        sqlx::query_as("SELECT COALESCE(sum(amount), 0)::bigint FROM bookings WHERE order_id = $1")
            .bind(order_id)
            .fetch_one(&mut **tx)
            .await?;
    Ok(sum)
}

// ---------------------------------------------------------------- 예약 요청 (outbox booking.create)

#[derive(sqlx::FromRow)]
struct CreateRow {
    status: String,
    mode: String,
    code: String,
    booking_no: String,
    offer_ref: String,
    item_name: String,
    option_name: String,
    start_at: DateTime<Utc>,
    end_at: DateTime<Utc>,
    guests: i16,
    amount: i64,
    net_cost: Option<i64>,
    cancel_policy: serde_json::Value,
    hold_ref: Option<String>,
    guest_name: Option<String>,
    guest_phone_enc: Option<Vec<u8>>,
    driver_birth_year: Option<i16>,
}

const REQUESTED: &str = "supplier_requested";

/// BR-83: 예약 ID를 멱등키로 공급사에 요청. 이전에 요청한 적이 있으면 먼저 조회한다
pub async fn create(ctx: &Ctx, booking_id: Uuid) -> PResult<()> {
    let row: Option<CreateRow> = sqlx::query_as(
        "SELECT b.status, s.mode, s.code, b.booking_no, q.offer_ref, b.item_name, b.option_name, b.start_at, b.end_at,
                b.guests, b.amount, b.net_cost, b.cancel_policy, b.hold_ref, b.guest_name, b.guest_phone_enc, b.driver_birth_year
         FROM bookings b JOIN suppliers s ON s.id = b.supplier_id JOIN booking_quotes q ON q.id = b.quote_id
         WHERE b.id = $1",
    )
    .bind(booking_id)
    .fetch_optional(&ctx.pool)
    .await?;
    let Some(b) = row else { return Ok(()) };
    if b.status != "booking" {
        return Ok(());
    }
    if b.mode == "direct" {
        return direct::book(ctx, booking_id).await;
    }
    let adapter = adapter(ctx, &b.code)?;
    let (requested,): (bool,) = sqlx::query_as(
        "SELECT EXISTS (SELECT 1 FROM booking_events WHERE booking_id = $1 AND reason = $2)",
    )
    .bind(booking_id)
    .bind(REQUESTED)
    .fetch_one(&ctx.pool)
    .await?;
    if requested {
        // 지난번 요청의 응답을 못 받았다 → 다시 요청하기 전에 조회 (BR-83)
        if let Some(found) = adapter.find_by_ref(&booking_id.to_string()).await? {
            return apply(ctx, booking_id, found).await;
        }
    } else {
        let mut tx = ctx.pool.begin().await?;
        event(
            &mut tx,
            booking_id,
            Some("booking"),
            "booking",
            "system",
            REQUESTED,
        )
        .await?;
        tx.commit().await?;
    }
    let phone = match &b.guest_phone_enc {
        Some(enc) => ctx
            .crypto
            .decrypt_str(enc)
            .map_err(|e| ProcessError::Other(e.into()))?,
        None => {
            return Err(ProcessError::Other(anyhow::anyhow!(
                "투숙객 연락처가 파기된 예약"
            )))
        }
    };
    let policy: Vec<PolicyRule> = serde_json::from_value(b.cancel_policy).unwrap_or_default();
    let req = BookRequest {
        booking_id: booking_id.to_string(),
        quote: Quote {
            offer_ref: b.offer_ref,
            item_name: b.item_name,
            option_name: b.option_name,
            start_at: b.start_at,
            end_at: b.end_at,
            guests: b.guests,
            amount: b.amount,
            net_cost: b.net_cost,
            cancel_policy: policy
                .iter()
                .map(|r| CancelRule {
                    until: r.until,
                    refund_bps: r.refund_bps,
                })
                .collect(),
            hold_ref: b.hold_ref,
        },
        guest: Guest {
            name: b.guest_name.unwrap_or_default(),
            phone,
            driver_birth_year: b.driver_birth_year,
        },
    };
    let res = adapter.book(&req).await?;
    tracing::info!(booking_no = %b.booking_no, status = ?res.status, "공급사 예약 응답");
    apply(ctx, booking_id, res).await
}

async fn apply(ctx: &Ctx, booking_id: Uuid, sb: SupplierBooking) -> PResult<()> {
    match sb.status {
        SupplierBookingStatus::Confirmed => {
            confirm(ctx, booking_id, &sb.supplier_ref, "supplier").await
        }
        SupplierBookingStatus::Pending => {
            // 수동 확정 공급사: 번호만 저장하고 watch_pending이 조회로 마무리
            sqlx::query(
                "UPDATE bookings SET supplier_ref = $2 WHERE id = $1 AND status = 'booking'",
            )
            .bind(booking_id)
            .bind(&sb.supplier_ref)
            .execute(&ctx.pool)
            .await?;
            Ok(())
        }
        SupplierBookingStatus::Cancelled => {
            fail(ctx, booking_id, "supplier_rejected", "supplier").await
        }
    }
}

/// `booking.create` dead: 재시도 소진. 마지막으로 조회해서 확정이면 확정, 조회도 안 되면 운영자 확인, 없으면 실패 환불 (BR-84)
pub async fn on_create_dead(ctx: &Ctx, booking_id: Uuid, last_error: &str) -> PResult<()> {
    let code: Option<(String, String)> = sqlx::query_as(
        "SELECT s.code, s.mode FROM bookings b JOIN suppliers s ON s.id = b.supplier_id WHERE b.id = $1 AND b.status = 'booking'",
    )
    .bind(booking_id)
    .fetch_optional(&ctx.pool)
    .await?;
    let Some((code, mode)) = code else {
        return Ok(());
    };
    if mode != "direct" {
        if let Ok(adapter) = adapter(ctx, &code) {
            match adapter.find_by_ref(&booking_id.to_string()).await {
                Ok(Some(sb)) if sb.status != SupplierBookingStatus::Cancelled => {
                    return apply(ctx, booking_id, sb).await
                }
                Ok(_) => {}
                Err(e) if !e.is_permanent() => {
                    tracing::error!(%booking_id, error = %e, "예약 여부 확인 불가 → 운영자 확인");
                    return needs_review(ctx, booking_id, "supplier_unknown").await;
                }
                Err(_) => {}
            }
        }
    }
    tracing::error!(%booking_id, error = last_error, "예약 요청 실패 → 전액 환불");
    fail(ctx, booking_id, "supplier_failed", "system").await
}

// ---------------------------------------------------------------- 확정·실패

/// 확정: 공급사 예약번호 저장, 공급사 원가 원장(BR-93), 고객 안내(M-12)
pub async fn confirm(ctx: &Ctx, booking_id: Uuid, supplier_ref: &str, actor: &str) -> PResult<()> {
    let mut tx = ctx.pool.begin().await?;
    confirm_in_tx(&mut tx, ctx, booking_id, supplier_ref, actor).await?;
    tx.commit().await?;
    Ok(())
}

pub async fn confirm_in_tx(
    tx: &mut Transaction<'_, Postgres>,
    ctx: &Ctx,
    booking_id: Uuid,
    supplier_ref: &str,
    actor: &str,
) -> PResult<()> {
    let row: Option<(String, Uuid, Option<i64>)> =
        sqlx::query_as("SELECT status, order_id, net_cost FROM bookings WHERE id = $1 FOR UPDATE")
            .bind(booking_id)
            .fetch_optional(&mut **tx)
            .await?;
    let Some((from, order_id, net_cost)) = row else {
        return Ok(());
    };
    if !matches!(
        from.as_str(),
        "booking" | "needs_review" | "awaiting_approval"
    ) {
        return Ok(());
    }
    sqlx::query("UPDATE bookings SET status = 'confirmed', supplier_ref = $2, confirmed_at = now() WHERE id = $1")
        .bind(booking_id)
        .bind(supplier_ref)
        .execute(&mut **tx)
        .await?;
    event(tx, booking_id, Some(&from), "confirmed", actor, "confirmed").await?;
    if let Some(cost) = net_cost {
        sqlx::query("INSERT INTO ledger_entries (booking_id, order_id, entry_type, amount) VALUES ($1, $2, 'vendor_cost', $3)")
            .bind(booking_id)
            .bind(order_id)
            .bind(-cost)
            .execute(&mut **tx)
            .await?;
    }
    notifications::enqueue_booking_notice(tx, ctx, booking_id, "M-12", 1).await?;
    Ok(())
}

/// 실패: 예약 failed + 재고 복구(승인 대기였으면) + 전액 자동 환불 (BR-84·103)
pub async fn fail(ctx: &Ctx, booking_id: Uuid, reason: &str, actor: &str) -> PResult<()> {
    let mut tx = ctx.pool.begin().await?;
    let row: Option<(String, Uuid, i64)> =
        sqlx::query_as("SELECT status, order_id, amount FROM bookings WHERE id = $1 FOR UPDATE")
            .bind(booking_id)
            .fetch_optional(&mut *tx)
            .await?;
    let Some((from, order_id, amount)) = row else {
        return Ok(());
    };
    if !matches!(
        from.as_str(),
        "booking" | "needs_review" | "awaiting_approval"
    ) {
        return Ok(());
    }
    if from == "awaiting_approval" {
        direct::release(&mut tx, booking_id).await?;
        if reason == "approval_timeout" {
            super::partner_alerts::booking_cancelled(
                &mut tx,
                booking_id,
                "승인 시간이 지나 자동 취소됐어요",
            )
            .await?;
        }
    }
    sqlx::query("UPDATE bookings SET status = 'failed' WHERE id = $1")
        .bind(booking_id)
        .execute(&mut *tx)
        .await?;
    event(&mut tx, booking_id, Some(&from), "failed", actor, reason).await?;
    insert_refund(
        &mut tx,
        booking_id,
        order_id,
        "booking_failed",
        "system",
        None,
        amount,
        10_000,
        "not_required",
        "approved",
    )
    .await?;
    tx.commit().await?;
    Ok(())
}

async fn needs_review(ctx: &Ctx, booking_id: Uuid, reason: &str) -> PResult<()> {
    let mut tx = ctx.pool.begin().await?;
    let from: Option<(String,)> =
        sqlx::query_as("SELECT status FROM bookings WHERE id = $1 FOR UPDATE")
            .bind(booking_id)
            .fetch_optional(&mut *tx)
            .await?;
    if let Some((from,)) = from {
        if matches!(from.as_str(), "booking" | "cancel_requested") {
            sqlx::query("UPDATE bookings SET status = 'needs_review' WHERE id = $1")
                .bind(booking_id)
                .execute(&mut *tx)
                .await?;
            event(
                &mut tx,
                booking_id,
                Some(&from),
                "needs_review",
                "system",
                reason,
            )
            .await?;
            tracing::error!(%booking_id, reason, alert = "ops", "예약 운영자 확인 필요");
        }
    }
    tx.commit().await?;
    Ok(())
}

/// 환불 행 + (금액이 있고 승인 상태면) outbox `payment.cancel`. 돌려준 값: 환불 ID
#[allow(clippy::too_many_arguments)]
async fn insert_refund(
    tx: &mut Transaction<'_, Postgres>,
    booking_id: Uuid,
    order_id: Uuid,
    kind: &str,
    requester: &str,
    requester_phone_hash: Option<&[u8]>,
    base: i64,
    bps: i32,
    vendor_cancel: &str,
    status: &str,
) -> PResult<(Uuid, i64)> {
    let refund_id = Uuid::now_v7();
    let amount = rules::refund_amount(base, bps);
    sqlx::query(
        "INSERT INTO refunds (id, booking_id, order_id, kind, method, requester_type, requester_phone_hash, base_amount,
                              refund_rate_bps, refund_amount, vendor_cancel, status, pg_idempotency_key)
         VALUES ($1, $2, $3, $4, 'pg_cancel', $5, $6, $7, $8, $9, $10, $11, $12)",
    )
    .bind(refund_id)
    .bind(booking_id)
    .bind(order_id)
    .bind(kind)
    .bind(requester)
    .bind(requester_phone_hash)
    .bind(base)
    .bind(bps)
    .bind(amount)
    .bind(vendor_cancel)
    .bind(status)
    .bind(format!("R{}", refund_id.simple()))
    .execute(&mut **tx)
    .await?;
    if status == "approved" {
        outbox::enqueue(
            &mut **tx,
            Topic::PaymentCancel,
            refund_id,
            serde_json::json!({ "refundId": refund_id }),
        )
        .await?;
    }
    Ok((refund_id, amount))
}

// ---------------------------------------------------------------- 스케줄

#[derive(Debug, Default, PartialEq, Eq)]
pub struct WatchResult {
    pub confirmed: usize,
    pub failed: usize,
    pub needs_review: usize,
}

/// 스케줄 `bookings.watch_pending` (1분): 승인 마감 초과 → 자동 거절, 확정 대기 → 공급사 조회, 30분 초과 → 운영자 큐 (BR-84·103)
pub async fn watch_pending(ctx: &Ctx) -> PResult<WatchResult> {
    let mut r = WatchResult::default();
    let overdue: Vec<(Uuid,)> = sqlx::query_as(
        "SELECT id FROM bookings WHERE status = 'awaiting_approval' AND approval_due_at < now() ORDER BY approval_due_at LIMIT 100",
    )
    .fetch_all(&ctx.pool)
    .await?;
    for (id,) in overdue {
        fail(ctx, id, "approval_timeout", "system").await?;
        r.failed += 1;
    }
    // 수동 확정 공급사: 예약 요청은 끝났고(supplier_ref 있음) 확정을 기다리는 건
    let pending: Vec<(Uuid, String)> = sqlx::query_as(
        "SELECT b.id, s.code FROM bookings b JOIN suppliers s ON s.id = b.supplier_id
         WHERE b.status = 'booking' AND s.mode = 'api' AND b.supplier_ref IS NOT NULL ORDER BY b.created_at LIMIT 100",
    )
    .fetch_all(&ctx.pool)
    .await?;
    for (id, code) in pending {
        let Ok(adapter) = adapter(ctx, &code) else {
            continue;
        };
        match adapter.find_by_ref(&id.to_string()).await {
            Ok(Some(sb)) if sb.status == SupplierBookingStatus::Confirmed => {
                confirm(ctx, id, &sb.supplier_ref, "supplier").await?;
                r.confirmed += 1;
            }
            Ok(Some(sb)) if sb.status == SupplierBookingStatus::Cancelled => {
                fail(ctx, id, "supplier_rejected", "supplier").await?;
                r.failed += 1;
            }
            Ok(_) => {}
            Err(e) => tracing::warn!(booking_id = %id, error = %e, "확정 대기 조회 실패"),
        }
    }
    let stale: Vec<(Uuid,)> = sqlx::query_as(
        "SELECT b.id FROM bookings b JOIN orders o ON o.id = b.order_id
         WHERE b.status = 'booking' AND o.paid_at < now() - make_interval(mins => $1) LIMIT 100",
    )
    .bind(rules::NEEDS_REVIEW_AFTER_MINUTES as i32)
    .fetch_all(&ctx.pool)
    .await?;
    for (id,) in stale {
        needs_review(ctx, id, "not_confirmed_30m").await?;
        r.needs_review += 1;
    }
    Ok(r)
}

/// 스케줄 `bookings.complete`: 체크아웃(반납) 다음 날 0시 KST가 지나면 이용 완료 (BR-90)
pub async fn complete_finished(ctx: &Ctx) -> PResult<usize> {
    let mut tx = ctx.pool.begin().await?;
    let rows: Vec<(Uuid,)> = sqlx::query_as(
        "UPDATE bookings SET status = 'completed', completed_at = now()
         WHERE status = 'confirmed'
           AND NOT (no_show_reported_at IS NOT NULL AND no_show_decision IS NULL)
           AND ((date_trunc('day', end_at AT TIME ZONE 'Asia/Seoul') + interval '1 day') AT TIME ZONE 'Asia/Seoul') <= now()
         RETURNING id",
    )
    .fetch_all(&mut *tx)
    .await?;
    for (id,) in &rows {
        event(
            &mut tx,
            *id,
            Some("confirmed"),
            "completed",
            "system",
            "checkout_passed",
        )
        .await?;
    }
    tx.commit().await?;
    Ok(rows.len())
}

// ---------------------------------------------------------------- 고객 취소 (BR-85·86, S11)

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CancelPreview {
    pub booking_no: String,
    pub cancellable: bool,
    pub disabled_reason: Option<String>,
    pub refund_rate_bps: i32,
    pub refund_amount: i64,
    pub amount: i64,
    /// pg_cancel (예약은 카드 취소만)
    pub method: &'static str,
    pub expected_by: &'static str,
    pub free_cancel_until: Option<DateTime<Utc>>,
}

#[derive(sqlx::FromRow)]
struct OwnedBooking {
    id: Uuid,
    order_id: Uuid,
    order_no: String,
    status: String,
    start_at: DateTime<Utc>,
    amount: i64,
    cancel_policy: serde_json::Value,
    free_cancel_until: Option<DateTime<Utc>>,
    buyer_phone_hash: Vec<u8>,
    guest_phone_hash: Vec<u8>,
}

/// 누가 보는가: 번호 인증한 사람(구매자 또는 투숙객) 또는 주문 열람 토큰
#[derive(Debug, Clone, Copy)]
pub enum Viewer<'a> {
    Phone(&'a [u8]),
    Order(&'a str),
}

async fn owned(
    exec: impl sqlx::PgExecutor<'_>,
    booking_no: &str,
    viewer: Viewer<'_>,
    lock: bool,
) -> PResult<OwnedBooking> {
    let sql = format!(
        "SELECT b.id, b.order_id, o.order_no, b.status, b.start_at, b.amount, b.cancel_policy, b.free_cancel_until,
                o.buyer_phone_hash, b.guest_phone_hash
         FROM bookings b JOIN orders o ON o.id = b.order_id WHERE b.booking_no = $1 {}",
        if lock { "FOR UPDATE OF b" } else { "" }
    );
    let b: OwnedBooking = sqlx::query_as(&sql)
        .bind(booking_no)
        .fetch_optional(exec)
        .await?
        .ok_or_else(|| ProcessError::rule(404, "NOT_FOUND", "예약을 찾을 수 없어요"))?;
    let ok = match viewer {
        Viewer::Phone(h) => {
            h == b.buyer_phone_hash.as_slice() || h == b.guest_phone_hash.as_slice()
        }
        Viewer::Order(no) => no == b.order_no,
    };
    if !ok {
        return Err(ProcessError::rule(
            404,
            "NOT_FOUND",
            "예약을 찾을 수 없어요",
        ));
    }
    Ok(b)
}

fn preview_of(no: &str, b: &OwnedBooking, now: DateTime<Utc>) -> CancelPreview {
    let policy: Vec<PolicyRule> =
        serde_json::from_value(b.cancel_policy.clone()).unwrap_or_default();
    let check = rules::cancellable(&b.status, b.start_at, now);
    let bps = if check.is_ok() {
        rules::refund_bps_at(&policy, now)
    } else {
        0
    };
    CancelPreview {
        booking_no: no.into(),
        cancellable: check.is_ok(),
        disabled_reason: check.err().map(str::to_string),
        refund_rate_bps: bps,
        refund_amount: rules::refund_amount(b.amount, bps),
        amount: b.amount,
        method: "pg_cancel",
        expected_by: "카드사에 따라 영업일 3~5일",
        free_cancel_until: b.free_cancel_until,
    }
}

pub async fn cancel_preview(
    ctx: &Ctx,
    booking_no: &str,
    viewer: Viewer<'_>,
) -> PResult<CancelPreview> {
    let b = owned(&ctx.pool, booking_no, viewer, false).await?;
    Ok(preview_of(booking_no, &b, Utc::now()))
}

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CancelAccepted {
    pub refund_id: Uuid,
    pub refund_amount: i64,
    pub status: &'static str,
}

/// 취소 접수: cancel_requested + 환불(vendor_cancelling) + outbox `supplier.cancel` (한 트랜잭션)
pub async fn request_cancel(
    ctx: &Ctx,
    booking_no: &str,
    viewer: Viewer<'_>,
    requester_phone_hash: Option<&[u8]>,
) -> PResult<CancelAccepted> {
    let mut tx = ctx.pool.begin().await?;
    let b = owned(&mut *tx, booking_no, viewer, true).await?;
    let p = preview_of(booking_no, &b, Utc::now());
    if !p.cancellable {
        return Err(ProcessError::rule(
            409,
            "NOT_CANCELLABLE",
            p.disabled_reason.unwrap_or_default(),
        ));
    }
    sqlx::query("UPDATE bookings SET status = 'cancel_requested' WHERE id = $1")
        .bind(b.id)
        .execute(&mut *tx)
        .await?;
    event(
        &mut tx,
        b.id,
        Some("confirmed"),
        "cancel_requested",
        "buyer",
        "customer_cancel",
    )
    .await?;
    let requester = if requester_phone_hash.is_some() {
        "buyer"
    } else {
        "system"
    };
    let (refund_id, amount) = insert_refund(
        &mut tx,
        b.id,
        b.order_id,
        "booking_cancel",
        requester,
        requester_phone_hash,
        b.amount,
        p.refund_rate_bps,
        "pending",
        "vendor_cancelling",
    )
    .await?;
    outbox::enqueue(
        &mut *tx,
        Topic::SupplierCancel,
        refund_id,
        serde_json::json!({ "refundId": refund_id }),
    )
    .await?;
    tx.commit().await?;
    Ok(CancelAccepted {
        refund_id,
        refund_amount: amount,
        status: "vendor_cancelling",
    })
}

#[derive(sqlx::FromRow)]
struct CancelRow {
    refund_status: String,
    refund_amount: i64,
    refund_rate_bps: i32,
    booking_id: Uuid,
    order_id: Uuid,
    booking_status: String,
    supplier_ref: Option<String>,
    net_cost: Option<i64>,
    mode: String,
    code: String,
}

/// outbox `supplier.cancel`: 공급사 취소 성공 → 예약 cancelled → PG 부분취소 적재 (BR-86, 순서 고정)
pub async fn supplier_cancel(ctx: &Ctx, refund_id: Uuid) -> PResult<()> {
    let row: Option<CancelRow> = sqlx::query_as(
        "SELECT r.status AS refund_status, r.refund_amount, r.refund_rate_bps, b.id AS booking_id, b.order_id,
                b.status AS booking_status, b.supplier_ref, b.net_cost, s.mode, s.code
         FROM refunds r JOIN bookings b ON b.id = r.booking_id JOIN suppliers s ON s.id = b.supplier_id WHERE r.id = $1",
    )
    .bind(refund_id)
    .fetch_optional(&ctx.pool)
    .await?;
    let Some(r) = row else { return Ok(()) };
    if r.refund_status != "vendor_cancelling" || r.booking_status != "cancel_requested" {
        return Ok(());
    }
    if r.mode != "direct" {
        let supplier_ref = r
            .supplier_ref
            .as_deref()
            .ok_or_else(|| ProcessError::Other(anyhow::anyhow!("공급사 예약번호 없음")))?;
        adapter(ctx, &r.code)?.cancel(supplier_ref).await?;
    }
    let mut tx = ctx.pool.begin().await?;
    let moved = sqlx::query("UPDATE bookings SET status = 'cancelled', cancelled_at = now() WHERE id = $1 AND status = 'cancel_requested'")
        .bind(r.booking_id)
        .execute(&mut *tx)
        .await?
        .rows_affected();
    if moved == 0 {
        return Ok(());
    }
    event(
        &mut tx,
        r.booking_id,
        Some("cancel_requested"),
        "cancelled",
        "supplier",
        "supplier_cancelled_ok",
    )
    .await?;
    if r.mode == "direct" {
        direct::release(&mut tx, r.booking_id).await?;
        super::partner_alerts::booking_cancelled(
            &mut tx,
            r.booking_id,
            "취소돼 객실 재고가 다시 열렸어요",
        )
        .await?;
    }
    if let Some(cost) = r.net_cost {
        // 공급사에서 돌려받을 원가: 고객 환불 비율과 같은 비율로 잡고 월말 정산서로 맞춘다 (BR-93)
        let recovery = rules::refund_amount(cost, r.refund_rate_bps);
        if recovery > 0 {
            sqlx::query(
                "INSERT INTO ledger_entries (booking_id, order_id, entry_type, amount, refund_id) VALUES ($1, $2, 'vendor_recovery', $3, $4)",
            )
            .bind(r.booking_id)
            .bind(r.order_id)
            .bind(recovery)
            .bind(refund_id)
            .execute(&mut *tx)
            .await?;
        }
    }
    if r.refund_amount > 0 {
        sqlx::query(
            "UPDATE refunds SET vendor_cancel = 'succeeded', status = 'approved' WHERE id = $1",
        )
        .bind(refund_id)
        .execute(&mut *tx)
        .await?;
        outbox::enqueue(
            &mut *tx,
            Topic::PaymentCancel,
            refund_id,
            serde_json::json!({ "refundId": refund_id }),
        )
        .await?;
    } else {
        // 환불 0원(규정상): 돈은 움직이지 않고 취소만 끝낸다
        sqlx::query("UPDATE refunds SET vendor_cancel = 'succeeded', status = 'completed', completed_at = now() WHERE id = $1")
            .bind(refund_id)
            .execute(&mut *tx)
            .await?;
        notifications::enqueue_refund_notice(&mut tx, ctx, refund_id).await?;
    }
    tx.commit().await?;
    Ok(())
}

/// `supplier.cancel` dead: 공급사 취소가 안 됨 → 환불 보류, 운영자 확인 (BR-86)
pub async fn on_supplier_cancel_dead(ctx: &Ctx, refund_id: Uuid, last_error: &str) -> PResult<()> {
    let booking: Option<(Uuid,)> = sqlx::query_as(
        "UPDATE refunds SET vendor_cancel = 'failed_error', status = 'needs_review'
         WHERE id = $1 AND status = 'vendor_cancelling' RETURNING booking_id",
    )
    .bind(refund_id)
    .fetch_optional(&ctx.pool)
    .await?;
    if let Some((booking_id,)) = booking {
        needs_review(ctx, booking_id, "supplier_cancel_failed").await?;
    }
    tracing::error!(%refund_id, error = last_error, alert = "ops", "공급사 취소 실패: 운영자 확인 필요");
    Ok(())
}

// ---------------------------------------------------------------- 공급사 쪽 변경 (BR-87, S12)

/// 확정된 예약을 공급사가 취소함 → cancelled_by_supplier + 전액 환불 + 즉시 안내(M-16)
pub async fn supplier_cancelled(ctx: &Ctx, booking_id: Uuid, source: &str) -> PResult<bool> {
    let mut tx = ctx.pool.begin().await?;
    let row: Option<(String, Uuid, i64, Option<i64>)> = sqlx::query_as(
        "SELECT status, order_id, amount, net_cost FROM bookings WHERE id = $1 FOR UPDATE",
    )
    .bind(booking_id)
    .fetch_optional(&mut *tx)
    .await?;
    let Some((status, order_id, amount, net_cost)) = row else {
        return Ok(false);
    };
    if status != "confirmed" {
        return Ok(false);
    }
    sqlx::query(
        "UPDATE bookings SET status = 'cancelled_by_supplier', cancelled_at = now() WHERE id = $1",
    )
    .bind(booking_id)
    .execute(&mut *tx)
    .await?;
    event(
        &mut tx,
        booking_id,
        Some("confirmed"),
        "cancelled_by_supplier",
        "supplier",
        source,
    )
    .await?;
    let (refund_id, _) = insert_refund(
        &mut tx,
        booking_id,
        order_id,
        "supplier_cancel",
        "system",
        None,
        amount,
        10_000,
        "succeeded",
        "approved",
    )
    .await?;
    if let Some(cost) = net_cost {
        sqlx::query(
            "INSERT INTO ledger_entries (booking_id, order_id, entry_type, amount, refund_id) VALUES ($1, $2, 'vendor_recovery', $3, $4)",
        )
        .bind(booking_id)
        .bind(order_id)
        .bind(cost)
        .bind(refund_id)
        .execute(&mut *tx)
        .await?;
    }
    notifications::enqueue_booking_notice(&mut tx, ctx, booking_id, "M-16", 1).await?;
    tx.commit().await?;
    tracing::error!(%booking_id, source, alert = "ops", "공급사 사정 취소: 고객 연락 필요");
    Ok(true)
}

/// 한 건을 공급사 조회로 다시 맞춘다 (웹훅·대사 공용). 웹훅 내용은 믿지 않는다
pub async fn recheck(ctx: &Ctx, booking_id: Uuid, source: &str) -> PResult<()> {
    let row: Option<(String, String, String)> = sqlx::query_as(
        "SELECT b.status, s.code, s.mode FROM bookings b JOIN suppliers s ON s.id = b.supplier_id WHERE b.id = $1",
    )
    .bind(booking_id)
    .fetch_optional(&ctx.pool)
    .await?;
    let Some((status, code, mode)) = row else {
        return Ok(());
    };
    if mode == "direct" {
        return Ok(());
    }
    let found = adapter(ctx, &code)?
        .find_by_ref(&booking_id.to_string())
        .await?;
    match (status.as_str(), found) {
        ("confirmed", Some(sb)) if sb.status == SupplierBookingStatus::Cancelled => {
            supplier_cancelled(ctx, booking_id, source).await?;
        }
        ("booking" | "needs_review", Some(sb)) if sb.status == SupplierBookingStatus::Confirmed => {
            confirm(ctx, booking_id, &sb.supplier_ref, "supplier").await?;
        }
        _ => {}
    }
    Ok(())
}

/// 스케줄 `bookings.reconcile` (매일 04:30): 앞으로 30일 안의 확정 예약을 공급사 상태와 맞춘다
pub async fn reconcile(ctx: &Ctx) -> PResult<usize> {
    let rows: Vec<(Uuid,)> = sqlx::query_as(
        "SELECT b.id FROM bookings b JOIN suppliers s ON s.id = b.supplier_id
         WHERE b.status = 'confirmed' AND s.mode = 'api' AND b.start_at BETWEEN now() AND now() + interval '30 days'
         ORDER BY b.start_at",
    )
    .fetch_all(&ctx.pool)
    .await?;
    for (id,) in &rows {
        if let Err(e) = recheck(ctx, *id, "reconcile").await {
            tracing::warn!(booking_id = %id, error = %e, "대사 조회 실패");
        }
    }
    Ok(rows.len())
}

/// POST /webhooks/suppliers/{code}: 서명 검증 → 원문 저장(중복 제거) → 조회로 재확인 후 반영
pub async fn webhook(
    ctx: &Ctx,
    code: &str,
    headers: &[(String, String)],
    body: &[u8],
) -> PResult<()> {
    let supplier: Option<(Uuid,)> =
        sqlx::query_as("SELECT id FROM suppliers WHERE code = $1 AND mode = 'api'")
            .bind(code)
            .fetch_optional(&ctx.pool)
            .await?;
    let (supplier_id,) =
        supplier.ok_or_else(|| ProcessError::rule(404, "NOT_FOUND", "공급사를 찾을 수 없어요"))?;
    let ev = adapter(ctx, code)?
        .parse_webhook(headers, body)
        .map_err(|e| ProcessError::rule(401, "BAD_SIGNATURE", e.message))?
        .ok_or_else(|| ProcessError::rule(404, "NOT_FOUND", "웹훅을 지원하지 않는 공급사예요"))?;
    let payload: serde_json::Value =
        serde_json::from_slice(body).unwrap_or(serde_json::Value::Null);
    let id: Option<(Uuid, bool)> = sqlx::query_as(
        "INSERT INTO supplier_webhook_events (id, supplier_id, event_key, payload) VALUES ($1, $2, $3, $4)
         ON CONFLICT (supplier_id, event_key) DO UPDATE SET event_key = EXCLUDED.event_key
         RETURNING id, processed_at IS NOT NULL",
    )
    .bind(Uuid::now_v7())
    .bind(supplier_id)
    .bind(&ev.event_key)
    .bind(payload)
    .fetch_optional(&ctx.pool)
    .await?;
    let Some((event_id, processed)) = id else {
        return Ok(());
    };
    if processed {
        return Ok(());
    }
    if let Ok(booking_id) = Uuid::parse_str(&ev.booking_id) {
        recheck(ctx, booking_id, "webhook").await?;
    }
    sqlx::query("UPDATE supplier_webhook_events SET processed_at = now() WHERE id = $1")
        .bind(event_id)
        .execute(&ctx.pool)
        .await?;
    Ok(())
}

// ---------------------------------------------------------------- 조회

#[derive(Debug, Clone, Serialize, sqlx::FromRow, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct BookingSummary {
    pub booking_no: String,
    pub kind: String,
    pub status: String,
    pub item_name: String,
    pub option_name: String,
    pub start_at: DateTime<Utc>,
    pub end_at: DateTime<Utc>,
    pub amount: i64,
    pub free_cancel_until: Option<DateTime<Utc>>,
}

pub async fn for_order(ctx: &Ctx, order_id: Uuid) -> PResult<Vec<BookingSummary>> {
    Ok(sqlx::query_as(
        "SELECT booking_no, kind, status, item_name, option_name, start_at, end_at, amount, free_cancel_until
         FROM bookings WHERE order_id = $1 ORDER BY start_at",
    )
    .bind(order_id)
    .fetch_all(&ctx.pool)
    .await?)
}

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct BookingView {
    pub booking_no: String,
    pub order_no: String,
    pub kind: String,
    pub status: String,
    /// 화면 문구용: confirming(결제 후 확정 중) · awaiting_approval · confirmed · cancelling · cancelled · failed · completed
    pub display_status: &'static str,
    pub item_name: String,
    pub option_name: String,
    pub start_at: DateTime<Utc>,
    pub end_at: DateTime<Utc>,
    pub guests: i16,
    pub amount: i64,
    pub supplier_ref: Option<String>,
    pub cancel_policy: Vec<PolicyRuleView>,
    pub free_cancel_until: Option<DateTime<Utc>>,
    pub approval_due_at: Option<DateTime<Utc>>,
    pub guest_name: Option<String>,
    pub guest_phone_masked: String,
    /// cancel 등 지금 할 수 있는 동작
    pub actions: Vec<&'static str>,
    pub server_time: DateTime<Utc>,
}

#[derive(sqlx::FromRow)]
struct ViewRow {
    order_no: String,
    kind: String,
    status: String,
    item_name: String,
    option_name: String,
    start_at: DateTime<Utc>,
    end_at: DateTime<Utc>,
    guests: i16,
    amount: i64,
    supplier_ref: Option<String>,
    cancel_policy: serde_json::Value,
    free_cancel_until: Option<DateTime<Utc>>,
    approval_due_at: Option<DateTime<Utc>>,
    guest_name: Option<String>,
    guest_phone_masked: String,
}

pub async fn view(ctx: &Ctx, booking_no: &str, viewer: Viewer<'_>) -> PResult<BookingView> {
    owned(&ctx.pool, booking_no, viewer, false).await?;
    let r: ViewRow = sqlx::query_as(
        "SELECT o.order_no, b.kind, b.status, b.item_name, b.option_name, b.start_at, b.end_at, b.guests, b.amount,
                b.supplier_ref, b.cancel_policy, b.free_cancel_until, b.approval_due_at, b.guest_name, b.guest_phone_masked
         FROM bookings b JOIN orders o ON o.id = b.order_id WHERE b.booking_no = $1",
    )
    .bind(booking_no)
    .fetch_one(&ctx.pool)
    .await?;
    let now = Utc::now();
    let display_status = match r.status.as_str() {
        "pending_payment" => "pending_payment",
        "booking" | "needs_review" => "confirming",
        "awaiting_approval" => "awaiting_approval",
        "confirmed" => "confirmed",
        "cancel_requested" => "cancelling",
        "cancelled" | "cancelled_by_supplier" => "cancelled",
        "failed" | "expired" => "failed",
        _ => "completed",
    };
    let actions = if rules::cancellable(&r.status, r.start_at, now).is_ok() {
        vec!["cancel"]
    } else {
        vec![]
    };
    Ok(BookingView {
        booking_no: booking_no.into(),
        order_no: r.order_no,
        kind: r.kind,
        status: r.status,
        display_status,
        item_name: r.item_name,
        option_name: r.option_name,
        start_at: r.start_at,
        end_at: r.end_at,
        guests: r.guests,
        amount: r.amount,
        supplier_ref: r.supplier_ref,
        cancel_policy: policy_view(
            &serde_json::from_value::<Vec<PolicyRule>>(r.cancel_policy).unwrap_or_default(),
        ),
        free_cancel_until: r.free_cancel_until,
        approval_due_at: r.approval_due_at,
        guest_name: r.guest_name,
        guest_phone_masked: r.guest_phone_masked,
        actions,
        server_time: now,
    })
}

// ---------------------------------------------------------------- 항공 연결 (BR-95)

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct FlightHandoff {
    pub url: String,
    pub notice: &'static str,
}

pub async fn flight_handoff(
    ctx: &Ctx,
    from: &str,
    to: &str,
    date: NaiveDate,
    adults: i16,
) -> PResult<FlightHandoff> {
    let ok = |s: &str| s.len() == 3 && s.chars().all(|c| c.is_ascii_uppercase());
    if !ok(from) || !ok(to) || from == to || !(1..=9).contains(&adults) {
        return Err(ProcessError::rule(
            400,
            "INVALID_QUERY",
            "출발지·도착지·인원을 확인해 주세요",
        ));
    }
    sqlx::query("INSERT INTO affiliate_clicks (partner, placement) VALUES ('flight_affiliate', 'flight_search')")
        .execute(&ctx.pool)
        .await?;
    Ok(FlightHandoff {
        url: format!(
            "{}?from={from}&to={to}&date={date}&adults={adults}",
            ctx.settings.flight_affiliate_url
        ),
        notice: "외부 사이트에서 예약·결제합니다. 결제와 취소는 해당 사이트에서 해 주세요.",
    })
}

// ---------------------------------------------------------------- 공통

pub async fn event(
    tx: &mut Transaction<'_, Postgres>,
    booking_id: Uuid,
    from: Option<&str>,
    to: &str,
    actor: &str,
    reason: &str,
) -> PResult<()> {
    sqlx::query(
        "INSERT INTO booking_events (booking_id, from_status, to_status, actor_type, reason) VALUES ($1, $2, $3, $4, $5)",
    )
    .bind(booking_id)
    .bind(from)
    .bind(to)
    .bind(actor)
    .bind(reason)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// "01.10(일)~01.12(화)" (KST)
pub fn period_text(start: DateTime<Utc>, end: DateTime<Utc>) -> String {
    const DAYS: [&str; 7] = ["월", "화", "수", "목", "금", "토", "일"];
    let f = |t: DateTime<Utc>| {
        let k = domain::time::to_kst(t);
        use chrono::Datelike;
        format!(
            "{}({})",
            k.format("%m.%d"),
            DAYS[k.weekday().num_days_from_monday() as usize]
        )
    };
    format!("{}~{}", f(start), f(end))
}
