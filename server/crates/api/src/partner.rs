//! 가맹점 어드민 API `/api/partner/v1` (05-api §3, 08-partner-admin). 운영 어드민과 토큰 종류·세션이 분리돼 있다.
//! 이번 구간: 로그인·로그아웃·비밀번호 바꾸기, 내 가맹점 정산 보기(대표 계정)
use crate::admin::csv_response;
use crate::auth::Kind;
use crate::error::ApiError;
use crate::AppState;
use axum::{
    extract::{FromRequestParts, Path, Query, State},
    http::request::Parts,
    routing::{get, post, put},
    Json, Router,
};
use infra::process::paging::{Page, PageParams};
use infra::process::partner_auth::{self as pa, MerchantUser};
use infra::process::settlements::{self as st, PartnerSettlement, PartnerSettlementView};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

/// 가맹점 토큰 → 살아 있는 세션의 계정 (정지·가맹점 해지·로그아웃이면 401)
pub struct PartnerSession {
    pub user: MerchantUser,
    pub sid: Uuid,
}

impl<S> FromRequestParts<S> for PartnerSession
where
    S: Send + Sync,
    AppState: axum::extract::FromRef<S>,
{
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let app = <AppState as axum::extract::FromRef<S>>::from_ref(state);
        let token = parts
            .headers
            .get(axum::http::header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("Bearer "))
            .ok_or(ApiError::Unauthorized)?;
        let c = app.jwt.verify(token).ok_or(ApiError::Unauthorized)?;
        let (id, sid) = match (c.kind, c.sub, c.sid) {
            (Kind::Partner, Some(sub), Some(sid)) => (
                Uuid::parse_str(&sub).map_err(|_| ApiError::Unauthorized)?,
                Uuid::parse_str(&sid).map_err(|_| ApiError::Unauthorized)?,
            ),
            _ => return Err(ApiError::Unauthorized),
        };
        let user = pa::session_user(&app.ctx, id, sid)
            .await?
            .ok_or(ApiError::Unauthorized)?;
        Ok(PartnerSession { user, sid })
    }
}

#[derive(Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PartnerLoginRequest {
    pub login_id: String,
    pub password: String,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PartnerLoginResponse {
    pub token: String,
    pub expires_in: i64,
    pub user: MerchantUser,
}

#[utoipa::path(operation_id = "partner_login", post, path = "/api/partner/v1/auth/login", tag = "partner",
    request_body = PartnerLoginRequest,
    responses((status = 200, body = PartnerLoginResponse),
              (status = 401, body = crate::error::Problem, description = "LOGIN_FAILED"),
              (status = 429, body = crate::error::Problem, description = "LOGIN_LOCKED")))]
pub async fn login(
    State(s): State<AppState>,
    ip: crate::client_ip::ClientIp,
    Json(r): Json<PartnerLoginRequest>,
) -> Result<Json<PartnerLoginResponse>, ApiError> {
    let user = pa::login(&s.ctx, &r.login_id, &r.password, ip.0).await?;
    let sid = pa::create_session(&s.ctx, user.id).await?;
    Ok(Json(PartnerLoginResponse {
        token: s.jwt.partner(user.id, sid),
        expires_in: crate::auth::PARTNER_TTL_SECS,
        user,
    }))
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct PartnerLogoutParams {
    /// true면 이 계정의 모든 기기에서 로그아웃
    #[serde(default)]
    pub all: bool,
}

#[derive(Serialize, ToSchema)]
pub struct PartnerLogoutResponse {
    pub revoked: i64,
}

#[utoipa::path(operation_id = "partner_logout", post, path = "/api/partner/v1/auth/logout", tag = "partner", security(("bearer" = [])),
    params(PartnerLogoutParams), responses((status = 200, body = PartnerLogoutResponse)))]
pub async fn logout(
    State(s): State<AppState>,
    session: PartnerSession,
    Query(p): Query<PartnerLogoutParams>,
) -> Result<Json<PartnerLogoutResponse>, ApiError> {
    let revoked = pa::logout(&s.ctx, &session.user, session.sid, p.all).await?;
    Ok(Json(PartnerLogoutResponse { revoked }))
}

#[utoipa::path(operation_id = "partner_me", get, path = "/api/partner/v1/me", tag = "partner", security(("bearer" = [])),
    responses((status = 200, body = MerchantUser), (status = 401, body = crate::error::Problem)))]
pub async fn me(session: PartnerSession) -> Json<MerchantUser> {
    Json(session.user)
}

#[derive(Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ChangePasswordRequest {
    pub current_password: String,
    /// 10자 이상, 문자와 숫자 섞기, 아이디 넣지 않기
    pub new_password: String,
}

/// 비밀번호 바꾸기 (임시 비밀번호도). 지금 기기만 남기고 다른 세션은 끊는다
#[utoipa::path(operation_id = "partner_change_password", put, path = "/api/partner/v1/me/password", tag = "partner", security(("bearer" = [])),
    request_body = ChangePasswordRequest,
    responses((status = 200, body = MerchantUser),
              (status = 422, body = crate::error::Problem, description = "WRONG_PASSWORD · WEAK_PASSWORD")))]
pub async fn change_password(
    State(s): State<AppState>,
    session: PartnerSession,
    Json(r): Json<ChangePasswordRequest>,
) -> Result<Json<MerchantUser>, ApiError> {
    Ok(Json(
        pa::change_password(
            &s.ctx,
            &session.user,
            session.sid,
            &r.current_password,
            &r.new_password,
        )
        .await?,
    ))
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct PartnerSettlementParams {
    /// 연도 (예: 2026). 비우면 전체
    pub year: Option<i32>,
}

/// 내 가맹점 정산 목록 (대표 계정, 확정·지급분)
#[utoipa::path(operation_id = "partner_settlements", get, path = "/api/partner/v1/settlements", tag = "partner", security(("bearer" = [])),
    params(PartnerSettlementParams, PageParams),
    responses((status = 200, body = Page<PartnerSettlement>),
              (status = 403, body = crate::error::Problem, description = "FORBIDDEN(직원 계정) · PASSWORD_CHANGE_REQUIRED")))]
pub async fn settlements(
    State(s): State<AppState>,
    session: PartnerSession,
    Query(f): Query<PartnerSettlementParams>,
    Query(pg): Query<PageParams>,
) -> Result<Json<Page<PartnerSettlement>>, ApiError> {
    Ok(Json(
        st::partner_list(&s.ctx, &session.user, f.year, &pg).await?,
    ))
}

#[utoipa::path(operation_id = "partner_settlement", get, path = "/api/partner/v1/settlements/{id}", tag = "partner", security(("bearer" = [])),
    params(("id" = Uuid, Path)), responses((status = 200, body = PartnerSettlementView), (status = 404, body = crate::error::Problem)))]
pub async fn settlement(
    State(s): State<AppState>,
    session: PartnerSession,
    Path(id): Path<Uuid>,
) -> Result<Json<PartnerSettlementView>, ApiError> {
    Ok(Json(st::partner_detail(&s.ctx, &session.user, id).await?))
}

#[utoipa::path(operation_id = "partner_settlement_csv", get, path = "/api/partner/v1/settlements/{id}/export.csv", tag = "partner", security(("bearer" = [])),
    params(("id" = Uuid, Path)), responses((status = 200, content_type = "text/csv", body = String)))]
pub async fn settlement_csv(
    State(s): State<AppState>,
    session: PartnerSession,
    Path(id): Path<Uuid>,
) -> Result<axum::response::Response, ApiError> {
    Ok(csv_response(
        st::partner_csv(&s.ctx, &session.user, id).await?,
    ))
}

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/auth/login", post(login))
        .route("/auth/logout", post(logout))
        .route("/me", get(me))
        .route("/me/password", put(change_password))
        .route("/settlements", get(settlements))
        .route("/settlements/{id}", get(settlement))
        .route("/settlements/{id}/export.csv", get(settlement_csv))
}
