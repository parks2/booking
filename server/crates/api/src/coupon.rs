//! 쿠폰 발급 후 API: 7일 청약철회(BR-40), 받는 분 쿠폰 페이지·연장(05-api §2.4, BR-41)
use crate::auth::Principal;
use crate::commerce::idempotent;
use crate::error::ApiError;
use crate::AppState;
use axum::{
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    response::Response,
    Json,
};
use infra::process::bank_refunds::{
    self, AccountInput, Bank, RefundAccepted, RefundPreview, RefundRequestInput,
};
use infra::process::coupon_page::{self, CouponPage, ExtensionAccepted, SelfResent};
use infra::process::refunds::{self, WithdrawAccepted};
use uuid::Uuid;

#[utoipa::path(post, path = "/api/v1/orders/{orderNo}/coupons/{couponId}/withdraw", tag = "orders",
    params(("orderNo" = String, Path), ("couponId" = Uuid, Path), ("Idempotency-Key" = String, Header)),
    security(("bearer" = [])),
    responses((status = 202, body = WithdrawAccepted),
              (status = 409, body = crate::error::Problem, description = "NOT_WITHDRAWABLE · WITHDRAWAL_EXPIRED · REFUND_IN_PROGRESS")))]
pub async fn withdraw(
    State(s): State<AppState>,
    principal: Principal,
    headers: HeaderMap,
    Path((order_no, coupon_id)): Path<(String, Uuid)>,
) -> Response {
    let raw = serde_json::json!({ "orderNo": order_no, "couponId": coupon_id });
    let st = s.clone();
    let p = principal.clone();
    idempotent(
        &s,
        "coupons.withdraw",
        &principal,
        &headers,
        &raw,
        || async move {
            // 청약철회는 번호 인증한 구매자만 (주문 열람 토큰으로는 안 됨)
            let hash = p.phone_hash()?.to_vec();
            let acc = refunds::withdraw(&st.ctx, &order_no, coupon_id, &hash).await?;
            Ok((StatusCode::ACCEPTED, serde_json::to_value(acc).unwrap()))
        },
    )
    .await
}

#[utoipa::path(get, path = "/api/v1/g/{token}", tag = "coupon",
    params(("token" = String, Path)),
    responses((status = 200, body = CouponPage), (status = 404, body = crate::error::Problem),
              (status = 410, body = crate::error::Problem, description = "LINK_GONE (reason: reissued · revoked · cancelled)")))]
pub async fn page(
    State(s): State<AppState>,
    Path(token): Path<String>,
) -> Result<Json<CouponPage>, ApiError> {
    Ok(Json(coupon_page::page(&s.ctx, &token).await?))
}

#[utoipa::path(post, path = "/api/v1/g/{token}/extend", tag = "coupon",
    params(("token" = String, Path)),
    responses((status = 202, body = ExtensionAccepted), (status = 409, body = crate::error::Problem, description = "NOT_EXTENDABLE")))]
pub async fn extend(
    State(s): State<AppState>,
    Path(token): Path<String>,
) -> Result<(StatusCode, Json<ExtensionAccepted>), ApiError> {
    Ok((
        StatusCode::ACCEPTED,
        Json(coupon_page::request_extension(&s.ctx, &token).await?),
    ))
}

/// 셀프 재발송 (BR-29): 같은 쿠폰번호·같은 링크, 발급 때 방식 그대로. 하루 3번, 누적 5번
#[utoipa::path(post, path = "/api/v1/g/{token}/resend", tag = "coupon",
    params(("token" = String, Path)),
    responses((status = 202, body = SelfResent),
              (status = 410, body = crate::error::Problem, description = "LINK_GONE"),
              (status = 422, body = crate::error::Problem, description = "COUPON_NOT_ACTIVE · PII_PURGED"),
              (status = 429, body = crate::error::Problem, description = "RESEND_LIMIT")))]
pub async fn resend(
    State(s): State<AppState>,
    Path(token): Path<String>,
) -> Result<(StatusCode, Json<SelfResent>), ApiError> {
    Ok((
        StatusCode::ACCEPTED,
        Json(coupon_page::resend(&s.ctx, &token).await?),
    ))
}

/// 만료 후 환불 미리보기 (BR-42): ≤5만원 90%, >5만원 95%, 원 미만 버림
#[utoipa::path(get, path = "/api/v1/g/{token}/refund-preview", tag = "coupon",
    params(("token" = String, Path)),
    responses((status = 200, body = RefundPreview), (status = 410, body = crate::error::Problem, description = "LINK_GONE")))]
pub async fn refund_preview(
    State(s): State<AppState>,
    Path(token): Path<String>,
) -> Result<Json<RefundPreview>, ApiError> {
    Ok(Json(bank_refunds::preview(&s.ctx, &token).await?))
}

/// 만료 후 환불 신청 (BR-42). 구매자 번호로 OTP 인증한 guest 토큰 · Idempotency-Key
#[utoipa::path(post, path = "/api/v1/g/{token}/refund-requests", tag = "coupon",
    params(("token" = String, Path), ("Idempotency-Key" = String, Header)),
    request_body = RefundRequestInput, security(("bearer" = [])),
    responses((status = 202, body = RefundAccepted),
              (status = 400, body = crate::error::Problem, description = "TERMS_REQUIRED"),
              (status = 403, body = crate::error::Problem, description = "NOT_REQUESTER · FEATURE_DISABLED (선물 받은 분, BR-43)"),
              (status = 409, body = crate::error::Problem, description = "NOT_REFUNDABLE · ALREADY_USED · REFUND_IN_PROGRESS"),
              (status = 422, body = crate::error::Problem, description = "INVALID_BANK · INVALID_ACCOUNT · INVALID_HOLDER")))]
pub async fn refund_request(
    State(s): State<AppState>,
    principal: Principal,
    headers: HeaderMap,
    Path(token): Path<String>,
    Json(body): Json<RefundRequestInput>,
) -> Response {
    // 멱등 응답 저장에는 계좌 원문을 넣지 않는다 (요청 지문만)
    let raw = serde_json::json!({ "token": token, "bank": body.account.bank_code,
        "account": hex::encode(s.ctx.crypto.hash(&body.account.account_no)), "holder": body.account.account_holder });
    let st = s.clone();
    let p = principal.clone();
    idempotent(
        &s,
        "coupons.refund_request",
        &principal,
        &headers,
        &raw,
        || async move {
            let hash = p.phone_hash()?.to_vec();
            let acc = bank_refunds::request(&st.ctx, &token, &hash, &body).await?;
            Ok((StatusCode::ACCEPTED, serde_json::to_value(acc).unwrap()))
        },
    )
    .await
}

/// 예금주 확인이 안 된 환불 계좌 바꾸기 → 다시 확인
#[utoipa::path(put, path = "/api/v1/g/{token}/refund-account", tag = "coupon",
    params(("token" = String, Path)), request_body = AccountInput, security(("bearer" = [])),
    responses((status = 200, body = RefundAccepted),
              (status = 409, body = crate::error::Problem, description = "ACCOUNT_LOCKED")))]
pub async fn refund_account(
    State(s): State<AppState>,
    principal: Principal,
    Path(token): Path<String>,
    Json(body): Json<AccountInput>,
) -> Result<Json<RefundAccepted>, ApiError> {
    let hash = principal.phone_hash()?.to_vec();
    Ok(Json(
        bank_refunds::update_account(&s.ctx, &token, &hash, &body).await?,
    ))
}

/// 환불 계좌 은행 목록
#[utoipa::path(get, path = "/api/v1/banks", tag = "coupon", responses((status = 200, body = Vec<Bank>)))]
pub async fn banks() -> Json<Vec<Bank>> {
    Json(bank_refunds::banks())
}
