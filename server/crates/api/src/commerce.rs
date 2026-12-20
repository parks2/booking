//! 인증·주문·결제 API (05-api §2.1·2.3)
use crate::auth::Principal;
use crate::error::{problem_response, ApiError};
use crate::AppState;
use axum::{
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use domain::order::Purpose;
use infra::idempotency::{self, Begin};
use infra::process::{auth, orders, payments};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

// ---------- 인증 ----------

#[derive(Deserialize, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct OtpRequest {
    pub phone: String,
    /// purchase | order_lookup | refund | member_phone
    pub purpose: String,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct OtpResponse {
    pub verification_id: Uuid,
    pub expires_in: i64,
    pub resend_after: i64,
}

#[utoipa::path(post, path = "/api/v1/auth/otp", tag = "auth", request_body = OtpRequest,
    responses((status = 200, body = OtpResponse), (status = 400, body = crate::error::Problem), (status = 429, body = crate::error::Problem)))]
pub async fn send_otp(
    State(s): State<AppState>,
    ip: crate::client_ip::ClientIp,
    Json(req): Json<OtpRequest>,
) -> Result<Json<OtpResponse>, ApiError> {
    let phone = domain::phone::Phone::parse(&req.phone)
        .map_err(|e| ApiError::BadRequest("INVALID_PHONE", e.to_string()))?;
    // 가맹점 알림 번호 인증은 가맹점 API(`/contacts`)에서만 보낸다
    let purpose = auth::Purpose::parse(&req.purpose)
        .filter(|p| *p != auth::Purpose::PartnerContact)
        .ok_or_else(|| {
            ApiError::BadRequest("INVALID_PURPOSE", "purpose 값을 확인해 주세요".into())
        })?;
    let sent = auth::send_otp_from(&s.ctx, &phone, purpose, ip.0).await?;
    Ok(Json(OtpResponse {
        verification_id: sent.verification_id,
        expires_in: auth::OTP_TTL_SECS,
        resend_after: auth::RESEND_AFTER_SECS,
    }))
}

#[derive(Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct VerifyRequest {
    pub verification_id: Uuid,
    pub code: String,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct VerifyResponse {
    /// 인증한 번호로만 쓸 수 있는 토큰 (BR-12)
    pub guest_token: String,
    pub expires_in: i64,
}

#[utoipa::path(post, path = "/api/v1/auth/otp/verify", tag = "auth", request_body = VerifyRequest,
    responses((status = 200, body = VerifyResponse), (status = 400, body = crate::error::Problem)))]
pub async fn verify_otp(
    State(s): State<AppState>,
    Json(req): Json<VerifyRequest>,
) -> Result<Json<VerifyResponse>, ApiError> {
    let v = auth::verify_otp(&s.ctx, req.verification_id, &req.code).await?;
    Ok(Json(VerifyResponse {
        guest_token: s.jwt.guest(&v.phone_hash),
        expires_in: crate::auth::GUEST_TTL_SECS,
    }))
}

// ---------- 약관 ----------

#[derive(Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct Term {
    pub id: Uuid,
    pub kind: String,
    pub version: String,
    pub required: bool,
    pub body_url: String,
}

#[utoipa::path(get, path = "/api/v1/terms/current", tag = "auth", responses((status = 200, body = Vec<Term>)))]
pub async fn current_terms(State(s): State<AppState>) -> Result<Json<Vec<Term>>, ApiError> {
    let rows: Vec<Term> = sqlx::query_as(
        "SELECT DISTINCT ON (kind) id, kind, version, required, body_url FROM terms
         WHERE effective_at <= now() AND kind IN ('service','privacy','refund','marketing','minor_notice','travel_terms','privacy_third_party')
         ORDER BY kind, effective_at DESC",
    )
    .fetch_all(&s.pool)
    .await?;
    Ok(Json(rows))
}

// ---------- 멱등 처리 ----------

/// Idempotency-Key 필수 (BR-05). 같은 사람·같은 키면 처음 응답을 그대로 돌려준다
pub(crate) async fn idempotent<F, Fut>(
    s: &AppState,
    scope: &str,
    principal: &Principal,
    headers: &HeaderMap,
    body: &serde_json::Value,
    f: F,
) -> Response
where
    F: FnOnce() -> Fut,
    Fut: std::future::Future<Output = Result<(StatusCode, serde_json::Value), ApiError>>,
{
    let Some(key) = headers
        .get("idempotency-key")
        .and_then(|v| v.to_str().ok())
        .filter(|k| !k.is_empty() && k.len() <= 100)
    else {
        return ApiError::BadRequest(
            "IDEMPOTENCY_KEY_REQUIRED",
            "Idempotency-Key 헤더가 필요해요".into(),
        )
        .into_response();
    };
    let pkey = principal.key();
    let hash = idempotency::request_hash(body);
    match idempotency::begin(&s.pool, scope, &pkey, key, &hash).await {
        Err(e) => return ApiError::from(e).into_response(),
        Ok(Begin::Replay { status, body }) => return replay(status, body),
        Ok(Begin::InProgress) => {
            return ApiError::Rule(
                409,
                "IDEMPOTENCY_IN_PROGRESS",
                "같은 요청을 처리하고 있어요".into(),
            )
            .into_response()
        }
        Ok(Begin::Mismatch) => {
            return ApiError::Rule(
                422,
                "IDEMPOTENCY_CONFLICT",
                "같은 키로 다른 요청을 보냈어요".into(),
            )
            .into_response()
        }
        Ok(Begin::Proceed) => {}
    }
    let (status, body, is_problem) = match f().await {
        Ok((st, b)) => (st, b, false),
        Err(e) => {
            let (st, b) = e.status_and_body();
            (st, b, true)
        }
    };
    if let Err(e) = idempotency::complete(&s.pool, scope, &pkey, key, status.as_u16(), &body).await
    {
        tracing::error!(error = %e, "idempotency complete failed");
    }
    if is_problem {
        problem_response(status, body)
    } else {
        (status, Json(body)).into_response()
    }
}

fn replay(status: u16, body: serde_json::Value) -> Response {
    let st = StatusCode::from_u16(status).unwrap_or(StatusCode::OK);
    if body.get("code").is_some() && body.get("status").is_some() && !st.is_success() {
        problem_response(st, body)
    } else {
        (st, Json(body)).into_response()
    }
}

// ---------- 주문 ----------

/// 주문 품목. `type`: coupon(기본) · stay · car (BR-89 혼합 가능)
#[derive(Deserialize, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct OrderItemInput {
    #[serde(rename = "type", default = "coupon_type")]
    #[schema(example = "coupon")]
    pub item_type: String,
    /// coupon
    pub product_id: Option<Uuid>,
    /// coupon
    #[serde(default = "one")]
    pub quantity: i32,
    /// stay·car: POST /booking-quotes 결과
    pub quote_id: Option<Uuid>,
    /// stay: 투숙객 (전화번호가 없으면 구매자 번호)
    pub guest: Option<GuestIn>,
    /// car: 운전자
    pub driver: Option<DriverIn>,
}
fn one() -> i32 {
    1
}
fn coupon_type() -> String {
    "coupon".into()
}

#[derive(Deserialize, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct GuestIn {
    pub name: String,
    pub phone: Option<String>,
}

#[derive(Deserialize, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DriverIn {
    pub name: String,
    pub birth_year: i16,
    pub phone: Option<String>,
}

#[derive(Deserialize, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct RecipientIn {
    pub name: Option<String>,
    pub phone: String,
}

#[derive(Deserialize, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MessageCardIn {
    pub template_code: String,
    pub sender_name: String,
    pub message: String,
}

#[derive(Deserialize, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct BuyerIn {
    pub name: String,
    pub phone: String,
}

#[derive(Deserialize, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CreateOrderRequest {
    /// self | gift
    pub purpose: String,
    /// 1단계는 주문당 상품 1개
    pub items: Vec<OrderItemInput>,
    #[serde(default)]
    pub recipients: Vec<RecipientIn>,
    pub message_card: Option<MessageCardIn>,
    pub buyer: BuyerIn,
    pub agreed_term_ids: Vec<Uuid>,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct TossParams {
    pub order_id: String,
    pub order_name: String,
    pub amount: i64,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CreateOrderResponse {
    pub order_id: Uuid,
    pub order_no: String,
    pub subtotal: i64,
    pub discount: i64,
    pub total: i64,
    pub payment_due_at: chrono::DateTime<chrono::Utc>,
    /// 토스 결제창에 넘길 값
    pub toss: TossParams,
}

#[utoipa::path(post, path = "/api/v1/orders", tag = "orders", request_body = CreateOrderRequest,
    params(("Idempotency-Key" = String, Header)),
    security(("bearer" = [])),
    responses((status = 201, body = CreateOrderResponse), (status = 400, body = crate::error::Problem), (status = 409, body = crate::error::Problem)))]
pub async fn create_order(
    State(s): State<AppState>,
    principal: Principal,
    headers: HeaderMap,
    Json(req): Json<CreateOrderRequest>,
) -> Response {
    let raw = serde_json::to_value(&req).unwrap_or_default();
    let st = s.clone();
    let p = principal.clone();
    idempotent(
        &s,
        "orders.create",
        &principal,
        &headers,
        &raw,
        || async move {
            let phone_hash = p.phone_hash()?.to_vec();
            let purpose = match req.purpose.as_str() {
                "gift" => Purpose::Gift,
                "self" => Purpose::SelfUse,
                _ => {
                    return Err(ApiError::BadRequest(
                        "INVALID_PURPOSE",
                        "purpose는 self 또는 gift예요".into(),
                    ))
                }
            };
            let mut coupon = None;
            let mut booking_items = Vec::new();
            for item in &req.items {
                match item.item_type.as_str() {
                    "coupon" => {
                        let product_id = item.product_id.ok_or_else(|| {
                            ApiError::BadRequest("INVALID_ITEM", "productId가 필요해요".into())
                        })?;
                        let c = orders::CouponItemInput {
                            product_id,
                            quantity: item.quantity,
                        };
                        if coupon.replace(c).is_some() {
                            return Err(ApiError::BadRequest(
                                "ONE_COUPON_ONLY",
                                "쿠폰 상품은 주문당 1종만 담을 수 있어요".into(),
                            ));
                        }
                    }
                    "stay" | "car" => {
                        let quote_id = item.quote_id.ok_or_else(|| {
                            ApiError::BadRequest("INVALID_ITEM", "quoteId가 필요해요".into())
                        })?;
                        let (name, phone, birth) = match (&item.guest, &item.driver) {
                            (_, Some(d)) => (d.name.clone(), d.phone.clone(), Some(d.birth_year)),
                            (Some(g), None) => (g.name.clone(), g.phone.clone(), None),
                            (None, None) => {
                                return Err(ApiError::BadRequest(
                                    "GUEST_REQUIRED",
                                    "투숙객·운전자 정보가 필요해요".into(),
                                ))
                            }
                        };
                        booking_items.push(infra::process::bookings::BookingItemInput {
                            quote_id,
                            guest_name: name,
                            guest_phone: phone,
                            driver_birth_year: birth,
                        });
                    }
                    _ => {
                        return Err(ApiError::BadRequest(
                            "INVALID_ITEM",
                            "type은 coupon·stay·car예요".into(),
                        ))
                    }
                }
            }
            let created = orders::create_order(
                &st.ctx,
                &phone_hash,
                orders::CreateOrder {
                    purpose,
                    coupon,
                    bookings: booking_items,
                    recipients: req
                        .recipients
                        .iter()
                        .map(|r| orders::RecipientInput {
                            name: r.name.clone(),
                            phone: r.phone.clone(),
                        })
                        .collect(),
                    message_card: req.message_card.as_ref().map(|c| orders::MessageCardInput {
                        template_code: c.template_code.clone(),
                        sender_name: c.sender_name.clone(),
                        message: c.message.clone(),
                    }),
                    buyer_name: req.buyer.name.clone(),
                    buyer_phone: req.buyer.phone.clone(),
                    agreed_term_ids: req.agreed_term_ids.clone(),
                },
            )
            .await?;
            let body = CreateOrderResponse {
                order_id: created.order_id,
                toss: TossParams {
                    order_id: created.order_no.clone(),
                    order_name: created.order_name.clone(),
                    amount: created.total,
                },
                order_no: created.order_no,
                subtotal: created.subtotal,
                discount: created.discount,
                total: created.total,
                payment_due_at: created.payment_due_at,
            };
            Ok((StatusCode::CREATED, serde_json::to_value(body).unwrap()))
        },
    )
    .await
}

#[derive(Deserialize, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ConfirmRequest {
    pub payment_key: String,
    /// 토스 orderId = 우리 주문번호
    pub order_id: String,
    pub amount: i64,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ConfirmResponse {
    pub order_no: String,
    /// paid | confirming
    pub status: String,
    /// 주문 열람 토큰 (24시간, 이 주문 읽기 전용)
    pub order_access_token: String,
}

#[utoipa::path(post, path = "/api/v1/payments/toss/confirm", tag = "orders", request_body = ConfirmRequest,
    params(("Idempotency-Key" = String, Header)),
    security(("bearer" = [])),
    responses((status = 200, body = ConfirmResponse), (status = 202, body = ConfirmResponse),
              (status = 402, body = crate::error::Problem), (status = 409, body = crate::error::Problem)))]
pub async fn confirm_payment(
    State(s): State<AppState>,
    principal: Principal,
    headers: HeaderMap,
    Json(req): Json<ConfirmRequest>,
) -> Response {
    let raw = serde_json::to_value(&req).unwrap_or_default();
    let st = s.clone();
    let p = principal.clone();
    idempotent(
        &s,
        "payments.confirm",
        &principal,
        &headers,
        &raw,
        || async move {
            let phone_hash = p.phone_hash()?.to_vec();
            let out = payments::confirm(
                &st.ctx,
                &phone_hash,
                &req.payment_key,
                &req.order_id,
                req.amount,
            )
            .await?;
            let (status, code, order_no) = match out {
                payments::ConfirmOutcome::Paid { order_no } => (StatusCode::OK, "paid", order_no),
                payments::ConfirmOutcome::Confirming { order_no } => {
                    (StatusCode::ACCEPTED, "confirming", order_no)
                }
            };
            let body = ConfirmResponse {
                order_access_token: st.jwt.order(&order_no),
                order_no,
                status: code.into(),
            };
            Ok((status, serde_json::to_value(body).unwrap()))
        },
    )
    .await
}

#[utoipa::path(get, path = "/api/v1/orders/{orderNo}", tag = "orders",
    params(("orderNo" = String, Path)), security(("bearer" = [])),
    responses((status = 200, body = infra::process::orders::OrderView, description = "주문 상세 (결제 직후 2초 간격 폴링)"), (status = 404, body = crate::error::Problem)))]
pub async fn get_order(
    State(s): State<AppState>,
    principal: Principal,
    Path(order_no): Path<String>,
) -> Result<Json<orders::OrderView>, ApiError> {
    let view = match &principal {
        Principal::Guest { phone_hash } => {
            orders::order_view(&s.ctx, &order_no, Some(phone_hash)).await?
        }
        Principal::Order { order_no: allowed } if *allowed == order_no => {
            orders::order_view(&s.ctx, &order_no, None).await?
        }
        Principal::Order { .. } => return Err(ApiError::NotFound),
    };
    Ok(Json(view))
}
