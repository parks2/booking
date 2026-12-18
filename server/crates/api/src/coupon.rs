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
use infra::process::coupon_page::{self, CouponPage, ExtensionAccepted};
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
              (status = 410, body = crate::error::Problem, description = "LINK_REISSUED · COUPON_CANCELLED")))]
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
