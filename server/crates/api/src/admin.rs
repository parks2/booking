//! 운영 어드민 API `/api/admin/v1` (05-api §4). 모든 호출은 역할을 검사하고, 바꾸는 호출은 감사 로그를 남긴다(BR-54).
//! 이번 구간: 로그인, 상품 조회·이미지 올리기·MMS 미리보기(F-810·813), 바코드 이미지 생성기(F-812)
use crate::auth::Kind;
use crate::error::ApiError;
use crate::AppState;
use axum::{
    body::Bytes,
    extract::{FromRequestParts, Path, Query, State},
    http::request::Parts,
    Json,
};
use infra::process::admin_auth::{self, AdminUser};
use infra::process::admin_orders::{
    self as ord, CouponDetail, CouponSummary, LinkReissued, NotificationView, OrderDetail,
    OrderSummary, Resent, RevealedCode,
};
use infra::process::admin_products::{self, AdminProduct};
use infra::process::admin_refunds::{
    self as rf, RefundAccount, RefundDetail, RefundFilter, RefundSummary, ResolveAction,
};
use infra::process::banned_words::{self, BannedWord};
use infra::process::expiry_notices::{
    self as en, ExpiryNoticeOverview, ExpiryNoticeSettings, ExpiryRunSummary,
};
use infra::process::media::{self, Slot, Uploaded};
use infra::process::merchant_refunds::{
    self as mr, MerchantRefundPreview, MerchantSummary, RefundAllInput, RefundBatch,
    VendorRefundPreview, VendorSummary,
};
use infra::process::mms_templates::{
    self as tpl, Draft, Preview, ProductMmsPreview, TemplateDetail, TemplateSummary, TestSent,
    VersionInfo,
};
use infra::process::paging::{Page, PageParams};
use infra::process::partner_alerts::{
    self as palert, AdminNoticeInput, AdminNoticeSent, AdminPartnerNotice,
};
use infra::process::partner_auth::{
    self as pa, IssuedPassword, MerchantAccount, NewMerchantAccount,
};
use infra::process::partner_bookings::{self as pbk, NoShowReport};
use infra::process::partner_settlements::{
    self as ps, AffiliateInput, AffiliateStatement, PartnerGenerateResult, PartnerSettlementDetail,
    PartnerSettlementFilter, PartnerSettlementSummary,
};
use infra::process::product_delivery::{self, DeliveryConfig, DeliveryTest};
use infra::process::product_detail::{self, DetailBlock};
use infra::process::reference_data::{
    self as refdata, MessageTemplate, MessageTemplateDetail, MessageTemplateInput,
    MessageTemplatePreview, NewTerm, TermView,
};
use infra::process::settlements::{
    self as st, GenerateResult, SettleAccountInput, SettleAccountView, SettlementDetail,
    SettlementFilter, SettlementList,
};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

/// 운영자 토큰 → 활성 운영자 (비활성화되면 바로 401)
pub struct Admin(pub AdminUser);

/// 운영자와 지금 토큰의 세션 ID (로그아웃용)
pub struct AdminSession {
    pub admin: AdminUser,
    pub sid: Uuid,
}

impl<S> FromRequestParts<S> for Admin
where
    S: Send + Sync,
    AppState: axum::extract::FromRef<S>,
{
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        Ok(Admin(
            AdminSession::from_request_parts(parts, state).await?.admin,
        ))
    }
}

impl<S> FromRequestParts<S> for AdminSession
where
    S: Send + Sync,
    AppState: axum::extract::FromRef<S>,
{
    type Rejection = ApiError;

    /// 토큰 서명·만료 → 세션(로그아웃·유휴 시간·만료)과 운영자 활성 여부를 매 요청 확인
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
            (Kind::Admin, Some(sub), Some(sid)) => (
                Uuid::parse_str(&sub).map_err(|_| ApiError::Unauthorized)?,
                Uuid::parse_str(&sid).map_err(|_| ApiError::Unauthorized)?,
            ),
            _ => return Err(ApiError::Unauthorized),
        };
        let admin = admin_auth::session_admin(&app.ctx, id, sid)
            .await?
            .ok_or(ApiError::Unauthorized)?;
        Ok(AdminSession { admin, sid })
    }
}

#[derive(Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct LoginRequest {
    pub email: String,
    pub password: String,
    /// 인증 앱의 6자리 코드
    pub otp: String,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct LoginResponse {
    pub token: String,
    pub expires_in: i64,
    pub admin: AdminUser,
}

#[utoipa::path(operation_id = "admin_login", post, path = "/api/admin/v1/auth/login", tag = "admin",
    request_body = LoginRequest,
    responses((status = 200, body = LoginResponse),
              (status = 401, body = crate::error::Problem, description = "LOGIN_FAILED"),
              (status = 429, body = crate::error::Problem, description = "LOGIN_LOCKED")))]
pub async fn login(
    State(s): State<AppState>,
    ip: crate::client_ip::ClientIp,
    Json(r): Json<LoginRequest>,
) -> Result<Json<LoginResponse>, ApiError> {
    let admin = admin_auth::login(&s.ctx, &r.email, &r.password, &r.otp, ip.0).await?;
    let sid = admin_auth::create_session(&s.ctx, admin.id).await?;
    Ok(Json(LoginResponse {
        token: s.jwt.admin(admin.id, sid),
        expires_in: crate::auth::ADMIN_TTL_SECS,
        admin,
    }))
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct LogoutParams {
    /// true면 이 운영자의 모든 기기(세션)에서 로그아웃
    #[serde(default)]
    pub all: bool,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct LogoutResponse {
    /// 끊은 세션 수
    pub revoked: i64,
}

/// 로그아웃: 서버 세션을 끊어 이 토큰은 남은 만료 시간과 관계없이 바로 막힌다. `?all=true`면 모든 기기
#[utoipa::path(operation_id = "admin_logout", post, path = "/api/admin/v1/auth/logout", tag = "admin", security(("bearer" = [])),
    params(LogoutParams), responses((status = 200, body = LogoutResponse), (status = 401, body = crate::error::Problem)))]
pub async fn logout(
    State(s): State<AppState>,
    session: AdminSession,
    Query(p): Query<LogoutParams>,
) -> Result<Json<LogoutResponse>, ApiError> {
    let revoked = admin_auth::logout(&s.ctx, &session.admin, session.sid, p.all).await?;
    Ok(Json(LogoutResponse { revoked }))
}

#[utoipa::path(operation_id = "admin_me", get, path = "/api/admin/v1/me", tag = "admin", security(("bearer" = [])),
    responses((status = 200, body = AdminUser), (status = 401, body = crate::error::Problem)))]
pub async fn me(Admin(a): Admin) -> Json<AdminUser> {
    Json(a)
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
#[serde(rename_all = "camelCase")]
pub struct ProductListParams {
    pub q: Option<String>,
    /// link · mms_image · text_code
    pub delivery_mode: Option<String>,
}

#[utoipa::path(operation_id = "admin_products", get, path = "/api/admin/v1/products", tag = "admin", security(("bearer" = [])), params(ProductListParams, PageParams),
    responses((status = 200, body = Page<AdminProduct>)))]
pub async fn products(
    State(s): State<AppState>,
    _admin: Admin,
    Query(p): Query<ProductListParams>,
    Query(pg): Query<PageParams>,
) -> Result<Json<Page<AdminProduct>>, ApiError> {
    let blank = |v: Option<String>| v.filter(|x| !x.trim().is_empty());
    Ok(Json(
        admin_products::list(
            &s.ctx,
            blank(p.q).as_deref(),
            blank(p.delivery_mode).as_deref(),
            &pg,
        )
        .await?,
    ))
}

#[utoipa::path(operation_id = "admin_product", get, path = "/api/admin/v1/products/{id}", tag = "admin", security(("bearer" = [])),
    params(("id" = Uuid, Path)), responses((status = 200, body = AdminProduct), (status = 404, body = crate::error::Problem)))]
pub async fn product(
    State(s): State<AppState>,
    _admin: Admin,
    Path(id): Path<Uuid>,
) -> Result<Json<AdminProduct>, ApiError> {
    Ok(Json(admin_products::get(&s.ctx, id).await?))
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct ImageParams {
    /// main(대표) · gallery(추가, 끝에 붙는다) · detail(상세 블록용 — 블록을 저장할 때 붙는다)
    pub slot: String,
}

async fn upload(
    s: &AppState,
    a: &AdminUser,
    id: Uuid,
    slot: Slot,
    body: Bytes,
) -> Result<Json<Uploaded>, ApiError> {
    a.require(&[admin_auth::Role::Ops])?;
    let up = media::upload_product_image(&s.ctx, id, slot, body.to_vec()).await?;
    admin_auth::audit(
        &s.ctx,
        a.id,
        "product.image_upload",
        "product",
        &id.to_string(),
        serde_json::json!({ "slot": format!("{slot:?}").to_lowercase(), "key": up.key, "bytes": up.bytes }),
    )
    .await?;
    Ok(Json(up))
}

/// 본문은 이미지 파일 그대로 (JPG·PNG·WebP, 2MB 이하)
#[utoipa::path(operation_id = "admin_upload_image", post, path = "/api/admin/v1/products/{id}/images", tag = "admin", security(("bearer" = [])),
    params(("id" = Uuid, Path), ImageParams),
    request_body(content = Vec<u8>, content_type = "application/octet-stream"),
    responses((status = 200, body = Uploaded),
              (status = 422, body = crate::error::Problem, description = "IMAGE_FORMAT · IMAGE_TOO_LARGE · IMAGE_TOO_SMALL · IMAGE_TOO_BIG · GALLERY_FULL")))]
pub async fn upload_image(
    State(s): State<AppState>,
    Admin(a): Admin,
    Path(id): Path<Uuid>,
    Query(p): Query<ImageParams>,
    body: Bytes,
) -> Result<Json<Uploaded>, ApiError> {
    let slot = match p.slot.as_str() {
        "main" => Slot::Main,
        "gallery" => Slot::Gallery,
        "detail" => Slot::Detail,
        _ => {
            return Err(ApiError::BadRequest(
                "INVALID_SLOT",
                "slot은 main·gallery·detail이에요".into(),
            ))
        }
    };
    upload(&s, &a, id, slot, body).await
}

/// MMS 합성용 업체 상품 이미지 (바코드 미포함, 가로 320px 이상)
#[utoipa::path(operation_id = "admin_upload_mms_image", post, path = "/api/admin/v1/products/{id}/mms-image", tag = "admin", security(("bearer" = [])),
    params(("id" = Uuid, Path)),
    request_body(content = Vec<u8>, content_type = "application/octet-stream"),
    responses((status = 200, body = Uploaded), (status = 422, body = crate::error::Problem)))]
pub async fn upload_mms_image(
    State(s): State<AppState>,
    Admin(a): Admin,
    Path(id): Path<Uuid>,
    body: Bytes,
) -> Result<Json<Uploaded>, ApiError> {
    upload(&s, &a, id, Slot::Mms, body).await
}

#[utoipa::path(operation_id = "admin_product_mms_preview", post, path = "/api/admin/v1/products/{id}/mms-preview", tag = "admin", security(("bearer" = [])),
    params(("id" = Uuid, Path)),
    responses((status = 200, body = ProductMmsPreview), (status = 422, body = crate::error::Problem, description = "NO_PUBLISHED_TEMPLATE")))]
pub async fn product_mms_preview(
    State(s): State<AppState>,
    Admin(a): Admin,
    Path(id): Path<Uuid>,
) -> Result<Json<ProductMmsPreview>, ApiError> {
    Ok(Json(tpl::product_preview(&s.ctx, &a, id).await?))
}

#[derive(Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DeliveryTestRequest {
    pub phone: String,
    #[serde(flatten)]
    pub config: DeliveryConfig,
}

/// 바꿀(또는 지금) 발송 설정으로 테스트 발송 — 실제 쿠폰 도착 메시지와 같은 조립, 샘플 쿠폰번호
#[utoipa::path(operation_id = "admin_product_delivery_test", post, path = "/api/admin/v1/products/{id}/test-send", tag = "admin", security(("bearer" = [])),
    params(("id" = Uuid, Path)), request_body = DeliveryTestRequest,
    responses((status = 200, body = DeliveryTest),
              (status = 422, body = crate::error::Problem, description = "INVALID_PHONE · DELIVERY_MODE_NOT_ALLOWED · TEMPLATE_REQUIRED · TEMPLATE_NOT_PUBLISHED · MMS_IMAGE_REQUIRED")))]
pub async fn product_test_send(
    State(s): State<AppState>,
    Admin(a): Admin,
    Path(id): Path<Uuid>,
    Json(b): Json<DeliveryTestRequest>,
) -> Result<Json<DeliveryTest>, ApiError> {
    Ok(Json(
        product_delivery::test_send(&s.ctx, &a, id, &b.phone, b.config).await?,
    ))
}

#[derive(Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DeliveryRequest {
    #[serde(flatten)]
    pub config: DeliveryConfig,
    /// 이 설정으로 보낸 테스트 발송 (판매 중이면 바꿀 때 필수)
    #[serde(default)]
    pub test_id: Option<Uuid>,
}

/// 발송 방식·템플릿·이미지 문구 저장 (BR-77)
#[utoipa::path(operation_id = "admin_product_delivery", put, path = "/api/admin/v1/products/{id}/delivery", tag = "admin", security(("bearer" = [])),
    params(("id" = Uuid, Path)), request_body = DeliveryRequest,
    responses((status = 200, body = AdminProduct),
              (status = 422, body = crate::error::Problem, description = "DELIVERY_TEST_REQUIRED · DELIVERY_TEST_MISMATCH · TEMPLATE_NOT_PUBLISHED …")))]
pub async fn product_delivery(
    State(s): State<AppState>,
    Admin(a): Admin,
    Path(id): Path<Uuid>,
    Json(b): Json<DeliveryRequest>,
) -> Result<Json<AdminProduct>, ApiError> {
    Ok(Json(
        product_delivery::save(&s.ctx, &a, id, b.config, b.test_id).await?,
    ))
}

#[derive(Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DetailRequest {
    /// 추가 이미지 키 (순서대로, 이미 올린 것 중에서)
    pub gallery: Vec<String>,
    pub detail_blocks: Vec<DetailBlock>,
}

/// 추가 이미지 순서·빼기와 상세 블록 저장 (BR-77·78). 판매 중 상품은 초안으로 저장되고, 다른 운영자가 확인해야 반영된다
#[utoipa::path(operation_id = "admin_product_detail", put, path = "/api/admin/v1/products/{id}/detail", tag = "admin", security(("bearer" = [])),
    params(("id" = Uuid, Path)), request_body = DetailRequest,
    responses((status = 200, body = AdminProduct),
              (status = 422, body = crate::error::Problem, description = "ALT_REQUIRED · LINK_NOT_ALLOWED · UNKNOWN_IMAGE · TOO_MANY_BLOCKS …")))]
pub async fn product_detail(
    State(s): State<AppState>,
    Admin(a): Admin,
    Path(id): Path<Uuid>,
    Json(b): Json<DetailRequest>,
) -> Result<Json<AdminProduct>, ApiError> {
    Ok(Json(
        product_detail::save(&s.ctx, &a, id, b.gallery, b.detail_blocks).await?,
    ))
}

#[derive(Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DetailReviewRequest {
    /// 확인한 초안의 `detailDraft.savedAt` (초안이 없으면 비운다)
    pub draft_at: Option<chrono::DateTime<chrono::Utc>>,
}

/// 상세 모바일 미리보기 확인 (BR-76): 초안이 있으면 고객 화면에 반영. 마지막으로 고친 사람은 할 수 없다
#[utoipa::path(operation_id = "admin_product_detail_review", post, path = "/api/admin/v1/products/{id}/detail/review", tag = "admin", security(("bearer" = [])),
    params(("id" = Uuid, Path)), request_body = DetailReviewRequest,
    responses((status = 200, body = AdminProduct),
              (status = 409, body = crate::error::Problem, description = "SAME_ADMIN · DRAFT_CHANGED · NOTHING_TO_REVIEW")))]
pub async fn product_detail_review(
    State(s): State<AppState>,
    Admin(a): Admin,
    Path(id): Path<Uuid>,
    Json(b): Json<DetailReviewRequest>,
) -> Result<Json<AdminProduct>, ApiError> {
    Ok(Json(
        product_detail::review(&s.ctx, &a, id, b.draft_at).await?,
    ))
}

#[derive(Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DetailRejectRequest {
    /// 반려할 초안의 `detailDraft.savedAt`
    pub draft_at: Option<chrono::DateTime<chrono::Utc>>,
    /// 200자 이하
    pub reason: String,
}

/// 상세 초안 반려: 초안은 남고 사유가 붙는다
#[utoipa::path(operation_id = "admin_product_detail_reject", post, path = "/api/admin/v1/products/{id}/detail/reject", tag = "admin", security(("bearer" = [])),
    params(("id" = Uuid, Path)), request_body = DetailRejectRequest,
    responses((status = 200, body = AdminProduct),
              (status = 409, body = crate::error::Problem, description = "SAME_ADMIN · DRAFT_CHANGED · NO_DRAFT"),
              (status = 422, body = crate::error::Problem, description = "REASON_REQUIRED")))]
pub async fn product_detail_reject(
    State(s): State<AppState>,
    Admin(a): Admin,
    Path(id): Path<Uuid>,
    Json(b): Json<DetailRejectRequest>,
) -> Result<Json<AdminProduct>, ApiError> {
    Ok(Json(
        product_detail::reject(&s.ctx, &a, id, b.draft_at, &b.reason).await?,
    ))
}

/// 상세 초안 버리기 (고객 화면은 그대로)
#[utoipa::path(operation_id = "admin_product_detail_discard", delete, path = "/api/admin/v1/products/{id}/detail/draft", tag = "admin", security(("bearer" = [])),
    params(("id" = Uuid, Path)),
    responses((status = 200, body = AdminProduct), (status = 409, body = crate::error::Problem, description = "NO_DRAFT")))]
pub async fn product_detail_discard(
    State(s): State<AppState>,
    Admin(a): Admin,
    Path(id): Path<Uuid>,
) -> Result<Json<AdminProduct>, ApiError> {
    Ok(Json(product_detail::discard(&s.ctx, &a, id).await?))
}

#[utoipa::path(operation_id = "admin_banned_words", get, path = "/api/admin/v1/banned-words", tag = "admin", security(("bearer" = [])),
    responses((status = 200, body = Vec<BannedWord>)))]
pub async fn banned_word_list(
    State(s): State<AppState>,
    Admin(a): Admin,
) -> Result<Json<Vec<BannedWord>>, ApiError> {
    Ok(Json(banned_words::list(&s.ctx, &a).await?))
}

#[derive(Deserialize, ToSchema)]
pub struct BannedWordRequest {
    /// 2~30자. 띄어쓰기·기호는 무시하고 비교한다
    pub word: String,
    /// 등록 이유 (100자)
    #[serde(default)]
    pub note: Option<String>,
}

/// 금칙어 등록 — 메시지 카드, 상품 상세, 발송 문구, 바코드 템플릿 고정 문구에 바로 적용
#[utoipa::path(operation_id = "admin_add_banned_word", post, path = "/api/admin/v1/banned-words", tag = "admin", security(("bearer" = [])),
    request_body = BannedWordRequest,
    responses((status = 200, body = BannedWord),
              (status = 409, body = crate::error::Problem, description = "BANNED_WORD_EXISTS"),
              (status = 422, body = crate::error::Problem, description = "BANNED_WORD_LENGTH")))]
pub async fn banned_word_add(
    State(s): State<AppState>,
    Admin(a): Admin,
    Json(b): Json<BannedWordRequest>,
) -> Result<Json<BannedWord>, ApiError> {
    Ok(Json(
        banned_words::add(&s.ctx, &a, &b.word, b.note.as_deref()).await?,
    ))
}

#[utoipa::path(operation_id = "admin_remove_banned_word", delete, path = "/api/admin/v1/banned-words/{id}", tag = "admin", security(("bearer" = [])),
    params(("id" = Uuid, Path)), responses((status = 204), (status = 404, body = crate::error::Problem)))]
pub async fn banned_word_remove(
    State(s): State<AppState>,
    Admin(a): Admin,
    Path(id): Path<Uuid>,
) -> Result<axum::http::StatusCode, ApiError> {
    banned_words::remove(&s.ctx, &a, id).await?;
    Ok(axum::http::StatusCode::NO_CONTENT)
}

#[derive(Deserialize, ToSchema)]
pub struct BannedCheckRequest {
    pub text: String,
}

#[derive(Serialize, ToSchema)]
pub struct BannedCheck {
    /// 걸린 금칙어 (없으면 null)
    pub matched: Option<String>,
}

/// 글을 넣어 걸리는 금칙어가 있는지 확인 (운영 화면의 시험용)
#[utoipa::path(operation_id = "admin_check_banned_words", post, path = "/api/admin/v1/banned-words/check", tag = "admin", security(("bearer" = [])),
    request_body = BannedCheckRequest, responses((status = 200, body = BannedCheck)))]
pub async fn banned_word_check(
    State(s): State<AppState>,
    _admin: Admin,
    Json(b): Json<BannedCheckRequest>,
) -> Result<Json<BannedCheck>, ApiError> {
    let words = banned_words::load(&s.ctx).await?;
    Ok(Json(BannedCheck {
        matched: banned_words::find_in(&words, &[&b.text]).map(str::to_string),
    }))
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct OrderSearchParams {
    /// 주문번호 · 휴대폰 번호(구매자·받는 분) · 구매자 이름. 비우면 최근 주문
    pub q: Option<String>,
    pub status: Option<String>,
}

#[utoipa::path(operation_id = "admin_orders", get, path = "/api/admin/v1/orders", tag = "admin", security(("bearer" = [])),
    params(OrderSearchParams, PageParams), responses((status = 200, body = Page<OrderSummary>)))]
pub async fn orders(
    State(s): State<AppState>,
    Admin(a): Admin,
    Query(p): Query<OrderSearchParams>,
    Query(pg): Query<PageParams>,
) -> Result<Json<Page<OrderSummary>>, ApiError> {
    Ok(Json(
        ord::search_orders(
            &s.ctx,
            &a,
            p.q.as_deref().unwrap_or(""),
            p.status.as_deref(),
            &pg,
        )
        .await?,
    ))
}

#[utoipa::path(operation_id = "admin_order", get, path = "/api/admin/v1/orders/{orderNo}", tag = "admin", security(("bearer" = [])),
    params(("orderNo" = String, Path)), responses((status = 200, body = OrderDetail), (status = 404, body = crate::error::Problem)))]
pub async fn order(
    State(s): State<AppState>,
    Admin(a): Admin,
    Path(order_no): Path<String>,
) -> Result<Json<OrderDetail>, ApiError> {
    Ok(Json(ord::order_detail(&s.ctx, &a, &order_no).await?))
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct CouponSearchParams {
    /// 받는 분 휴대폰 번호
    pub phone: Option<String>,
    /// 쿠폰번호 (띄어쓰기·하이픈 무시)
    pub code: Option<String>,
}

#[utoipa::path(operation_id = "admin_coupons", get, path = "/api/admin/v1/coupons", tag = "admin", security(("bearer" = [])),
    params(CouponSearchParams),
    responses((status = 200, body = Vec<CouponSummary>), (status = 422, body = crate::error::Problem, description = "QUERY_REQUIRED · INVALID_PHONE")))]
pub async fn coupons(
    State(s): State<AppState>,
    Admin(a): Admin,
    Query(p): Query<CouponSearchParams>,
) -> Result<Json<Vec<CouponSummary>>, ApiError> {
    Ok(Json(
        ord::search_coupons(&s.ctx, &a, p.phone.as_deref(), p.code.as_deref()).await?,
    ))
}

#[utoipa::path(operation_id = "admin_coupon", get, path = "/api/admin/v1/coupons/{id}", tag = "admin", security(("bearer" = [])),
    params(("id" = Uuid, Path)), responses((status = 200, body = CouponDetail), (status = 404, body = crate::error::Problem)))]
pub async fn coupon(
    State(s): State<AppState>,
    Admin(a): Admin,
    Path(id): Path<Uuid>,
) -> Result<Json<CouponDetail>, ApiError> {
    Ok(Json(ord::coupon_detail(&s.ctx, &a, id).await?))
}

#[derive(Deserialize, ToSchema)]
pub struct ReasonRequest {
    /// 사유 (2~200자, 감사 로그에 남는다)
    pub reason: String,
}

/// 쿠폰번호 원문 보기 (상담용, 사유 필수)
#[utoipa::path(operation_id = "admin_reveal_coupon_code", post, path = "/api/admin/v1/coupons/{id}/reveal-code", tag = "admin", security(("bearer" = [])),
    params(("id" = Uuid, Path)), request_body = ReasonRequest,
    responses((status = 200, body = RevealedCode), (status = 422, body = crate::error::Problem, description = "REASON_REQUIRED")))]
pub async fn reveal_coupon_code(
    State(s): State<AppState>,
    Admin(a): Admin,
    Path(id): Path<Uuid>,
    Json(b): Json<ReasonRequest>,
) -> Result<Json<RevealedCode>, ApiError> {
    Ok(Json(ord::reveal_code(&s.ctx, &a, id, &b.reason).await?))
}

/// 운영자 재발송: 같은 번호·같은 링크, 발급 때 방식 그대로. 사용 가능한 쿠폰만, 하루 3번
#[utoipa::path(operation_id = "admin_resend_coupon", post, path = "/api/admin/v1/coupons/{id}/resend", tag = "admin", security(("bearer" = [])),
    params(("id" = Uuid, Path)), request_body = ReasonRequest,
    responses((status = 200, body = Resent),
              (status = 422, body = crate::error::Problem, description = "COUPON_NOT_ACTIVE · PII_PURGED · REASON_REQUIRED"),
              (status = 429, body = crate::error::Problem, description = "RESEND_LIMIT")))]
pub async fn resend_coupon(
    State(s): State<AppState>,
    Admin(a): Admin,
    Path(id): Path<Uuid>,
    Json(b): Json<ReasonRequest>,
) -> Result<Json<Resent>, ApiError> {
    Ok(Json(ord::resend(&s.ctx, &a, id, &b.reason).await?))
}

#[derive(Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ReissueLinkRequest {
    /// 사유 (2~200자, 감사 로그에 남는다)
    pub reason: String,
    /// 유출 의심이면 이전 링크에 "고객센터 문의"를 보여 준다 (기본: 새 링크 발송 안내)
    #[serde(default)]
    pub leak_suspected: bool,
}

/// 링크 재발급 (BR-24): version을 올려 이전 링크는 410, 새 링크를 받는 분에게 보낸다
#[utoipa::path(operation_id = "admin_reissue_coupon_link", post, path = "/api/admin/v1/coupons/{id}/reissue-link", tag = "admin", security(("bearer" = [])),
    params(("id" = Uuid, Path)), request_body = ReissueLinkRequest,
    responses((status = 200, body = LinkReissued),
              (status = 422, body = crate::error::Problem, description = "COUPON_NOT_ACTIVE · PII_PURGED · REASON_REQUIRED")))]
pub async fn reissue_coupon_link(
    State(s): State<AppState>,
    Admin(a): Admin,
    Path(id): Path<Uuid>,
    Json(b): Json<ReissueLinkRequest>,
) -> Result<Json<LinkReissued>, ApiError> {
    Ok(Json(
        ord::reissue_link(&s.ctx, &a, id, &b.reason, b.leak_suspected).await?,
    ))
}

/// 환불 목록 — 기본은 진행 중, 청약철회 기한 경보가 위로 (BR-40·42)
#[utoipa::path(operation_id = "admin_refunds", get, path = "/api/admin/v1/refunds", tag = "admin", security(("bearer" = [])),
    params(RefundFilter, PageParams), responses((status = 200, body = Page<RefundSummary>)))]
pub async fn refunds(
    State(s): State<AppState>,
    Admin(a): Admin,
    Query(f): Query<RefundFilter>,
    Query(pg): Query<PageParams>,
) -> Result<Json<Page<RefundSummary>>, ApiError> {
    Ok(Json(rf::list(&s.ctx, &a, &f, &pg).await?))
}

#[utoipa::path(operation_id = "admin_refund", get, path = "/api/admin/v1/refunds/{id}", tag = "admin", security(("bearer" = [])),
    params(("id" = Uuid, Path)), responses((status = 200, body = RefundDetail), (status = 404, body = crate::error::Problem)))]
pub async fn refund(
    State(s): State<AppState>,
    Admin(a): Admin,
    Path(id): Path<Uuid>,
) -> Result<Json<RefundDetail>, ApiError> {
    Ok(Json(rf::detail(&s.ctx, &a, id).await?))
}

/// 계좌 환불 승인: 벤더 상태를 다시 조회한다 (사용됐으면 409 ALREADY_USED, 환불은 거절로 닫힘)
#[utoipa::path(operation_id = "admin_approve_refund", post, path = "/api/admin/v1/refunds/{id}/approve", tag = "admin", security(("bearer" = [])),
    params(("id" = Uuid, Path)),
    responses((status = 200, body = RefundDetail), (status = 409, body = crate::error::Problem, description = "REFUND_STATE · ALREADY_USED")))]
pub async fn approve_refund(
    State(s): State<AppState>,
    Admin(a): Admin,
    Path(id): Path<Uuid>,
) -> Result<Json<RefundDetail>, ApiError> {
    Ok(Json(rf::approve(&s.ctx, &a, id).await?))
}

/// 예금주 다시 확인
/// 예금주 직접 확인 기록 (수동 모드, 또는 업체 장애로 확인 대기일 때). 불일치·없는 계좌면 구매자에게 계좌 다시 입력 안내
#[utoipa::path(operation_id = "admin_record_refund_holder", post, path = "/api/admin/v1/refunds/{id}/holder-check", tag = "admin", security(("bearer" = [])),
    params(("id" = Uuid, Path)), request_body = infra::process::admin_refunds::ManualHolderCheck,
    responses((status = 200, body = RefundDetail), (status = 409, body = crate::error::Problem, description = "HOLDER_CHECKED · REFUND_CLOSED"),
              (status = 422, body = crate::error::Problem, description = "INVALID_RESULT · INVALID_MEMO")))]
pub async fn record_refund_holder(
    State(s): State<AppState>,
    Admin(a): Admin,
    Path(id): Path<Uuid>,
    Json(b): Json<infra::process::admin_refunds::ManualHolderCheck>,
) -> Result<Json<RefundDetail>, ApiError> {
    Ok(Json(rf::record_holder(&s.ctx, &a, id, &b).await?))
}

#[utoipa::path(operation_id = "admin_verify_refund_holder", post, path = "/api/admin/v1/refunds/{id}/verify-holder", tag = "admin", security(("bearer" = [])),
    params(("id" = Uuid, Path)), responses((status = 200, body = RefundDetail), (status = 503, body = crate::error::Problem, description = "업체 장애")))]
pub async fn verify_refund_holder(
    State(s): State<AppState>,
    Admin(a): Admin,
    Path(id): Path<Uuid>,
) -> Result<Json<RefundDetail>, ApiError> {
    Ok(Json(rf::verify_holder(&s.ctx, &a, id).await?))
}

/// 이체할 계좌 원문 (지급 담당, 사유 필수, 감사 로그)
#[utoipa::path(operation_id = "admin_reveal_refund_account", post, path = "/api/admin/v1/refunds/{id}/reveal-account", tag = "admin", security(("bearer" = [])),
    params(("id" = Uuid, Path)), request_body = ReasonRequest,
    responses((status = 200, body = RefundAccount), (status = 409, body = crate::error::Problem, description = "REFUND_STATE")))]
pub async fn reveal_refund_account(
    State(s): State<AppState>,
    Admin(a): Admin,
    Path(id): Path<Uuid>,
    Json(b): Json<ReasonRequest>,
) -> Result<Json<RefundAccount>, ApiError> {
    Ok(Json(rf::reveal_account(&s.ctx, &a, id, &b.reason).await?))
}

/// 지급 완료 (은행 이체 후). 10만원 이상은 승인자와 다른 운영자만
#[utoipa::path(operation_id = "admin_mark_refund_paid", post, path = "/api/admin/v1/refunds/{id}/paid", tag = "admin", security(("bearer" = [])),
    params(("id" = Uuid, Path)),
    responses((status = 200, body = RefundDetail),
              (status = 409, body = crate::error::Problem, description = "REFUND_STATE · HOLDER_NOT_VERIFIED · DUAL_CONTROL")))]
pub async fn mark_refund_paid(
    State(s): State<AppState>,
    Admin(a): Admin,
    Path(id): Path<Uuid>,
) -> Result<Json<RefundDetail>, ApiError> {
    Ok(Json(rf::mark_paid(&s.ctx, &a, id).await?))
}

/// 거절 (사유는 구매자에게 문자로 간다)
#[utoipa::path(operation_id = "admin_reject_refund", post, path = "/api/admin/v1/refunds/{id}/reject", tag = "admin", security(("bearer" = [])),
    params(("id" = Uuid, Path)), request_body = ReasonRequest,
    responses((status = 200, body = RefundDetail), (status = 409, body = crate::error::Problem, description = "REFUND_STATE")))]
pub async fn reject_refund(
    State(s): State<AppState>,
    Admin(a): Admin,
    Path(id): Path<Uuid>,
    Json(b): Json<ReasonRequest>,
) -> Result<Json<RefundDetail>, ApiError> {
    Ok(Json(rf::reject(&s.ctx, &a, id, &b.reason).await?))
}

#[derive(Deserialize, ToSchema)]
pub struct ResolveRequest {
    pub action: ResolveAction,
    pub reason: String,
}

/// 확인 필요(needs_review) 판단: 다시 시도 · 벤더 취소 확인함
#[utoipa::path(operation_id = "admin_resolve_refund", post, path = "/api/admin/v1/refunds/{id}/resolve", tag = "admin", security(("bearer" = [])),
    params(("id" = Uuid, Path)), request_body = ResolveRequest,
    responses((status = 200, body = RefundDetail), (status = 409, body = crate::error::Problem, description = "REFUND_STATE")))]
pub async fn resolve_refund(
    State(s): State<AppState>,
    Admin(a): Admin,
    Path(id): Path<Uuid>,
    Json(b): Json<ResolveRequest>,
) -> Result<Json<RefundDetail>, ApiError> {
    Ok(Json(
        rf::resolve(&s.ctx, &a, id, b.action, &b.reason).await?,
    ))
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct MerchantQuery {
    /// 이름·사업자번호 일부
    pub q: Option<String>,
}

/// 가맹점 목록 (사용 가능 쿠폰 수 포함)
#[utoipa::path(operation_id = "admin_merchants", get, path = "/api/admin/v1/merchants", tag = "admin", security(("bearer" = [])),
    params(MerchantQuery, PageParams), responses((status = 200, body = Page<MerchantSummary>)))]
pub async fn merchants(
    State(s): State<AppState>,
    Admin(a): Admin,
    Query(q): Query<MerchantQuery>,
    Query(pg): Query<PageParams>,
) -> Result<Json<Page<MerchantSummary>>, ApiError> {
    Ok(Json(mr::list(&s.ctx, &a, q.q.as_deref(), &pg).await?))
}

/// 사용 불가 일괄 환불 미리보기: 상품별 대상·금액, 지난 묶음 진행 상황 (BR-43a)
#[utoipa::path(operation_id = "admin_merchant_refund_preview", get, path = "/api/admin/v1/merchants/{id}/refund-all", tag = "admin", security(("bearer" = [])),
    params(("id" = Uuid, Path)),
    responses((status = 200, body = MerchantRefundPreview), (status = 404, body = crate::error::Problem)))]
pub async fn merchant_refund_preview(
    State(s): State<AppState>,
    Admin(a): Admin,
    Path(id): Path<Uuid>,
) -> Result<Json<MerchantRefundPreview>, ApiError> {
    Ok(Json(mr::preview(&s.ctx, &a, id).await?))
}

/// 사용 불가 일괄 환불 신청 (ops·finance): 가맹점 정지·상품 판매 중지 후 쿠폰마다 100% 환불 (BR-43a)
#[utoipa::path(operation_id = "admin_merchant_refund_all", post, path = "/api/admin/v1/merchants/{id}/refund-all", tag = "admin", security(("bearer" = [])),
    params(("id" = Uuid, Path)), request_body = RefundAllInput,
    responses((status = 200, body = RefundBatch),
              (status = 409, body = crate::error::Problem, description = "NOTHING_TO_REFUND · COUNT_CHANGED"),
              (status = 422, body = crate::error::Problem, description = "REASON_REQUIRED")))]
pub async fn merchant_refund_all(
    State(s): State<AppState>,
    Admin(a): Admin,
    Path(id): Path<Uuid>,
    Json(b): Json<RefundAllInput>,
) -> Result<Json<RefundBatch>, ApiError> {
    Ok(Json(mr::refund_all(&s.ctx, &a, id, &b).await?))
}

/// 벤더 목록 (사용 가능 쿠폰 수 포함)
#[utoipa::path(operation_id = "admin_vendors", get, path = "/api/admin/v1/vendors", tag = "admin", security(("bearer" = [])),
    responses((status = 200, body = Vec<VendorSummary>)))]
pub async fn vendors(
    State(s): State<AppState>,
    Admin(a): Admin,
) -> Result<Json<Vec<VendorSummary>>, ApiError> {
    Ok(Json(mr::vendor_list(&s.ctx, &a).await?))
}

/// 벤더 단위 사용 불가 일괄 환불 미리보기 (BR-43a 벤더 도산)
#[utoipa::path(operation_id = "admin_vendor_refund_preview", get, path = "/api/admin/v1/vendors/{id}/refund-all", tag = "admin", security(("bearer" = [])),
    params(("id" = Uuid, Path)),
    responses((status = 200, body = VendorRefundPreview), (status = 404, body = crate::error::Problem)))]
pub async fn vendor_refund_preview(
    State(s): State<AppState>,
    Admin(a): Admin,
    Path(id): Path<Uuid>,
) -> Result<Json<VendorRefundPreview>, ApiError> {
    Ok(Json(mr::vendor_preview(&s.ctx, &a, id).await?))
}

/// 벤더 단위 일괄 환불 신청 (ops·finance): 벤더 판매 스위치를 끄고 상품 판매 중지 후 쿠폰마다 100% 환불.
/// `skipVendorCancel`은 재무 권한만 — 벤더 PIN 취소 없이 카드 취소
#[utoipa::path(operation_id = "admin_vendor_refund_all", post, path = "/api/admin/v1/vendors/{id}/refund-all", tag = "admin", security(("bearer" = [])),
    params(("id" = Uuid, Path)), request_body = RefundAllInput,
    responses((status = 200, body = RefundBatch),
              (status = 403, body = crate::error::Problem, description = "FORBIDDEN (생략은 재무만)"),
              (status = 409, body = crate::error::Problem, description = "NOTHING_TO_REFUND · COUNT_CHANGED"),
              (status = 422, body = crate::error::Problem, description = "REASON_REQUIRED")))]
pub async fn vendor_refund_all(
    State(s): State<AppState>,
    Admin(a): Admin,
    Path(id): Path<Uuid>,
    Json(b): Json<RefundAllInput>,
) -> Result<Json<RefundBatch>, ApiError> {
    Ok(Json(mr::vendor_refund_all(&s.ctx, &a, id, &b).await?))
}

/// CSV 내려받기 응답 (엑셀이 한글을 읽도록 BOM)
pub(crate) fn csv_response((name, body): (String, String)) -> axum::response::Response {
    use axum::http::header;
    use axum::response::IntoResponse;
    (
        [
            (header::CONTENT_TYPE, "text/csv; charset=utf-8".to_string()),
            (
                header::CONTENT_DISPOSITION,
                format!("attachment; filename=\"{name}\""),
            ),
            (header::CACHE_CONTROL, "no-store".to_string()),
        ],
        format!("\u{feff}{body}"),
    )
        .into_response()
}

/// 가맹점 정산 계좌 (등록 전이면 null)
#[utoipa::path(operation_id = "admin_merchant_settle_account", get, path = "/api/admin/v1/merchants/{id}/settle-account", tag = "admin", security(("bearer" = [])),
    params(("id" = Uuid, Path)), responses((status = 200, body = Option<SettleAccountView>)))]
pub async fn merchant_settle_account(
    State(s): State<AppState>,
    Admin(a): Admin,
    Path(id): Path<Uuid>,
) -> Result<Json<Option<SettleAccountView>>, ApiError> {
    Ok(Json(st::settle_account(&s.ctx, &a, id).await?))
}

/// 가맹점 정산 계좌 등록·변경 (재무, 예금주 확인 후 저장)
#[utoipa::path(operation_id = "admin_set_merchant_settle_account", put, path = "/api/admin/v1/merchants/{id}/settle-account", tag = "admin", security(("bearer" = [])),
    params(("id" = Uuid, Path)), request_body = SettleAccountInput,
    responses((status = 200, body = SettleAccountView),
              (status = 422, body = crate::error::Problem, description = "INVALID_BANK · INVALID_ACCOUNT · INVALID_HOLDER · HOLDER_MISMATCH · ACCOUNT_NOT_FOUND")))]
pub async fn set_merchant_settle_account(
    State(s): State<AppState>,
    Admin(a): Admin,
    Path(id): Path<Uuid>,
    Json(b): Json<SettleAccountInput>,
) -> Result<Json<SettleAccountView>, ApiError> {
    Ok(Json(st::set_settle_account(&s.ctx, &a, id, &b).await?))
}

/// 정산 목록 (월·상태·가맹점)
#[utoipa::path(operation_id = "admin_settlements", get, path = "/api/admin/v1/settlements", tag = "admin", security(("bearer" = [])),
    params(SettlementFilter, PageParams), responses((status = 200, body = SettlementList)))]
pub async fn settlements(
    State(s): State<AppState>,
    Admin(a): Admin,
    Query(f): Query<SettlementFilter>,
    Query(pg): Query<PageParams>,
) -> Result<Json<SettlementList>, ApiError> {
    Ok(Json(st::list(&s.ctx, &a, &f, &pg).await?))
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct MonthQuery {
    /// YYYY-MM (끝난 달)
    pub month: String,
}

/// 월 정산 생성 (재무): 끝난 달의 사용 확인된 직접 발행 쿠폰을 가맹점별 draft로. draft는 다시 계산 (BR-60·61)
#[utoipa::path(operation_id = "admin_generate_settlements", post, path = "/api/admin/v1/settlements/generate", tag = "admin", security(("bearer" = [])),
    params(MonthQuery),
    responses((status = 200, body = GenerateResult),
              (status = 422, body = crate::error::Problem, description = "INVALID_MONTH · MONTH_NOT_CLOSED")))]
pub async fn generate_settlements(
    State(s): State<AppState>,
    Admin(a): Admin,
    Query(q): Query<MonthQuery>,
) -> Result<Json<GenerateResult>, ApiError> {
    Ok(Json(
        st::generate(&s.ctx, &a, &q.month, chrono::Utc::now()).await?,
    ))
}

#[utoipa::path(operation_id = "admin_settlement", get, path = "/api/admin/v1/settlements/{id}", tag = "admin", security(("bearer" = [])),
    params(("id" = Uuid, Path)), responses((status = 200, body = SettlementDetail), (status = 404, body = crate::error::Problem)))]
pub async fn settlement(
    State(s): State<AppState>,
    Admin(a): Admin,
    Path(id): Path<Uuid>,
) -> Result<Json<SettlementDetail>, ApiError> {
    Ok(Json(st::detail(&s.ctx, &a, id).await?))
}

/// 정산 확정 (재무): 정산 계좌를 스냅샷
#[utoipa::path(operation_id = "admin_confirm_settlement", post, path = "/api/admin/v1/settlements/{id}/confirm", tag = "admin", security(("bearer" = [])),
    params(("id" = Uuid, Path)),
    responses((status = 200, body = SettlementDetail),
              (status = 409, body = crate::error::Problem, description = "SETTLEMENT_STATE · NO_SETTLE_ACCOUNT")))]
pub async fn confirm_settlement(
    State(s): State<AppState>,
    Admin(a): Admin,
    Path(id): Path<Uuid>,
) -> Result<Json<SettlementDetail>, ApiError> {
    Ok(Json(st::confirm(&s.ctx, &a, id).await?))
}

/// 지급 완료 (재무, 확정자와 다른 사람): 원장 merchant_payout 기록
#[utoipa::path(operation_id = "admin_mark_settlement_paid", post, path = "/api/admin/v1/settlements/{id}/paid", tag = "admin", security(("bearer" = [])),
    params(("id" = Uuid, Path)),
    responses((status = 200, body = SettlementDetail),
              (status = 409, body = crate::error::Problem, description = "SETTLEMENT_STATE · SAME_ADMIN")))]
pub async fn mark_settlement_paid(
    State(s): State<AppState>,
    Admin(a): Admin,
    Path(id): Path<Uuid>,
) -> Result<Json<SettlementDetail>, ApiError> {
    Ok(Json(st::mark_paid(&s.ctx, &a, id).await?))
}

/// 정산 명세 CSV (쿠폰별)
#[utoipa::path(operation_id = "admin_settlement_csv", get, path = "/api/admin/v1/settlements/{id}/export.csv", tag = "admin", security(("bearer" = [])),
    params(("id" = Uuid, Path)), responses((status = 200, content_type = "text/csv", body = String)))]
pub async fn settlement_csv(
    State(s): State<AppState>,
    Admin(a): Admin,
    Path(id): Path<Uuid>,
) -> Result<axum::response::Response, ApiError> {
    Ok(csv_response(st::items_csv(&s.ctx, &a, id).await?))
}

/// 이체 목록 CSV (재무): 그 달의 확정된 정산과 계좌번호. 내려받을 때마다 감사 로그
#[utoipa::path(operation_id = "admin_settlement_transfers_csv", get, path = "/api/admin/v1/settlements/transfers.csv", tag = "admin", security(("bearer" = [])),
    params(MonthQuery), responses((status = 200, content_type = "text/csv", body = String)))]
pub async fn settlement_transfers_csv(
    State(s): State<AppState>,
    Admin(a): Admin,
    Query(q): Query<MonthQuery>,
) -> Result<axum::response::Response, ApiError> {
    Ok(csv_response(st::transfers_csv(&s.ctx, &a, &q.month).await?))
}

/// 만료 통지 설정·최근 실적·지금 실행 시 대상 수 (BR-50)
#[utoipa::path(operation_id = "admin_expiry_notice_settings", get, path = "/api/admin/v1/settings/expiry-notice", tag = "admin", security(("bearer" = [])),
    responses((status = 200, body = ExpiryNoticeOverview)))]
pub async fn expiry_notice_settings(
    State(s): State<AppState>,
    Admin(a): Admin,
) -> Result<Json<ExpiryNoticeOverview>, ApiError> {
    Ok(Json(en::overview(&s.ctx, &a).await?))
}

/// 만료 통지 켜기·끄기, 대상·회차 (ops, 감사 로그)
#[utoipa::path(operation_id = "admin_update_expiry_notice_settings", put, path = "/api/admin/v1/settings/expiry-notice", tag = "admin", security(("bearer" = [])),
    request_body = ExpiryNoticeSettings,
    responses((status = 200, body = ExpiryNoticeOverview), (status = 403, body = crate::error::Problem)))]
pub async fn update_expiry_notice_settings(
    State(s): State<AppState>,
    Admin(a): Admin,
    Json(b): Json<ExpiryNoticeSettings>,
) -> Result<Json<ExpiryNoticeOverview>, ApiError> {
    Ok(Json(en::update(&s.ctx, &a, b).await?))
}

/// 만료 통지 배치를 지금 실행 (ops). 꺼져 있으면 결과만 반영하고 새로 보내지 않는다
#[utoipa::path(operation_id = "admin_run_expiry_notice", post, path = "/api/admin/v1/settings/expiry-notice/run", tag = "admin", security(("bearer" = [])),
    responses((status = 200, body = ExpiryRunSummary), (status = 403, body = crate::error::Problem)))]
pub async fn run_expiry_notice(
    State(s): State<AppState>,
    Admin(a): Admin,
) -> Result<Json<ExpiryRunSummary>, ApiError> {
    Ok(Json(en::run_now(&s.ctx, &a).await?))
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct NotificationParams {
    /// 기본 failed (queued · sending · accepted · delivered · failed)
    pub status: Option<String>,
}

/// 인증 문자 현황: 최근 1시간 발송·차단(사유별), 24시간 차단 많은 IP(해시 앞자리), 한도
#[utoipa::path(operation_id = "admin_otp_overview", get, path = "/api/admin/v1/otp-overview", tag = "admin", security(("bearer" = [])),
    responses((status = 200, body = infra::process::auth::OtpOverview)))]
pub async fn otp_overview(
    State(s): State<AppState>,
    Admin(a): Admin,
) -> Result<Json<infra::process::auth::OtpOverview>, ApiError> {
    Ok(Json(infra::process::auth::otp_overview(&s.ctx, &a).await?))
}

/// 발송 목록 — 기본은 발송 실패 (F-802)
#[utoipa::path(operation_id = "admin_notifications", get, path = "/api/admin/v1/notifications", tag = "admin", security(("bearer" = [])),
    params(NotificationParams, PageParams), responses((status = 200, body = Page<NotificationView>)))]
pub async fn notifications(
    State(s): State<AppState>,
    Admin(a): Admin,
    Query(p): Query<NotificationParams>,
    Query(pg): Query<PageParams>,
) -> Result<Json<Page<NotificationView>>, ApiError> {
    Ok(Json(
        ord::list_notifications(&s.ctx, &a, p.status.as_deref(), &pg).await?,
    ))
}

#[utoipa::path(operation_id = "admin_templates", get, path = "/api/admin/v1/mms-templates", tag = "admin", security(("bearer" = [])),
    responses((status = 200, body = Vec<TemplateSummary>)))]
pub async fn templates(
    State(s): State<AppState>,
    _admin: Admin,
) -> Result<Json<Vec<TemplateSummary>>, ApiError> {
    Ok(Json(tpl::list(&s.ctx).await?))
}

#[derive(Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CreateTemplate {
    pub name: String,
    /// image_top · brand_color · image_full
    pub preset: String,
    /// code128 · qr
    pub barcode_format: String,
}

#[utoipa::path(operation_id = "admin_create_template", post, path = "/api/admin/v1/mms-templates", tag = "admin", security(("bearer" = [])),
    request_body = CreateTemplate,
    responses((status = 200, body = TemplateDetail), (status = 409, body = crate::error::Problem, description = "NAME_TAKEN")))]
pub async fn create_template(
    State(s): State<AppState>,
    Admin(a): Admin,
    Json(r): Json<CreateTemplate>,
) -> Result<Json<TemplateDetail>, ApiError> {
    Ok(Json(
        tpl::create(&s.ctx, &a, &r.name, &r.preset, &r.barcode_format).await?,
    ))
}

#[utoipa::path(operation_id = "admin_template", get, path = "/api/admin/v1/mms-templates/{id}", tag = "admin", security(("bearer" = [])),
    params(("id" = Uuid, Path)), responses((status = 200, body = TemplateDetail), (status = 404, body = crate::error::Problem)))]
pub async fn template(
    State(s): State<AppState>,
    _admin: Admin,
    Path(id): Path<Uuid>,
) -> Result<Json<TemplateDetail>, ApiError> {
    Ok(Json(tpl::get(&s.ctx, id).await?))
}

#[derive(Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SaveDraft {
    pub name: Option<String>,
    pub draft: Draft,
}

#[utoipa::path(operation_id = "admin_save_template", put, path = "/api/admin/v1/mms-templates/{id}", tag = "admin", security(("bearer" = [])),
    params(("id" = Uuid, Path)), request_body = SaveDraft,
    responses((status = 200, body = TemplateDetail),
              (status = 422, body = crate::error::Problem, description = "BARCODE_TOO_SMALL · ELEMENT_OVERLAP · OUT_OF_CANVAS · MISSING_ELEMENT · LAYOUT")))]
pub async fn save_template(
    State(s): State<AppState>,
    Admin(a): Admin,
    Path(id): Path<Uuid>,
    Json(r): Json<SaveDraft>,
) -> Result<Json<TemplateDetail>, ApiError> {
    Ok(Json(
        tpl::save_draft(&s.ctx, &a, id, r.name.as_deref(), &r.draft).await?,
    ))
}

#[derive(Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PreviewRequest {
    /// 저장 전 화면의 초안. 없으면 저장된 초안
    pub draft: Option<Draft>,
    /// 이 상품의 제휴 상품명·사용처·이미지로. 없으면 샘플 값
    pub product_id: Option<Uuid>,
}

#[utoipa::path(operation_id = "admin_preview_template", post, path = "/api/admin/v1/mms-templates/{id}/preview", tag = "admin", security(("bearer" = [])),
    params(("id" = Uuid, Path)), request_body = PreviewRequest,
    responses((status = 200, body = Preview), (status = 422, body = crate::error::Problem)))]
pub async fn preview_template(
    State(s): State<AppState>,
    Admin(a): Admin,
    Path(id): Path<Uuid>,
    Json(r): Json<PreviewRequest>,
) -> Result<Json<Preview>, ApiError> {
    Ok(Json(
        tpl::preview(&s.ctx, &a, id, r.draft.as_ref(), r.product_id).await?,
    ))
}

#[derive(Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct TestSendRequest {
    /// 운영자 휴대폰 번호
    pub phone: String,
    pub product_id: Option<Uuid>,
}

#[utoipa::path(operation_id = "admin_test_send", post, path = "/api/admin/v1/mms-templates/{id}/test-send", tag = "admin", security(("bearer" = [])),
    params(("id" = Uuid, Path)), request_body = TestSendRequest,
    responses((status = 200, body = TestSent), (status = 422, body = crate::error::Problem)))]
pub async fn test_send(
    State(s): State<AppState>,
    Admin(a): Admin,
    Path(id): Path<Uuid>,
    Json(r): Json<TestSendRequest>,
) -> Result<Json<TestSent>, ApiError> {
    Ok(Json(
        tpl::test_send(&s.ctx, &a, id, &r.phone, r.product_id).await?,
    ))
}

#[derive(Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PublishRequest {
    /// 미리보기·테스트 발송·스캔 확인을 마쳤다 (BR-25g)
    pub scan_checked: bool,
}

#[utoipa::path(operation_id = "admin_publish", post, path = "/api/admin/v1/mms-templates/{id}/publish", tag = "admin", security(("bearer" = [])),
    params(("id" = Uuid, Path)), request_body = PublishRequest,
    responses((status = 200, body = TemplateDetail),
              (status = 403, body = crate::error::Problem, description = "관리자(super)만"),
              (status = 422, body = crate::error::Problem, description = "SCAN_NOT_CHECKED")))]
pub async fn publish(
    State(s): State<AppState>,
    Admin(a): Admin,
    Path(id): Path<Uuid>,
    Json(r): Json<PublishRequest>,
) -> Result<Json<TemplateDetail>, ApiError> {
    Ok(Json(tpl::publish(&s.ctx, &a, id, r.scan_checked).await?))
}

#[utoipa::path(operation_id = "admin_versions", get, path = "/api/admin/v1/mms-templates/{id}/versions", tag = "admin", security(("bearer" = [])),
    params(("id" = Uuid, Path)), responses((status = 200, body = Vec<VersionInfo>)))]
pub async fn versions(
    State(s): State<AppState>,
    _admin: Admin,
    Path(id): Path<Uuid>,
) -> Result<Json<Vec<VersionInfo>>, ApiError> {
    Ok(Json(tpl::versions(&s.ctx, id).await?))
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct RepublishParams {
    pub version: i32,
}

#[utoipa::path(operation_id = "admin_republish", post, path = "/api/admin/v1/mms-templates/{id}/republish", tag = "admin", security(("bearer" = [])),
    params(("id" = Uuid, Path), RepublishParams),
    responses((status = 200, body = TemplateDetail), (status = 404, body = crate::error::Problem)))]
pub async fn republish(
    State(s): State<AppState>,
    Admin(a): Admin,
    Path(id): Path<Uuid>,
    Query(p): Query<RepublishParams>,
) -> Result<Json<TemplateDetail>, ApiError> {
    Ok(Json(tpl::republish(&s.ctx, &a, id, p.version).await?))
}

// ── 직접 계약 숙소 노쇼 확인 (BR-104) ──

/// 확인 대기 노쇼 신고 (오래된 것부터)
#[utoipa::path(operation_id = "admin_no_show_reports", get, path = "/api/admin/v1/no-show-reports", tag = "admin", security(("bearer" = [])),
    params(PageParams), responses((status = 200, body = Page<NoShowReport>)))]
pub async fn no_show_reports(
    State(s): State<AppState>,
    Admin(a): Admin,
    Query(pg): Query<PageParams>,
) -> Result<Json<Page<NoShowReport>>, ApiError> {
    Ok(Json(pbk::no_show_reports(&s.ctx, &a, &pg).await?))
}

#[derive(Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct NoShowDecision {
    /// true: 노쇼 확정(정산 포함) · false: 노쇼 아님(평소처럼 이용 완료)
    pub confirm: bool,
    /// 확인 내용 (2~200자, 감사 로그)
    pub memo: String,
}

/// 노쇼 신고 확인 (운영·상담)
#[utoipa::path(operation_id = "admin_no_show_decide", post, path = "/api/admin/v1/bookings/{no}/no-show-decision", tag = "admin", security(("bearer" = [])),
    params(("no" = String, Path)), request_body = NoShowDecision,
    responses((status = 204), (status = 409, body = crate::error::Problem)))]
pub async fn decide_no_show(
    State(s): State<AppState>,
    Admin(a): Admin,
    Path(no): Path<String>,
    Json(b): Json<NoShowDecision>,
) -> Result<axum::http::StatusCode, ApiError> {
    pbk::decide_no_show(&s.ctx, &a, &no, b.confirm, &b.memo).await?;
    Ok(axum::http::StatusCode::NO_CONTENT)
}

// ── 운영 기준 데이터: 메시지 템플릿·약관 ──

/// 코드가 보내는 템플릿 전체 (등록 안 된 것은 `missing`)
#[utoipa::path(operation_id = "admin_message_templates", get, path = "/api/admin/v1/message-templates", tag = "admin", security(("bearer" = [])),
    responses((status = 200, body = Vec<MessageTemplate>)))]
pub async fn message_templates(
    State(s): State<AppState>,
    Admin(a): Admin,
) -> Result<Json<Vec<MessageTemplate>>, ApiError> {
    Ok(Json(refdata::list_templates(&s.ctx, &a).await?))
}

#[utoipa::path(operation_id = "admin_message_template", get, path = "/api/admin/v1/message-templates/{code}", tag = "admin", security(("bearer" = [])),
    params(("code" = String, Path)), responses((status = 200, body = MessageTemplateDetail), (status = 404, body = crate::error::Problem)))]
pub async fn message_template(
    State(s): State<AppState>,
    Admin(a): Admin,
    Path(code): Path<String>,
) -> Result<Json<MessageTemplateDetail>, ApiError> {
    Ok(Json(refdata::template_detail(&s.ctx, &a, &code).await?))
}

/// 템플릿 저장 (운영). 법무 승인 기록 필수, 새 판으로 바뀌고 이전 문구는 기록에 남는다
#[utoipa::path(operation_id = "admin_save_message_template", put, path = "/api/admin/v1/message-templates/{code}", tag = "admin", security(("bearer" = [])),
    params(("code" = String, Path)), request_body = MessageTemplateInput,
    responses((status = 200, body = MessageTemplateDetail),
              (status = 422, body = crate::error::Problem, description = "UNKNOWN_VAR · KAKAO_TEMPLATE_REQUIRED · FALLBACK_REQUIRED · LEGAL_NOTE_REQUIRED · INVALID_BODY")))]
pub async fn save_message_template(
    State(s): State<AppState>,
    Admin(a): Admin,
    Path(code): Path<String>,
    Json(b): Json<MessageTemplateInput>,
) -> Result<Json<MessageTemplateDetail>, ApiError> {
    Ok(Json(refdata::save_template(&s.ctx, &a, &code, &b).await?))
}

/// 예시 값으로 채워 본 문구·바이트 (저장하지 않음)
#[utoipa::path(operation_id = "admin_preview_message_template", post, path = "/api/admin/v1/message-templates/{code}/preview", tag = "admin", security(("bearer" = [])),
    params(("code" = String, Path)), request_body = MessageTemplateInput,
    responses((status = 200, body = MessageTemplatePreview), (status = 422, body = crate::error::Problem)))]
pub async fn preview_message_template(
    Admin(a): Admin,
    Path(code): Path<String>,
    Json(b): Json<MessageTemplateInput>,
) -> Result<Json<MessageTemplatePreview>, ApiError> {
    Ok(Json(refdata::preview(&a, &code, &b)?))
}

/// 운영 전환 점검: 가짜 연동·로컬 저장소·등록 안 된 문구·약관 등 (값은 보여 주지 않음)
#[utoipa::path(operation_id = "admin_launch_check", get, path = "/api/admin/v1/launch-check", tag = "admin", security(("bearer" = [])),
    responses((status = 200, body = infra::process::launch_check::LaunchCheck)))]
pub async fn launch_check(
    State(s): State<AppState>,
    Admin(a): Admin,
) -> Result<Json<infra::process::launch_check::LaunchCheck>, ApiError> {
    Ok(Json(infra::process::launch_check::run(&s.ctx, &a).await?))
}

#[utoipa::path(operation_id = "admin_terms", get, path = "/api/admin/v1/terms", tag = "admin", security(("bearer" = [])),
    responses((status = 200, body = Vec<TermView>)))]
pub async fn terms(
    State(s): State<AppState>,
    Admin(a): Admin,
) -> Result<Json<Vec<TermView>>, ApiError> {
    Ok(Json(refdata::list_terms(&s.ctx, &a).await?))
}

/// 약관 새 판 등록 (운영). 원문 HTML을 저장소에 올리고 sha256을 남긴다. 고치지 않고 새 판으로만
#[utoipa::path(operation_id = "admin_create_term", post, path = "/api/admin/v1/terms", tag = "admin", security(("bearer" = [])),
    request_body = NewTerm,
    responses((status = 200, body = TermView), (status = 409, body = crate::error::Problem, description = "VERSION_EXISTS"),
              (status = 422, body = crate::error::Problem, description = "INVALID_KIND · INVALID_VERSION · INVALID_BODY · INVALID_EFFECTIVE_AT")))]
pub async fn create_term(
    State(s): State<AppState>,
    Admin(a): Admin,
    Json(b): Json<NewTerm>,
) -> Result<Json<TermView>, ApiError> {
    Ok(Json(refdata::create_term(&s.ctx, &a, &b).await?))
}

// ── 가맹점 안내 기록·운영자 수동 안내 (BR-114) ──

/// 가맹점에 보낸 안내 (시스템·운영자, 최근부터, 팝업 확인·문자 수)
#[utoipa::path(operation_id = "admin_merchant_partner_notices", get, path = "/api/admin/v1/merchants/{id}/partner-notices", tag = "admin", security(("bearer" = [])),
    params(("id" = Uuid, Path), PageParams), responses((status = 200, body = Page<AdminPartnerNotice>)))]
pub async fn merchant_partner_notices(
    State(s): State<AppState>,
    Admin(a): Admin,
    Path(id): Path<Uuid>,
    Query(pg): Query<PageParams>,
) -> Result<Json<Page<AdminPartnerNotice>>, ApiError> {
    Ok(Json(palert::admin_list_notices(&s.ctx, &a, id, &pg).await?))
}

/// 운영자 수동 안내 (운영·상담). 고정 제목 + 메모 200자. 10분 안에 같은 안내면 409 `DUPLICATE_NOTICE` → `force`로 다시
#[utoipa::path(operation_id = "admin_send_merchant_partner_notice", post, path = "/api/admin/v1/merchants/{id}/partner-notices", tag = "admin", security(("bearer" = [])),
    params(("id" = Uuid, Path)), request_body = AdminNoticeInput,
    responses((status = 200, body = AdminNoticeSent), (status = 409, body = crate::error::Problem, description = "DUPLICATE_NOTICE"),
              (status = 422, body = crate::error::Problem, description = "INVALID_MEMO · INVALID_CHANNEL · INVALID_BOOKING")))]
pub async fn send_merchant_partner_notice(
    State(s): State<AppState>,
    Admin(a): Admin,
    Path(id): Path<Uuid>,
    Json(b): Json<AdminNoticeInput>,
) -> Result<Json<AdminNoticeSent>, ApiError> {
    Ok(Json(palert::send_admin_notice(&s.ctx, &a, id, &b).await?))
}

// ── 벤더·공급사 정산, 항공 제휴 (BR-93·95) ──

/// 벤더·공급사 정산 목록
#[utoipa::path(operation_id = "admin_partner_settlements", get, path = "/api/admin/v1/partner-settlements", tag = "admin", security(("bearer" = [])),
    params(PartnerSettlementFilter, PageParams), responses((status = 200, body = Page<PartnerSettlementSummary>)))]
pub async fn partner_settlements(
    State(s): State<AppState>,
    Admin(a): Admin,
    Query(f): Query<PartnerSettlementFilter>,
    Query(pg): Query<PageParams>,
) -> Result<Json<Page<PartnerSettlementSummary>>, ApiError> {
    Ok(Json(ps::list(&s.ctx, &a, &f, &pg).await?))
}

/// 벤더·공급사 월 정산 생성 (재무): 끝난 달 원장(매입 − 회수)을 상대별·건별로. draft는 다시 계산
#[utoipa::path(operation_id = "admin_generate_partner_settlements", post, path = "/api/admin/v1/partner-settlements/generate", tag = "admin", security(("bearer" = [])),
    params(MonthQuery),
    responses((status = 200, body = PartnerGenerateResult),
              (status = 422, body = crate::error::Problem, description = "INVALID_MONTH · MONTH_NOT_CLOSED")))]
pub async fn generate_partner_settlements(
    State(s): State<AppState>,
    Admin(a): Admin,
    Query(q): Query<MonthQuery>,
) -> Result<Json<PartnerGenerateResult>, ApiError> {
    Ok(Json(
        ps::generate(&s.ctx, &a, &q.month, chrono::Utc::now()).await?,
    ))
}

#[utoipa::path(operation_id = "admin_partner_settlement", get, path = "/api/admin/v1/partner-settlements/{id}", tag = "admin", security(("bearer" = [])),
    params(("id" = Uuid, Path)), responses((status = 200, body = PartnerSettlementDetail), (status = 404, body = crate::error::Problem)))]
pub async fn partner_settlement(
    State(s): State<AppState>,
    Admin(a): Admin,
    Path(id): Path<Uuid>,
) -> Result<Json<PartnerSettlementDetail>, ApiError> {
    Ok(Json(ps::detail(&s.ctx, &a, id).await?))
}

/// 상대 정산서 올리기 (재무): 본문은 CSV 그대로 (`식별자,금액`, 머리줄 있어도 됨)
#[utoipa::path(operation_id = "admin_partner_statement", post, path = "/api/admin/v1/partner-settlements/{id}/statement", tag = "admin", security(("bearer" = [])),
    params(("id" = Uuid, Path)), request_body(content = String, content_type = "text/csv"),
    responses((status = 200, body = PartnerSettlementDetail),
              (status = 422, body = crate::error::Problem, description = "STATEMENT_FORMAT"),
              (status = 409, body = crate::error::Problem, description = "SETTLEMENT_STATE")))]
pub async fn partner_statement(
    State(s): State<AppState>,
    Admin(a): Admin,
    Path(id): Path<Uuid>,
    body: String,
) -> Result<Json<PartnerSettlementDetail>, ApiError> {
    Ok(Json(ps::upload_statement(&s.ctx, &a, id, &body).await?))
}

#[derive(Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PartnerConfirmRequest {
    /// 원장과 다른 건이 있으면 필수 (300자)
    pub diff_reason: Option<String>,
}

/// 확정 (재무): 지급액 = 정산서 금액
#[utoipa::path(operation_id = "admin_confirm_partner_settlement", post, path = "/api/admin/v1/partner-settlements/{id}/confirm", tag = "admin", security(("bearer" = [])),
    params(("id" = Uuid, Path)), request_body = PartnerConfirmRequest,
    responses((status = 200, body = PartnerSettlementDetail),
              (status = 409, body = crate::error::Problem, description = "NO_STATEMENT · SETTLEMENT_STATE"),
              (status = 422, body = crate::error::Problem, description = "DIFF_REASON_REQUIRED")))]
pub async fn confirm_partner_settlement(
    State(s): State<AppState>,
    Admin(a): Admin,
    Path(id): Path<Uuid>,
    Json(b): Json<PartnerConfirmRequest>,
) -> Result<Json<PartnerSettlementDetail>, ApiError> {
    Ok(Json(
        ps::confirm(&s.ctx, &a, id, b.diff_reason.as_deref()).await?,
    ))
}

/// 지급 완료 (재무, 확정한 사람과 다른 사람)
#[utoipa::path(operation_id = "admin_partner_settlement_paid", post, path = "/api/admin/v1/partner-settlements/{id}/paid", tag = "admin", security(("bearer" = [])),
    params(("id" = Uuid, Path)),
    responses((status = 200, body = PartnerSettlementDetail), (status = 409, body = crate::error::Problem, description = "SAME_ADMIN · SETTLEMENT_STATE")))]
pub async fn partner_settlement_paid(
    State(s): State<AppState>,
    Admin(a): Admin,
    Path(id): Path<Uuid>,
) -> Result<Json<PartnerSettlementDetail>, ApiError> {
    Ok(Json(ps::mark_paid(&s.ctx, &a, id).await?))
}

/// 그 달 항공 제휴 기록 (없으면 우리 이동 수만, status = none)
#[utoipa::path(operation_id = "admin_flight_affiliate", get, path = "/api/admin/v1/affiliate/flight/{month}", tag = "admin", security(("bearer" = [])),
    params(("month" = String, Path, description = "YYYY-MM")), responses((status = 200, body = AffiliateStatement)))]
pub async fn flight_affiliate(
    State(s): State<AppState>,
    Admin(a): Admin,
    Path(month): Path<String>,
) -> Result<Json<AffiliateStatement>, ApiError> {
    Ok(Json(ps::affiliate_month(&s.ctx, &a, &month).await?))
}

/// 제휴처 월 보고 기록 (재무, 끝난 달, 입금 확인 전까지 고칠 수 있음)
#[utoipa::path(operation_id = "admin_record_flight_affiliate", put, path = "/api/admin/v1/affiliate/flight/{month}", tag = "admin", security(("bearer" = [])),
    params(("month" = String, Path)), request_body = AffiliateInput,
    responses((status = 200, body = AffiliateStatement), (status = 422, body = crate::error::Problem, description = "MONTH_NOT_CLOSED")))]
pub async fn record_flight_affiliate(
    State(s): State<AppState>,
    Admin(a): Admin,
    Path(month): Path<String>,
    Json(b): Json<AffiliateInput>,
) -> Result<Json<AffiliateStatement>, ApiError> {
    Ok(Json(
        ps::record_affiliate(&s.ctx, &a, &month, &b, chrono::Utc::now()).await?,
    ))
}

/// 제휴 수수료 입금 확인 (재무, 기록한 사람과 다른 사람)
#[utoipa::path(operation_id = "admin_flight_affiliate_received", post, path = "/api/admin/v1/affiliate/flight/{month}/received", tag = "admin", security(("bearer" = [])),
    params(("month" = String, Path)),
    responses((status = 200, body = AffiliateStatement), (status = 409, body = crate::error::Problem, description = "SAME_ADMIN")))]
pub async fn flight_affiliate_received(
    State(s): State<AppState>,
    Admin(a): Admin,
    Path(month): Path<String>,
) -> Result<Json<AffiliateStatement>, ApiError> {
    Ok(Json(ps::affiliate_received(&s.ctx, &a, &month).await?))
}

// ── 가맹점 어드민 계정 (운영·관리자가 만들고 임시 비밀번호 전달) ──

#[utoipa::path(operation_id = "admin_merchant_accounts", get, path = "/api/admin/v1/merchants/{id}/accounts", tag = "admin", security(("bearer" = [])),
    params(("id" = Uuid, Path)), responses((status = 200, body = Vec<MerchantAccount>)))]
pub async fn merchant_accounts(
    State(s): State<AppState>,
    Admin(a): Admin,
    Path(id): Path<Uuid>,
) -> Result<Json<Vec<MerchantAccount>>, ApiError> {
    Ok(Json(pa::list_accounts(&s.ctx, &a, id).await?))
}

/// 가맹점 계정 만들기: 임시 비밀번호는 이 응답에만 있다 (가맹점은 첫 로그인에서 바꾼다)
#[utoipa::path(operation_id = "admin_create_merchant_account", post, path = "/api/admin/v1/merchants/{id}/accounts", tag = "admin", security(("bearer" = [])),
    params(("id" = Uuid, Path)), request_body = NewMerchantAccount,
    responses((status = 200, body = IssuedPassword), (status = 409, body = crate::error::Problem, description = "LOGIN_ID_TAKEN"),
              (status = 422, body = crate::error::Problem, description = "INVALID_LOGIN_ID · INVALID_NAME")))]
pub async fn create_merchant_account(
    State(s): State<AppState>,
    Admin(a): Admin,
    Path(id): Path<Uuid>,
    Json(input): Json<NewMerchantAccount>,
) -> Result<Json<IssuedPassword>, ApiError> {
    Ok(Json(pa::create_account(&s.ctx, &a, id, &input).await?))
}

/// 비밀번호 초기화: 새 임시 비밀번호, 그 계정의 모든 세션이 끊긴다
#[utoipa::path(operation_id = "admin_reset_merchant_password", post, path = "/api/admin/v1/merchants/{id}/accounts/{account_id}/reset-password", tag = "admin", security(("bearer" = [])),
    params(("id" = Uuid, Path), ("account_id" = Uuid, Path)), responses((status = 200, body = IssuedPassword)))]
pub async fn reset_merchant_password(
    State(s): State<AppState>,
    Admin(a): Admin,
    Path((id, account_id)): Path<(Uuid, Uuid)>,
) -> Result<Json<IssuedPassword>, ApiError> {
    Ok(Json(pa::reset_password(&s.ctx, &a, id, account_id).await?))
}

#[derive(Deserialize, ToSchema)]
pub struct ActiveRequest {
    pub active: bool,
}

/// 계정 정지·다시 쓰기. 정지하면 세션이 바로 끊긴다
#[utoipa::path(operation_id = "admin_set_merchant_account_active", put, path = "/api/admin/v1/merchants/{id}/accounts/{account_id}/active", tag = "admin", security(("bearer" = [])),
    params(("id" = Uuid, Path), ("account_id" = Uuid, Path)), request_body = ActiveRequest, responses((status = 200, body = MerchantAccount)))]
pub async fn set_merchant_account_active(
    State(s): State<AppState>,
    Admin(a): Admin,
    Path((id, account_id)): Path<(Uuid, Uuid)>,
    Json(r): Json<ActiveRequest>,
) -> Result<Json<MerchantAccount>, ApiError> {
    Ok(Json(
        pa::set_active(&s.ctx, &a, id, account_id, r.active).await?,
    ))
}

pub fn routes() -> axum::Router<AppState> {
    use axum::routing::{delete, get, post, put};
    axum::Router::new()
        .route("/auth/login", post(login))
        .route("/auth/logout", post(logout))
        .route("/me", get(me))
        .route("/products", get(products))
        .route("/products/{id}", get(product))
        .route("/products/{id}/images", post(upload_image))
        .route("/products/{id}/mms-image", post(upload_mms_image))
        .route("/products/{id}/mms-preview", post(product_mms_preview))
        .route("/products/{id}/test-send", post(product_test_send))
        .route("/products/{id}/delivery", put(product_delivery))
        .route("/products/{id}/detail", put(product_detail))
        .route("/products/{id}/detail/review", post(product_detail_review))
        .route("/products/{id}/detail/reject", post(product_detail_reject))
        .route(
            "/products/{id}/detail/draft",
            delete(product_detail_discard),
        )
        .route("/orders", get(orders))
        .route("/orders/{orderNo}", get(order))
        .route("/coupons", get(coupons))
        .route("/coupons/{id}", get(coupon))
        .route("/coupons/{id}/reveal-code", post(reveal_coupon_code))
        .route("/no-show-reports", get(no_show_reports))
        .route("/bookings/{no}/no-show-decision", post(decide_no_show))
        .route("/coupons/{id}/resend", post(resend_coupon))
        .route("/coupons/{id}/reissue-link", post(reissue_coupon_link))
        .route("/refunds", get(refunds))
        .route("/refunds/{id}", get(refund))
        .route("/refunds/{id}/approve", post(approve_refund))
        .route("/refunds/{id}/verify-holder", post(verify_refund_holder))
        .route("/refunds/{id}/holder-check", post(record_refund_holder))
        .route("/refunds/{id}/reveal-account", post(reveal_refund_account))
        .route("/refunds/{id}/paid", post(mark_refund_paid))
        .route("/refunds/{id}/reject", post(reject_refund))
        .route("/refunds/{id}/resolve", post(resolve_refund))
        .route(
            "/settings/expiry-notice",
            get(expiry_notice_settings).put(update_expiry_notice_settings),
        )
        .route("/settings/expiry-notice/run", post(run_expiry_notice))
        .route("/merchants", get(merchants))
        .route(
            "/merchants/{id}/refund-all",
            get(merchant_refund_preview).post(merchant_refund_all),
        )
        .route(
            "/merchants/{id}/partner-notices",
            get(merchant_partner_notices).post(send_merchant_partner_notice),
        )
        .route("/message-templates", get(message_templates))
        .route(
            "/message-templates/{code}",
            get(message_template).put(save_message_template),
        )
        .route(
            "/message-templates/{code}/preview",
            post(preview_message_template),
        )
        .route("/terms", get(terms).post(create_term))
        .route("/launch-check", get(launch_check))
        .route("/vendors", get(vendors))
        .route(
            "/merchants/{id}/settle-account",
            get(merchant_settle_account).put(set_merchant_settle_account),
        )
        .route("/settlements", get(settlements))
        .route("/settlements/generate", post(generate_settlements))
        .route("/settlements/transfers.csv", get(settlement_transfers_csv))
        .route("/settlements/{id}", get(settlement))
        .route("/settlements/{id}/confirm", post(confirm_settlement))
        .route("/settlements/{id}/paid", post(mark_settlement_paid))
        .route("/settlements/{id}/export.csv", get(settlement_csv))
        .route(
            "/merchants/{id}/accounts",
            get(merchant_accounts).post(create_merchant_account),
        )
        .route(
            "/merchants/{id}/accounts/{account_id}/reset-password",
            post(reset_merchant_password),
        )
        .route(
            "/merchants/{id}/accounts/{account_id}/active",
            put(set_merchant_account_active),
        )
        .route("/partner-settlements", get(partner_settlements))
        .route(
            "/partner-settlements/generate",
            post(generate_partner_settlements),
        )
        .route("/partner-settlements/{id}", get(partner_settlement))
        .route(
            "/partner-settlements/{id}/statement",
            post(partner_statement),
        )
        .route(
            "/partner-settlements/{id}/confirm",
            post(confirm_partner_settlement),
        )
        .route(
            "/partner-settlements/{id}/paid",
            post(partner_settlement_paid),
        )
        .route(
            "/affiliate/flight/{month}",
            get(flight_affiliate).put(record_flight_affiliate),
        )
        .route(
            "/affiliate/flight/{month}/received",
            post(flight_affiliate_received),
        )
        .route(
            "/vendors/{id}/refund-all",
            get(vendor_refund_preview).post(vendor_refund_all),
        )
        .route("/notifications", get(notifications))
        .route("/otp-overview", get(otp_overview))
        .route("/banned-words", get(banned_word_list).post(banned_word_add))
        .route("/banned-words/check", post(banned_word_check))
        .route("/banned-words/{id}", delete(banned_word_remove))
        .route("/mms-templates", get(templates).post(create_template))
        .route("/mms-templates/{id}", get(template).put(save_template))
        .route("/mms-templates/{id}/preview", post(preview_template))
        .route("/mms-templates/{id}/test-send", post(test_send))
        .route("/mms-templates/{id}/publish", post(publish))
        .route("/mms-templates/{id}/versions", get(versions))
        .route("/mms-templates/{id}/republish", post(republish))
        // 이미지 상한(2MB)보다 조금 크게 받아 우리 오류 문구(IMAGE_TOO_LARGE)로 답한다
        .layer(axum::extract::DefaultBodyLimit::max(4 * 1024 * 1024))
}
