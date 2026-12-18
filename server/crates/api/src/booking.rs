//! 예약 API (07-booking.md §5): 숙소·렌터카 검색, 견적, 예약 조회·취소, 공급사 웹훅, 항공 연결
use crate::auth::Principal;
use crate::commerce::idempotent;
use crate::error::ApiError;
use crate::AppState;
use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
    response::Response,
    Json,
};
use chrono::{DateTime, NaiveDate, Utc};
use infra::process::bookings::{
    self, BookingView, CancelAccepted, CancelPreview, FlightHandoff, OfferView, QuoteView,
    Schedule, Viewer,
};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};

fn viewer(p: &Principal) -> Viewer<'_> {
    match p {
        Principal::Guest { phone_hash } => Viewer::Phone(phone_hash),
        Principal::Order { order_no } => Viewer::Order(order_no),
    }
}

// ---------- 검색 ----------

#[derive(Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query)]
pub struct StaySearch {
    /// 지역 코드 (gangwon, jeju …)
    pub region: Option<String>,
    pub check_in: NaiveDate,
    pub check_out: NaiveDate,
    #[serde(default = "two")]
    pub adults: i16,
}
fn two() -> i16 {
    2
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct StayGroup {
    pub supplier: String,
    pub name: String,
    pub min_amount: i64,
    pub free_cancel_until: Option<DateTime<Utc>>,
    pub offers: Vec<OfferView>,
}

#[derive(Serialize, ToSchema)]
pub struct StayList {
    pub stays: Vec<StayGroup>,
}

#[utoipa::path(get, path = "/api/v1/stays", tag = "booking", params(StaySearch),
    responses((status = 200, body = StayList), (status = 400, body = crate::error::Problem)))]
pub async fn stays(
    State(s): State<AppState>,
    Query(q): Query<StaySearch>,
) -> Result<Json<StayList>, ApiError> {
    let offers = bookings::search(
        &s.ctx,
        Schedule::Stay {
            check_in: q.check_in,
            check_out: q.check_out,
        },
        q.region.as_deref(),
        q.adults,
    )
    .await?;
    // 숙소(공급사 × 이름)별로 묶는다. 가격 낮은 순 (BR-81 총액)
    let mut stays: Vec<StayGroup> = Vec::new();
    for o in offers {
        match stays
            .iter_mut()
            .find(|g| g.supplier == o.supplier && g.name == o.item_name)
        {
            Some(g) => {
                g.min_amount = g.min_amount.min(o.amount);
                g.free_cancel_until = g.free_cancel_until.max(o.free_cancel_until);
                g.offers.push(o);
            }
            None => stays.push(StayGroup {
                supplier: o.supplier.clone(),
                name: o.item_name.clone(),
                min_amount: o.amount,
                free_cancel_until: o.free_cancel_until,
                offers: vec![o],
            }),
        }
    }
    stays.sort_by_key(|g| g.min_amount);
    Ok(Json(StayList { stays }))
}

#[derive(Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query)]
pub struct CarSearch {
    pub region: Option<String>,
    pub pickup_at: DateTime<Utc>,
    pub return_at: DateTime<Utc>,
}

#[derive(Serialize, ToSchema)]
pub struct CarList {
    pub cars: Vec<OfferView>,
}

#[utoipa::path(get, path = "/api/v1/cars", tag = "booking", params(CarSearch),
    responses((status = 200, body = CarList), (status = 400, body = crate::error::Problem)))]
pub async fn cars(
    State(s): State<AppState>,
    Query(q): Query<CarSearch>,
) -> Result<Json<CarList>, ApiError> {
    let cars = bookings::search(
        &s.ctx,
        Schedule::Car {
            pickup_at: q.pickup_at,
            return_at: q.return_at,
        },
        q.region.as_deref(),
        1,
    )
    .await?;
    Ok(Json(CarList { cars }))
}

// ---------- 견적 ----------

#[derive(Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct QuoteRequest {
    /// 검색 결과의 offerId
    pub offer_id: String,
    /// 숙소
    pub check_in: Option<NaiveDate>,
    pub check_out: Option<NaiveDate>,
    /// 렌터카
    pub pickup_at: Option<DateTime<Utc>>,
    pub return_at: Option<DateTime<Utc>>,
    pub adults: Option<i16>,
    /// 검색 때 본 금액 → 바뀌었으면 changed=true (BR-82)
    pub expected_amount: Option<i64>,
}

#[utoipa::path(post, path = "/api/v1/booking-quotes", tag = "booking", request_body = QuoteRequest,
    responses((status = 201, body = QuoteView), (status = 409, body = crate::error::Problem, description = "SOLD_OUT · SUPPLIER_PAUSED")))]
pub async fn create_quote(
    State(s): State<AppState>,
    Json(req): Json<QuoteRequest>,
) -> Result<(StatusCode, Json<QuoteView>), ApiError> {
    let (schedule, default_guests) =
        match (req.check_in, req.check_out, req.pickup_at, req.return_at) {
            (Some(check_in), Some(check_out), None, None) => (
                Schedule::Stay {
                    check_in,
                    check_out,
                },
                2,
            ),
            (None, None, Some(pickup_at), Some(return_at)) => (
                Schedule::Car {
                    pickup_at,
                    return_at,
                },
                1,
            ),
            _ => {
                return Err(ApiError::BadRequest(
                    "INVALID_DATES",
                    "숙소는 checkIn·checkOut, 렌터카는 pickupAt·returnAt을 보내 주세요".into(),
                ))
            }
        };
    let q = bookings::quote(
        &s.ctx,
        &req.offer_id,
        schedule,
        req.adults.unwrap_or(default_guests),
        req.expected_amount,
    )
    .await?;
    Ok((StatusCode::CREATED, Json(q)))
}

// ---------- 예약 조회·취소 ----------

#[utoipa::path(get, path = "/api/v1/bookings/{bookingNo}", tag = "booking",
    params(("bookingNo" = String, Path)), security(("bearer" = [])),
    responses((status = 200, body = BookingView), (status = 404, body = crate::error::Problem)))]
pub async fn get_booking(
    State(s): State<AppState>,
    principal: Principal,
    Path(no): Path<String>,
) -> Result<Json<BookingView>, ApiError> {
    Ok(Json(bookings::view(&s.ctx, &no, viewer(&principal)).await?))
}

#[utoipa::path(get, path = "/api/v1/bookings/{bookingNo}/cancel-preview", tag = "booking",
    params(("bookingNo" = String, Path)), security(("bearer" = [])),
    responses((status = 200, body = CancelPreview), (status = 404, body = crate::error::Problem)))]
pub async fn cancel_preview(
    State(s): State<AppState>,
    principal: Principal,
    Path(no): Path<String>,
) -> Result<Json<CancelPreview>, ApiError> {
    Ok(Json(
        bookings::cancel_preview(&s.ctx, &no, viewer(&principal)).await?,
    ))
}

#[utoipa::path(post, path = "/api/v1/bookings/{bookingNo}/cancel", tag = "booking",
    params(("bookingNo" = String, Path), ("Idempotency-Key" = String, Header)), security(("bearer" = [])),
    responses((status = 202, body = CancelAccepted), (status = 409, body = crate::error::Problem, description = "NOT_CANCELLABLE")))]
pub async fn cancel(
    State(s): State<AppState>,
    principal: Principal,
    headers: HeaderMap,
    Path(no): Path<String>,
) -> Response {
    let raw = serde_json::json!({ "bookingNo": no });
    let st = s.clone();
    let p = principal.clone();
    idempotent(
        &s,
        "bookings.cancel",
        &principal,
        &headers,
        &raw,
        || async move {
            let hash = p.phone_hash().ok().map(|h| h.to_vec());
            let acc = bookings::request_cancel(&st.ctx, &no, viewer(&p), hash.as_deref()).await?;
            Ok((StatusCode::ACCEPTED, serde_json::to_value(acc).unwrap()))
        },
    )
    .await
}

// ---------- 공급사 웹훅 ----------

#[utoipa::path(post, path = "/api/v1/webhooks/suppliers/{code}", tag = "booking",
    params(("code" = String, Path)), request_body(content = String, description = "공급사 원문"),
    responses((status = 204), (status = 401, body = crate::error::Problem), (status = 404, body = crate::error::Problem)))]
pub async fn supplier_webhook(
    State(s): State<AppState>,
    Path(code): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<StatusCode, ApiError> {
    let hs: Vec<(String, String)> = headers
        .iter()
        .filter_map(|(k, v)| {
            v.to_str()
                .ok()
                .map(|v| (k.as_str().to_string(), v.to_string()))
        })
        .collect();
    bookings::webhook(&s.ctx, &code, &hs, &body).await?;
    Ok(StatusCode::NO_CONTENT)
}

// ---------- 항공 연결 ----------

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct FlightQuery {
    /// 출발 공항 (IATA, 예: GMP)
    pub from: String,
    /// 도착 공항 (예: CJU)
    pub to: String,
    pub date: NaiveDate,
    #[serde(default = "one")]
    pub adults: i16,
}
fn one() -> i16 {
    1
}

#[utoipa::path(get, path = "/api/v1/flights/handoff", tag = "booking", params(FlightQuery),
    responses((status = 200, body = FlightHandoff), (status = 400, body = crate::error::Problem)))]
pub async fn flight_handoff(
    State(s): State<AppState>,
    Query(q): Query<FlightQuery>,
) -> Result<Json<FlightHandoff>, ApiError> {
    Ok(Json(
        bookings::flight_handoff(&s.ctx, &q.from, &q.to, q.date, q.adults).await?,
    ))
}
