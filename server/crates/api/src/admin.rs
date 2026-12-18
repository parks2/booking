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
use infra::process::admin_products::{self, AdminProduct};
use infra::process::media::{self, Slot, Uploaded};
use infra::process::mms_templates::{
    self as tpl, Draft, Preview, ProductMmsPreview, TemplateDetail, TemplateSummary, TestSent,
    VersionInfo,
};
use infra::process::product_delivery::{self, DeliveryConfig, DeliveryTest};
use infra::process::product_detail::{self, DetailBlock};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

/// 운영자 토큰 → 활성 운영자 (비활성화되면 바로 401)
pub struct Admin(pub AdminUser);

impl<S> FromRequestParts<S> for Admin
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
        let id = match (c.kind, c.sub) {
            (Kind::Admin, Some(sub)) => {
                Uuid::parse_str(&sub).map_err(|_| ApiError::Unauthorized)?
            }
            _ => return Err(ApiError::Unauthorized),
        };
        admin_auth::active_admin(&app.ctx, id)
            .await?
            .map(Admin)
            .ok_or(ApiError::Unauthorized)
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
    Json(r): Json<LoginRequest>,
) -> Result<Json<LoginResponse>, ApiError> {
    let admin = admin_auth::login(&s.ctx, &r.email, &r.password, &r.otp).await?;
    Ok(Json(LoginResponse {
        token: s.jwt.admin(admin.id),
        expires_in: crate::auth::ADMIN_TTL_SECS,
        admin,
    }))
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

#[utoipa::path(operation_id = "admin_products", get, path = "/api/admin/v1/products", tag = "admin", security(("bearer" = [])), params(ProductListParams),
    responses((status = 200, body = Vec<AdminProduct>)))]
pub async fn products(
    State(s): State<AppState>,
    _admin: Admin,
    Query(p): Query<ProductListParams>,
) -> Result<Json<Vec<AdminProduct>>, ApiError> {
    let blank = |v: Option<String>| v.filter(|x| !x.trim().is_empty());
    Ok(Json(
        admin_products::list(
            &s.ctx,
            blank(p.q).as_deref(),
            blank(p.delivery_mode).as_deref(),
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

/// 추가 이미지 순서·빼기와 상세 블록 저장 (BR-78)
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

pub fn routes() -> axum::Router<AppState> {
    use axum::routing::{get, post, put};
    axum::Router::new()
        .route("/auth/login", post(login))
        .route("/me", get(me))
        .route("/products", get(products))
        .route("/products/{id}", get(product))
        .route("/products/{id}/images", post(upload_image))
        .route("/products/{id}/mms-image", post(upload_mms_image))
        .route("/products/{id}/mms-preview", post(product_mms_preview))
        .route("/products/{id}/test-send", post(product_test_send))
        .route("/products/{id}/delivery", put(product_delivery))
        .route("/products/{id}/detail", put(product_detail))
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
