//! 가맹점 어드민 API `/api/partner/v1` (05-api §3, 08-partner-admin). 운영 어드민과 토큰 종류·세션이 분리돼 있다.
//! 로그인·로그아웃·비밀번호 바꾸기, 내 가맹점 정산 보기(대표 계정), 쿠폰 조회·사용 처리·당일 취소·사용 내역(직원 PIN)
use crate::admin::csv_response;
use crate::auth::Kind;
use crate::error::ApiError;
use crate::AppState;
use axum::{
    extract::{FromRequestParts, Path, Query, State},
    http::request::Parts,
    routing::{delete, get, post, put},
    Json, Router,
};
use infra::process::paging::{Page, PageParams};
use infra::process::partner_alerts::{
    self as palert, ContactStarted, NewContact, NotifySettings, PartnerContact,
};
use infra::process::partner_auth::{self as pa, MerchantUser};
use infra::process::partner_auth::{IssuedPassword, MerchantAccount, NewStaffAccount};
use infra::process::partner_bookings::{
    self as pb, BookingFilter, BookingToday, CalendarDay, CalendarUpdate, PartnerBooking,
    PartnerBookingDetail, PartnerRoom, RejectRequest, RevealedPhone, RoomCalendar,
};
use infra::process::partner_coupons::{self as pc, CouponCheck, PinStatus, Redeemed, Redemptions};
use infra::process::partner_notices::{self as pn, PartnerNotice};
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

// ── 쿠폰 확인·사용 처리 (BR-45·46) ──

#[utoipa::path(operation_id = "partner_pin_status", get, path = "/api/partner/v1/me/pin", tag = "partner", security(("bearer" = [])),
    responses((status = 200, body = PinStatus)))]
pub async fn pin_status(
    State(s): State<AppState>,
    session: PartnerSession,
) -> Result<Json<PinStatus>, ApiError> {
    Ok(Json(pc::pin_status(&s.ctx, &session.user).await?))
}

#[derive(Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SetPinRequest {
    /// 본인 확인용 로그인 비밀번호
    pub password: String,
    /// 숫자 6자리 (같은 숫자 반복·연속 숫자 안 됨)
    pub pin: String,
}

/// 직원 PIN 정하기·바꾸기 (BR-45, 90일마다 바꾸기 권장)
#[utoipa::path(operation_id = "partner_set_pin", put, path = "/api/partner/v1/me/pin", tag = "partner", security(("bearer" = [])),
    request_body = SetPinRequest,
    responses((status = 200, body = PinStatus), (status = 422, body = crate::error::Problem, description = "WRONG_PASSWORD · WEAK_PIN")))]
pub async fn set_pin(
    State(s): State<AppState>,
    session: PartnerSession,
    Json(r): Json<SetPinRequest>,
) -> Result<Json<PinStatus>, ApiError> {
    Ok(Json(
        pc::set_pin(&s.ctx, &session.user, &r.password, &r.pin).await?,
    ))
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct LookupParams {
    /// 쿠폰번호 12자리 (하이픈·공백 무시). 쿠폰 QR·바코드 값도 같은 번호
    pub code: String,
}

/// 쿠폰 조회: 이 가맹점의 직접 발행 쿠폰만. 모든 조회를 남기고, 없는 번호를 10분에 30번 넘게 찾으면 429
#[utoipa::path(operation_id = "partner_coupon_lookup", get, path = "/api/partner/v1/coupons/lookup", tag = "partner", security(("bearer" = [])),
    params(LookupParams),
    responses((status = 200, body = CouponCheck),
              (status = 404, body = crate::error::Problem, description = "COUPON_NOT_FOUND"),
              (status = 422, body = crate::error::Problem, description = "INVALID_CODE"),
              (status = 429, body = crate::error::Problem, description = "LOOKUP_LOCKED")))]
pub async fn lookup(
    State(s): State<AppState>,
    session: PartnerSession,
    ip: crate::client_ip::ClientIp,
    Query(q): Query<LookupParams>,
) -> Result<Json<CouponCheck>, ApiError> {
    Ok(Json(
        pc::lookup(&s.ctx, &session.user, &q.code, ip.0).await?,
    ))
}

#[derive(Deserialize, ToSchema)]
pub struct PinRequest {
    /// 로그인한 직원의 PIN 6자리
    pub pin: String,
}

/// 사용 처리 (직원 PIN). 같은 직원의 10분 안 재요청은 같은 결과
#[utoipa::path(operation_id = "partner_redeem", post, path = "/api/partner/v1/coupons/{id}/redeem", tag = "partner", security(("bearer" = [])),
    params(("id" = Uuid, Path)), request_body = PinRequest,
    responses((status = 200, body = Redeemed),
              (status = 409, body = crate::error::Problem, description = "NOT_REDEEMABLE · PIN_NOT_SET · MERCHANT_SUSPENDED"),
              (status = 422, body = crate::error::Problem, description = "WRONG_PIN"),
              (status = 429, body = crate::error::Problem, description = "COUPON_PIN_LOCKED · MERCHANT_PIN_LOCKED")))]
pub async fn redeem(
    State(s): State<AppState>,
    session: PartnerSession,
    ip: crate::client_ip::ClientIp,
    Path(id): Path<Uuid>,
    Json(r): Json<PinRequest>,
) -> Result<Json<Redeemed>, ApiError> {
    Ok(Json(
        pc::redeem(&s.ctx, &session.user, id, &r.pin, ip.0).await?,
    ))
}

/// 사용 취소 (BR-46): 사용 처리한 당일, 이 매장, 정산 전
#[utoipa::path(operation_id = "partner_redeem_cancel", post, path = "/api/partner/v1/coupons/{id}/redeem-cancel", tag = "partner", security(("bearer" = [])),
    params(("id" = Uuid, Path)), request_body = PinRequest,
    responses((status = 200, body = CouponCheck), (status = 409, body = crate::error::Problem, description = "CANCEL_NOT_ALLOWED")))]
pub async fn redeem_cancel(
    State(s): State<AppState>,
    session: PartnerSession,
    ip: crate::client_ip::ClientIp,
    Path(id): Path<Uuid>,
    Json(r): Json<PinRequest>,
) -> Result<Json<CouponCheck>, ApiError> {
    Ok(Json(
        pc::cancel_redeem(&s.ctx, &session.user, id, &r.pin, ip.0).await?,
    ))
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct RedemptionParams {
    /// YYYY-MM-DD (KST, 기본 오늘)
    pub date: Option<chrono::NaiveDate>,
}

#[utoipa::path(operation_id = "partner_redemptions", get, path = "/api/partner/v1/redemptions", tag = "partner", security(("bearer" = [])),
    params(RedemptionParams), responses((status = 200, body = Redemptions)))]
pub async fn redemptions(
    State(s): State<AppState>,
    session: PartnerSession,
    Query(q): Query<RedemptionParams>,
) -> Result<Json<Redemptions>, ApiError> {
    Ok(Json(pc::redemptions(&s.ctx, &session.user, q.date).await?))
}

// ---------------------------------------------------------------- 예약·객실 (08-partner-admin §4.1)

#[utoipa::path(operation_id = "partner_bookings_today", get, path = "/api/partner/v1/bookings/today", tag = "partner", security(("bearer" = [])),
    responses((status = 200, body = BookingToday)))]
pub async fn bookings_today(
    State(s): State<AppState>,
    session: PartnerSession,
) -> Result<Json<BookingToday>, ApiError> {
    Ok(Json(pb::today(&s.ctx, &session.user).await?))
}

/// 내 숙소 예약 목록: 승인 대기 먼저, 그다음 체크인 날짜 순
#[utoipa::path(operation_id = "partner_bookings", get, path = "/api/partner/v1/bookings", tag = "partner", security(("bearer" = [])),
    params(BookingFilter, PageParams), responses((status = 200, body = Page<PartnerBooking>)))]
pub async fn bookings(
    State(s): State<AppState>,
    session: PartnerSession,
    Query(f): Query<BookingFilter>,
    Query(p): Query<PageParams>,
) -> Result<Json<Page<PartnerBooking>>, ApiError> {
    Ok(Json(pb::list(&s.ctx, &session.user, &f, &p).await?))
}

#[utoipa::path(operation_id = "partner_booking", get, path = "/api/partner/v1/bookings/{no}", tag = "partner", security(("bearer" = [])),
    params(("no" = String, Path)),
    responses((status = 200, body = PartnerBookingDetail), (status = 404, body = crate::error::Problem)))]
pub async fn booking(
    State(s): State<AppState>,
    session: PartnerSession,
    Path(no): Path<String>,
) -> Result<Json<PartnerBookingDetail>, ApiError> {
    Ok(Json(pb::detail(&s.ctx, &session.user, &no).await?))
}

/// 투숙객 연락처 원문 (체크인 3일 전 ~ 체크아웃 다음 날, 열람 기록)
#[utoipa::path(operation_id = "partner_booking_reveal_phone", post, path = "/api/partner/v1/bookings/{no}/reveal-phone", tag = "partner", security(("bearer" = [])),
    params(("no" = String, Path)),
    responses((status = 200, body = RevealedPhone), (status = 403, body = crate::error::Problem, description = "CONTACT_CLOSED")))]
pub async fn booking_reveal_phone(
    State(s): State<AppState>,
    session: PartnerSession,
    ip: crate::client_ip::ClientIp,
    Path(no): Path<String>,
) -> Result<Json<RevealedPhone>, ApiError> {
    Ok(Json(
        pb::reveal_phone(&s.ctx, &session.user, &no, ip.0).await?,
    ))
}

/// 승인 (대표만). 마감이 지났으면 409 APPROVAL_EXPIRED
#[utoipa::path(operation_id = "partner_booking_approve", post, path = "/api/partner/v1/bookings/{no}/approve", tag = "partner", security(("bearer" = [])),
    params(("no" = String, Path)),
    responses((status = 200, body = PartnerBookingDetail), (status = 403, body = crate::error::Problem), (status = 409, body = crate::error::Problem)))]
pub async fn booking_approve(
    State(s): State<AppState>,
    session: PartnerSession,
    Path(no): Path<String>,
) -> Result<Json<PartnerBookingDetail>, ApiError> {
    pb::approve(&s.ctx, &session.user, &no).await?;
    Ok(Json(pb::detail(&s.ctx, &session.user, &no).await?))
}

/// 거절 (대표만) → 재고 복구, 고객 전액 환불
#[utoipa::path(operation_id = "partner_booking_reject", post, path = "/api/partner/v1/bookings/{no}/reject", tag = "partner", security(("bearer" = [])),
    params(("no" = String, Path)), request_body = RejectRequest,
    responses((status = 200, body = PartnerBookingDetail), (status = 422, body = crate::error::Problem)))]
pub async fn booking_reject(
    State(s): State<AppState>,
    session: PartnerSession,
    Path(no): Path<String>,
    Json(r): Json<RejectRequest>,
) -> Result<Json<PartnerBookingDetail>, ApiError> {
    pb::reject(&s.ctx, &session.user, &no, &r).await?;
    Ok(Json(pb::detail(&s.ctx, &session.user, &no).await?))
}

#[utoipa::path(operation_id = "partner_booking_check_in", post, path = "/api/partner/v1/bookings/{no}/check-in", tag = "partner", security(("bearer" = [])),
    params(("no" = String, Path)),
    responses((status = 200, body = PartnerBookingDetail), (status = 409, body = crate::error::Problem)))]
pub async fn booking_check_in(
    State(s): State<AppState>,
    session: PartnerSession,
    Path(no): Path<String>,
) -> Result<Json<PartnerBookingDetail>, ApiError> {
    Ok(Json(pb::check_in(&s.ctx, &session.user, &no).await?))
}

/// 노쇼 신고 (체크인 시각 ~ 다음 날 12시). 운영자가 확인한다
#[utoipa::path(operation_id = "partner_booking_no_show", post, path = "/api/partner/v1/bookings/{no}/no-show", tag = "partner", security(("bearer" = [])),
    params(("no" = String, Path)),
    responses((status = 200, body = PartnerBookingDetail), (status = 409, body = crate::error::Problem)))]
pub async fn booking_no_show(
    State(s): State<AppState>,
    session: PartnerSession,
    Path(no): Path<String>,
) -> Result<Json<PartnerBookingDetail>, ApiError> {
    Ok(Json(pb::report_no_show(&s.ctx, &session.user, &no).await?))
}

#[utoipa::path(operation_id = "partner_rooms", get, path = "/api/partner/v1/rooms", tag = "partner", security(("bearer" = [])),
    responses((status = 200, body = Vec<PartnerRoom>)))]
pub async fn rooms(
    State(s): State<AppState>,
    session: PartnerSession,
) -> Result<Json<Vec<PartnerRoom>>, ApiError> {
    Ok(Json(pb::rooms(&s.ctx, &session.user).await?))
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct MonthParams {
    /// YYYY-MM
    pub month: String,
}

#[utoipa::path(operation_id = "partner_room_calendar", get, path = "/api/partner/v1/rooms/{id}/calendar", tag = "partner", security(("bearer" = [])),
    params(("id" = Uuid, Path), MonthParams), responses((status = 200, body = RoomCalendar)))]
pub async fn room_calendar(
    State(s): State<AppState>,
    session: PartnerSession,
    Path(id): Path<Uuid>,
    Query(q): Query<MonthParams>,
) -> Result<Json<RoomCalendar>, ApiError> {
    Ok(Json(
        pb::calendar(&s.ctx, &session.user, id, &q.month).await?,
    ))
}

/// 재고 수·판매 중지 바꾸기 (대표만). 팔린 수보다 적게 줄이면 422 BELOW_SOLD
#[utoipa::path(operation_id = "partner_room_calendar_update", put, path = "/api/partner/v1/rooms/{id}/calendar", tag = "partner", security(("bearer" = [])),
    params(("id" = Uuid, Path)), request_body = CalendarUpdate,
    responses((status = 200, body = Vec<CalendarDay>), (status = 422, body = crate::error::Problem)))]
pub async fn room_calendar_update(
    State(s): State<AppState>,
    session: PartnerSession,
    Path(id): Path<Uuid>,
    Json(r): Json<CalendarUpdate>,
) -> Result<Json<Vec<CalendarDay>>, ApiError> {
    Ok(Json(
        pb::update_calendar(&s.ctx, &session.user, id, &r).await?,
    ))
}

// ---------------------------------------------------------------- 안내 팝업 (BR-112·113)

/// `partner_notice` 채널을 한 연결로 LISTEN 해 가맹점 id를 화면 연결들에 나눠 준다
#[derive(Default)]
pub struct NoticeHub {
    tx: tokio::sync::OnceCell<tokio::sync::broadcast::Sender<Uuid>>,
}

impl NoticeHub {
    async fn subscribe(&self, pool: &sqlx::PgPool) -> tokio::sync::broadcast::Receiver<Uuid> {
        let tx = self
            .tx
            .get_or_init(|| async {
                let (tx, _) = tokio::sync::broadcast::channel(256);
                let out = tx.clone();
                let pool = pool.clone();
                // 첫 LISTEN은 끝날 때까지 기다린다: 첫 화면이 열린 직후에 온 안내를 놓치지 않게
                let first = Self::listen(&pool).await;
                tokio::spawn(async move {
                    let mut listener = first;
                    loop {
                        if let Some(mut l) = listener.take() {
                            while let Ok(n) = l.recv().await {
                                if let Ok(id) = Uuid::parse_str(n.payload()) {
                                    let _ = out.send(id);
                                }
                            }
                        }
                        tokio::time::sleep(std::time::Duration::from_secs(5)).await;
                        listener = Self::listen(&pool).await;
                    }
                });
                tx
            })
            .await;
        tx.subscribe()
    }

    async fn listen(pool: &sqlx::PgPool) -> Option<sqlx::postgres::PgListener> {
        match sqlx::postgres::PgListener::connect_with(pool).await {
            Ok(mut l) => match l.listen("partner_notice").await {
                Ok(()) => Some(l),
                Err(e) => {
                    tracing::warn!(error = %e, "partner_notice LISTEN 실패");
                    None
                }
            },
            Err(e) => {
                tracing::warn!(error = %e, "partner_notice 연결 실패");
                None
            }
        }
    }
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct NoticeEvent {
    /// 확인 안 한 팝업 수 (바뀔 때마다)
    pub unacked: i64,
}

/// SSE: 처음에 한 번, 그 뒤 안내가 오거나 누가 확인할 때마다 `notice` 이벤트(`{unacked}`).
/// 30초마다 keep-alive, 1분마다 세션을 다시 확인해 끊긴 세션이면 스트림을 닫는다
#[utoipa::path(operation_id = "partner_events", get, path = "/api/partner/v1/events", tag = "partner", security(("bearer" = [])),
    responses((status = 200, description = "text/event-stream: event=notice, data=NoticeEvent")))]
pub async fn events(
    State(s): State<AppState>,
    session: PartnerSession,
) -> Result<
    axum::response::sse::Sse<
        impl futures_util::Stream<Item = Result<axum::response::sse::Event, std::convert::Infallible>>,
    >,
    ApiError,
> {
    use axum::response::sse::{Event, KeepAlive, Sse};
    session.user.require_ready()?;
    let rx = s.notices.subscribe(&s.pool).await;
    let merchant = session.user.merchant_id;
    let mut check = tokio::time::interval(std::time::Duration::from_secs(60));
    check.reset();
    struct St {
        rx: tokio::sync::broadcast::Receiver<Uuid>,
        check: tokio::time::Interval,
        first: bool,
    }
    let st = St {
        rx,
        check,
        first: true,
    };
    let ctx = s.ctx.clone();
    let (uid, sid) = (session.user.id, session.sid);
    let stream = futures_util::stream::unfold(st, move |mut st| {
        let ctx = ctx.clone();
        async move {
            if !st.first {
                loop {
                    tokio::select! {
                        r = st.rx.recv() => match r {
                            Ok(id) if id == merchant => break,
                            Ok(_) => continue,
                            Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => break,
                            Err(_) => return None,
                        },
                        _ = st.check.tick() => {
                            if !matches!(pa::session_user(&ctx, uid, sid).await, Ok(Some(_))) {
                                return None;
                            }
                        }
                    }
                }
            }
            st.first = false;
            let unacked = pn::unacked_count(&ctx, merchant).await.unwrap_or(0);
            let ev = Event::default()
                .event("notice")
                .json_data(NoticeEvent { unacked })
                .unwrap_or_else(|_| Event::default().event("notice"));
            Some((Ok(ev), st))
        }
    });
    Ok(Sse::new(stream).keep_alive(KeepAlive::new().interval(std::time::Duration::from_secs(30))))
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct NoticeParams {
    /// true면 확인 안 한 팝업만 (오래된 것부터)
    pub unacked: Option<bool>,
}

#[utoipa::path(operation_id = "partner_notices", get, path = "/api/partner/v1/notices", tag = "partner", security(("bearer" = [])),
    params(NoticeParams, PageParams), responses((status = 200, body = Page<PartnerNotice>)))]
pub async fn notices(
    State(s): State<AppState>,
    session: PartnerSession,
    Query(q): Query<NoticeParams>,
    Query(p): Query<PageParams>,
) -> Result<Json<Page<PartnerNotice>>, ApiError> {
    Ok(Json(
        pn::list(&s.ctx, &session.user, q.unacked.unwrap_or(false), &p).await?,
    ))
}

/// 팝업 확인 (한 명이 확인하면 모든 화면에서 닫힘)
#[utoipa::path(operation_id = "partner_notice_ack", post, path = "/api/partner/v1/notices/{id}/ack", tag = "partner", security(("bearer" = [])),
    params(("id" = Uuid, Path)), responses((status = 200, body = PartnerNotice)))]
pub async fn notice_ack(
    State(s): State<AppState>,
    session: PartnerSession,
    Path(id): Path<Uuid>,
) -> Result<Json<PartnerNotice>, ApiError> {
    Ok(Json(pn::ack(&s.ctx, &session.user, id).await?))
}

// ---------------------------------------------------------------- 직원 계정 (대표, BR-107)

#[utoipa::path(operation_id = "partner_staff", get, path = "/api/partner/v1/staff", tag = "partner", security(("bearer" = [])),
    responses((status = 200, body = Vec<MerchantAccount>), (status = 403, body = crate::error::Problem)))]
pub async fn staff(
    State(s): State<AppState>,
    session: PartnerSession,
) -> Result<Json<Vec<MerchantAccount>>, ApiError> {
    Ok(Json(pa::owner_list_accounts(&s.ctx, &session.user).await?))
}

/// 직원 계정 만들기 (대표). 임시 비밀번호는 응답에만
#[utoipa::path(operation_id = "partner_staff_create", post, path = "/api/partner/v1/staff", tag = "partner", security(("bearer" = [])),
    request_body = NewStaffAccount,
    responses((status = 200, body = IssuedPassword), (status = 409, body = crate::error::Problem, description = "LOGIN_ID_TAKEN"),
              (status = 422, body = crate::error::Problem, description = "INVALID_LOGIN_ID · INVALID_NAME")))]
pub async fn staff_create(
    State(s): State<AppState>,
    session: PartnerSession,
    Json(b): Json<NewStaffAccount>,
) -> Result<Json<IssuedPassword>, ApiError> {
    Ok(Json(
        pa::owner_create_staff(&s.ctx, &session.user, &b).await?,
    ))
}

#[utoipa::path(operation_id = "partner_staff_reset", post, path = "/api/partner/v1/staff/{id}/reset-password", tag = "partner", security(("bearer" = [])),
    params(("id" = Uuid, Path)), responses((status = 200, body = IssuedPassword)))]
pub async fn staff_reset(
    State(s): State<AppState>,
    session: PartnerSession,
    Path(id): Path<Uuid>,
) -> Result<Json<IssuedPassword>, ApiError> {
    Ok(Json(
        pa::owner_reset_staff(&s.ctx, &session.user, id).await?,
    ))
}

#[derive(Deserialize, ToSchema)]
pub struct StaffActive {
    pub active: bool,
}

#[utoipa::path(operation_id = "partner_staff_active", put, path = "/api/partner/v1/staff/{id}/active", tag = "partner", security(("bearer" = [])),
    params(("id" = Uuid, Path)), request_body = StaffActive, responses((status = 200, body = MerchantAccount)))]
pub async fn staff_active(
    State(s): State<AppState>,
    session: PartnerSession,
    Path(id): Path<Uuid>,
    Json(b): Json<StaffActive>,
) -> Result<Json<MerchantAccount>, ApiError> {
    Ok(Json(
        pa::owner_set_staff_active(&s.ctx, &session.user, id, b.active).await?,
    ))
}

// ---------------------------------------------------------------- 알림 설정·알림 번호 (대표, BR-110·111·115)

/// 이벤트별 안내 채널·방해 금지 시간 (설정 안 한 이벤트는 기본값: 팝업, 승인 필요·마감 임박은 문자도)
#[utoipa::path(operation_id = "partner_notify_settings", get, path = "/api/partner/v1/notify-settings", tag = "partner", security(("bearer" = [])),
    responses((status = 200, body = NotifySettings), (status = 403, body = crate::error::Problem)))]
pub async fn notify_settings(
    State(s): State<AppState>,
    session: PartnerSession,
) -> Result<Json<NotifySettings>, ApiError> {
    Ok(Json(palert::get_settings(&s.ctx, &session.user).await?))
}

#[utoipa::path(operation_id = "partner_notify_settings_update", put, path = "/api/partner/v1/notify-settings", tag = "partner", security(("bearer" = [])),
    request_body = NotifySettings,
    responses((status = 200, body = NotifySettings), (status = 422, body = crate::error::Problem, description = "INVALID_SETTING")))]
pub async fn notify_settings_update(
    State(s): State<AppState>,
    session: PartnerSession,
    Json(b): Json<NotifySettings>,
) -> Result<Json<NotifySettings>, ApiError> {
    Ok(Json(
        palert::update_settings(&s.ctx, &session.user, &b).await?,
    ))
}

/// 알림 번호 (확인 전 번호 포함)
#[utoipa::path(operation_id = "partner_contacts", get, path = "/api/partner/v1/contacts", tag = "partner", security(("bearer" = [])),
    responses((status = 200, body = Vec<PartnerContact>)))]
pub async fn contacts(
    State(s): State<AppState>,
    session: PartnerSession,
) -> Result<Json<Vec<PartnerContact>>, ApiError> {
    Ok(Json(palert::list_contacts(&s.ctx, &session.user).await?))
}

/// 알림 번호 등록: 그 번호로 인증번호를 보낸다 (최대 3개, 같은 번호면 인증을 다시 보냄)
#[utoipa::path(operation_id = "partner_contact_create", post, path = "/api/partner/v1/contacts", tag = "partner", security(("bearer" = [])),
    request_body = NewContact,
    responses((status = 200, body = ContactStarted),
              (status = 409, body = crate::error::Problem, description = "CONTACT_LIMIT · CONTACT_EXISTS"),
              (status = 422, body = crate::error::Problem, description = "INVALID_PHONE · INVALID_NAME"),
              (status = 429, body = crate::error::Problem, description = "OTP_TOO_SOON 등 인증 문자 한도")))]
pub async fn contact_create(
    State(s): State<AppState>,
    session: PartnerSession,
    ip: crate::client_ip::ClientIp,
    Json(b): Json<NewContact>,
) -> Result<Json<ContactStarted>, ApiError> {
    Ok(Json(
        palert::start_contact(&s.ctx, &session.user, &b, ip.0).await?,
    ))
}

#[derive(Deserialize, ToSchema)]
pub struct ContactVerify {
    pub code: String,
}

/// 받은 인증번호 확인 → 그때부터 이 번호로 안내 문자가 나간다
#[utoipa::path(operation_id = "partner_contact_verify", post, path = "/api/partner/v1/contacts/{id}/verify", tag = "partner", security(("bearer" = [])),
    params(("id" = Uuid, Path)), request_body = ContactVerify,
    responses((status = 200, body = PartnerContact), (status = 400, body = crate::error::Problem, description = "OTP_INVALID · OTP_EXPIRED"),
              (status = 409, body = crate::error::Problem, description = "CONTACT_LIMIT · ALREADY_VERIFIED")))]
pub async fn contact_verify(
    State(s): State<AppState>,
    session: PartnerSession,
    Path(id): Path<Uuid>,
    Json(b): Json<ContactVerify>,
) -> Result<Json<PartnerContact>, ApiError> {
    Ok(Json(
        palert::verify_contact(&s.ctx, &session.user, id, &b.code).await?,
    ))
}

/// 알림 번호 지우기 (번호 원문도 지움)
#[utoipa::path(operation_id = "partner_contact_delete", delete, path = "/api/partner/v1/contacts/{id}", tag = "partner", security(("bearer" = [])),
    params(("id" = Uuid, Path)), responses((status = 204), (status = 404, body = crate::error::Problem)))]
pub async fn contact_delete(
    State(s): State<AppState>,
    session: PartnerSession,
    Path(id): Path<Uuid>,
) -> Result<axum::http::StatusCode, ApiError> {
    palert::remove_contact(&s.ctx, &session.user, id).await?;
    Ok(axum::http::StatusCode::NO_CONTENT)
}

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/auth/login", post(login))
        .route("/auth/logout", post(logout))
        .route("/me", get(me))
        .route("/me/password", put(change_password))
        .route("/me/pin", get(pin_status).put(set_pin))
        .route("/coupons/lookup", get(lookup))
        .route("/coupons/{id}/redeem", post(redeem))
        .route("/coupons/{id}/redeem-cancel", post(redeem_cancel))
        .route("/redemptions", get(redemptions))
        .route("/bookings", get(bookings))
        .route("/bookings/today", get(bookings_today))
        .route("/bookings/{no}", get(booking))
        .route("/bookings/{no}/reveal-phone", post(booking_reveal_phone))
        .route("/bookings/{no}/approve", post(booking_approve))
        .route("/bookings/{no}/reject", post(booking_reject))
        .route("/bookings/{no}/check-in", post(booking_check_in))
        .route("/bookings/{no}/no-show", post(booking_no_show))
        .route("/events", get(events))
        .route("/notices", get(notices))
        .route("/notices/{id}/ack", post(notice_ack))
        .route("/staff", get(staff).post(staff_create))
        .route("/staff/{id}/reset-password", post(staff_reset))
        .route("/staff/{id}/active", put(staff_active))
        .route(
            "/notify-settings",
            get(notify_settings).put(notify_settings_update),
        )
        .route("/contacts", get(contacts).post(contact_create))
        .route("/contacts/{id}/verify", post(contact_verify))
        .route("/contacts/{id}", delete(contact_delete))
        .route("/rooms", get(rooms))
        .route(
            "/rooms/{id}/calendar",
            get(room_calendar).put(room_calendar_update),
        )
        .route("/settlements", get(settlements))
        .route("/settlements/{id}", get(settlement))
        .route("/settlements/{id}/export.csv", get(settlement_csv))
}
