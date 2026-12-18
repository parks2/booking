//! 휴대폰 번호로 보는 내 주문·내 이용권. 번호 인증 토큰(guestToken)만 받는다: 주문 열람 토큰은 그 주문 하나만 볼 수 있다
use crate::auth::Principal;
use crate::error::ApiError;
use crate::AppState;
use axum::{extract::State, Json};
use infra::process::mine::{self, OrderSummary, Trips};

#[utoipa::path(get, path = "/api/v1/me/orders", tag = "me", security(("bearer" = [])),
    responses((status = 200, body = Vec<OrderSummary>), (status = 401, body = crate::error::Problem)))]
pub async fn orders(
    State(s): State<AppState>,
    principal: Principal,
) -> Result<Json<Vec<OrderSummary>>, ApiError> {
    Ok(Json(mine::orders(&s.ctx, principal.phone_hash()?).await?))
}

#[utoipa::path(get, path = "/api/v1/me/trips", tag = "me", security(("bearer" = [])),
    responses((status = 200, body = Trips), (status = 401, body = crate::error::Problem)))]
pub async fn trips(
    State(s): State<AppState>,
    principal: Principal,
) -> Result<Json<Trips>, ApiError> {
    Ok(Json(mine::trips(&s.ctx, principal.phone_hash()?).await?))
}
