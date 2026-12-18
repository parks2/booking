//! 상품 발송 설정 (F-809·810, BR-25b·25c·77): 발송 방식·생성기 템플릿·이미지 문구를 바꾸려면
//! **그 설정으로 테스트 발송** → 저장. 테스트 발송은 실제 쿠폰 도착 메시지(M-02-*)와 같은 조립·합성을 샘플 쿠폰번호로 한다.
//! 저장은 같은 상품·같은 설정(게시 버전 포함)의 24시간 안 테스트 기록이 있어야 `delivery_tested_at`을 갱신한다.
//! 판매 중 상품은 그 기록 없이 설정을 바꿀 수 없다. 판매 전 상품은 바꾸면 `delivery_tested_at`이 지워진다(판매 시작 조건, BR-76).
use super::admin_auth::{audit, AdminUser, Role};
use super::admin_products::{self, AdminProduct};
use super::mms_templates::{self, Draft};
use super::notifications::compose_sample;
use super::{Ctx, PResult, ProcessError};
use chrono::Utc;
use integrations::messaging::{Body, OutboundMessage};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use uuid::Uuid;

/// 테스트 기록이 저장에 쓰일 수 있는 시간
pub const TEST_VALID_HOURS: i64 = 24;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DeliveryConfig {
    /// link · mms_image · text_code
    pub delivery_mode: String,
    /// mms_image일 때 필수 (게시된 템플릿)
    #[serde(default)]
    pub mms_template_id: Option<Uuid>,
    /// 이미지·문자에 넣을 제휴 상품명 (40자, 비우면 상품명)
    #[serde(default)]
    pub mms_display_name: Option<String>,
    /// 이미지·문자에 넣을 사용처 (60자, 비우면 가맹점명·브랜드)
    #[serde(default)]
    pub mms_usage_place: Option<String>,
}

impl DeliveryConfig {
    /// 앞뒤 공백 정리, 빈 값은 없음으로. 템플릿은 MMS 방식에서만 남긴다
    fn normalized(mut self) -> Self {
        let clean = |v: Option<String>| v.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
        self.delivery_mode = self.delivery_mode.trim().to_string();
        self.mms_display_name = clean(self.mms_display_name);
        self.mms_usage_place = clean(self.mms_usage_place);
        if self.delivery_mode != "mms_image" {
            self.mms_template_id = None;
        }
        self
    }
}

#[derive(sqlx::FromRow)]
struct ProductRow {
    source: String,
    status: String,
    brand: String,
    name: String,
    place_default: String,
    valid_days: i32,
    mms_image_key: Option<String>,
    delivery_mode: String,
    mms_template_id: Option<Uuid>,
    mms_display_name: Option<String>,
    mms_usage_place: Option<String>,
}

impl ProductRow {
    fn config(&self) -> DeliveryConfig {
        DeliveryConfig {
            delivery_mode: self.delivery_mode.clone(),
            mms_template_id: self.mms_template_id,
            mms_display_name: self.mms_display_name.clone(),
            mms_usage_place: self.mms_usage_place.clone(),
        }
        .normalized()
    }
}

const PRODUCT_SQL: &str = "SELECT p.source, p.status, p.brand, p.name, COALESCE(m.name, p.brand) AS place_default, p.valid_days,
        p.mms_image_key, p.delivery_mode, p.mms_template_id, p.mms_display_name, p.mms_usage_place
 FROM products p LEFT JOIN merchants m ON m.id = p.merchant_id WHERE p.id = $1";

async fn product(ctx: &Ctx, id: Uuid) -> PResult<ProductRow> {
    sqlx::query_as(PRODUCT_SQL)
        .bind(id)
        .fetch_optional(&ctx.pool)
        .await?
        .ok_or_else(|| ProcessError::rule(404, "NOT_FOUND", "상품을 찾을 수 없어요"))
}

/// 게시된 템플릿 → (버전, 초안 형태). 게시 전·보관이면 오류
async fn published(ctx: &Ctx, template_id: Uuid) -> PResult<(i32, Draft)> {
    let row: Option<(String, Option<i32>, Option<String>, Option<i32>, Option<i32>, Option<String>, Option<Value>)> =
        sqlx::query_as(
            "SELECT t.status, v.version, v.barcode_format, v.canvas_w, v.canvas_h, v.preset, v.layout
             FROM mms_image_templates t
             LEFT JOIN mms_image_template_versions v ON v.template_id = t.id AND v.version = t.published_version
             WHERE t.id = $1",
        )
        .bind(template_id)
        .fetch_optional(&ctx.pool)
        .await?;
    match row {
        Some((status, Some(version), Some(fmt), Some(w), Some(h), Some(preset), Some(layout)))
            if status != "archived" =>
        {
            Ok((
                version,
                Draft {
                    preset,
                    barcode_format: fmt,
                    canvas_w: w.max(0) as u32,
                    canvas_h: h.max(0) as u32,
                    layout,
                },
            ))
        }
        Some((status, ..)) if status != "archived" => Err(ProcessError::rule(
            422,
            "TEMPLATE_NOT_PUBLISHED",
            "게시된 템플릿만 고를 수 있어요",
        )),
        _ => Err(ProcessError::rule(
            422,
            "TEMPLATE_NOT_FOUND",
            "바코드 템플릿을 찾을 수 없어요",
        )),
    }
}

fn has_product_image(layout: &Value) -> bool {
    layout["elements"]
        .as_array()
        .is_some_and(|els| els.iter().any(|e| e["type"] == "product_image"))
}

/// 설정 검사 → 저장·테스트 기록에 쓰는 설정 JSON(게시 버전 포함)과 MMS 템플릿
async fn check(ctx: &Ctx, p: &ProductRow, cfg: &DeliveryConfig) -> PResult<(Value, Option<Draft>)> {
    if !["link", "mms_image", "text_code"].contains(&cfg.delivery_mode.as_str()) {
        return Err(ProcessError::rule(
            422,
            "DELIVERY_MODE",
            "발송 방식은 링크·바코드 이미지·문자 중 하나예요",
        ));
    }
    if p.source == "direct" && cfg.delivery_mode != "link" {
        return Err(ProcessError::rule(
            422,
            "DELIVERY_MODE_NOT_ALLOWED",
            "직접 계약 이용권은 쿠폰 페이지(링크) 방식만 쓸 수 있어요",
        ));
    }
    if cfg
        .mms_display_name
        .as_ref()
        .is_some_and(|s| s.chars().count() > 40)
    {
        return Err(ProcessError::rule(
            422,
            "DISPLAY_NAME_TOO_LONG",
            "제휴 상품명은 40자까지예요",
        ));
    }
    if cfg
        .mms_usage_place
        .as_ref()
        .is_some_and(|s| s.chars().count() > 60)
    {
        return Err(ProcessError::rule(
            422,
            "USAGE_PLACE_TOO_LONG",
            "사용처 문구는 60자까지예요",
        ));
    }
    super::banned_words::check_admin(
        ctx,
        &[
            cfg.mms_display_name.as_deref().unwrap_or(""),
            cfg.mms_usage_place.as_deref().unwrap_or(""),
        ],
    )
    .await?;
    let mut version = None;
    let mut draft = None;
    if cfg.delivery_mode == "mms_image" {
        let Some(tid) = cfg.mms_template_id else {
            return Err(ProcessError::rule(
                422,
                "TEMPLATE_REQUIRED",
                "바코드 이미지 방식은 템플릿을 골라야 해요",
            ));
        };
        let (v, d) = published(ctx, tid).await?;
        if has_product_image(&d.layout) && p.mms_image_key.is_none() {
            return Err(ProcessError::rule(
                422,
                "MMS_IMAGE_REQUIRED",
                "이 템플릿은 상품 이미지 칸이 있어요. MMS 합성용 업체 이미지를 먼저 올려 주세요",
            ));
        }
        version = Some(v);
        draft = Some(d);
    }
    let key = json!({
        "deliveryMode": cfg.delivery_mode,
        "mmsTemplateId": cfg.mms_template_id,
        "mmsTemplateVersion": version,
        "mmsDisplayName": cfg.mms_display_name,
        "mmsUsagePlace": cfg.mms_usage_place,
    });
    Ok((key, draft))
}

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DeliveryTest {
    /// 저장할 때 `testId`로 넘긴다
    pub test_id: Uuid,
    pub to_masked: String,
    /// 실제로 보낸 채널: alimtalk · sms · lms · mms
    pub channel: String,
    /// 보낸 본문 (알림톡·문자) — MMS는 함께 가는 문구
    pub text: String,
    /// 알림톡을 못 받을 때 대체 문자
    pub fallback_text: Option<String>,
    /// MMS 이미지 크기 (바이트)
    pub image_bytes: Option<usize>,
}

/// 설정으로 테스트 발송 (실제 쿠폰 도착 메시지 M-02-*와 같은 조립, 샘플 쿠폰번호)
pub async fn test_send(
    ctx: &Ctx,
    admin: &AdminUser,
    product_id: Uuid,
    phone: &str,
    cfg: DeliveryConfig,
) -> PResult<DeliveryTest> {
    admin.require(&[Role::Ops])?;
    let phone = domain::phone::Phone::parse(phone)
        .map_err(|_| ProcessError::rule(422, "INVALID_PHONE", "휴대폰 번호를 확인해 주세요"))?;
    let cfg = cfg.normalized();
    let p = product(ctx, product_id).await?;
    let (key, draft) = check(ctx, &p, &cfg).await?;

    let short_name = cfg.mms_display_name.clone().unwrap_or(p.name.clone());
    let place = cfg
        .mms_usage_place
        .clone()
        .unwrap_or(p.place_default.clone());
    let until = Utc::now().date_naive() + chrono::Days::new(p.valid_days.max(0) as u64);
    let code = mms_render::SAMPLE_CODE.to_string();
    let mut v: HashMap<&'static str, String> = HashMap::new();
    v.insert("service", ctx.settings.service_name.clone());
    v.insert("product", p.name.clone());
    v.insert("short_name", short_name.clone());
    v.insert("place", place.clone());
    v.insert("code", code.clone());
    v.insert("code_fmt", domain::code::format_coupon_code(&code));
    v.insert("until", until.format("%m.%d").to_string());
    v.insert("until_full", until.format("%Y.%m.%d").to_string());
    // 테스트 쿠폰은 없으니 링크는 상품 페이지로
    v.insert(
        "link",
        format!(
            "{}/products/{product_id}",
            ctx.settings.shop_base_url.trim_end_matches('/')
        ),
    );
    let template = match cfg.delivery_mode.as_str() {
        "mms_image" => "M-02-mms",
        "text_code" => "M-02-text",
        _ => "M-02-link",
    };
    let mut body = compose_sample(ctx, template, &v).await?;
    let mut image_bytes = None;
    if let (Body::Mms { image_id, .. }, Some(d)) = (&mut body, draft) {
        let t = d.template()?;
        let image = match p
            .mms_image_key
            .as_deref()
            .filter(|k| integrations::storage::is_stored_key(k))
        {
            Some(k) => ctx.ext.storage.get(k).await?,
            None => None,
        };
        let vars = mms_render::Vars {
            brand: p.brand.clone(),
            display_name: short_name,
            coupon_code: code,
            valid_until: until.format("%Y.%m.%d").to_string(),
            usage_place: place,
            service_name: ctx.settings.service_name.clone(),
        };
        let r = mms_templates::render(t, vars, image).await?;
        image_bytes = Some(r.jpg.len());
        *image_id = ctx.ext.messenger.upload_mms_image(&r.jpg).await?;
    }
    let (text, fallback_text) = match &body {
        Body::Sms { text } | Body::Lms { text, .. } | Body::Mms { text, .. } => {
            (text.clone(), None)
        }
        Body::Alimtalk { text, fallback, .. } => {
            (text.clone(), fallback.as_ref().map(|f| f.text.clone()))
        }
    };
    let channel = body.channel().to_string();
    let m = &ctx.ext.messenger;
    let rid = m.prepare().await?;
    m.send(
        &rid,
        &OutboundMessage {
            to: phone.as_str().to_string(),
            body,
        },
    )
    .await?;
    let test_id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO product_delivery_tests (id, product_id, config, admin_id, to_masked, channel) VALUES ($1, $2, $3, $4, $5, $6)",
    )
    .bind(test_id)
    .bind(product_id)
    .bind(&key)
    .bind(admin.id)
    .bind(phone.masked())
    .bind(&channel)
    .execute(&ctx.pool)
    .await?;
    audit(
        ctx,
        admin.id,
        "product.delivery_test_send",
        "product",
        &product_id.to_string(),
        json!({ "to": phone.masked(), "config": key, "channel": channel, "testId": test_id }),
    )
    .await?;
    Ok(DeliveryTest {
        test_id,
        to_masked: phone.masked(),
        channel,
        text,
        fallback_text,
        image_bytes,
    })
}

/// 발송 설정 저장 (BR-77). `test_id`는 이 설정으로 보낸 테스트 발송 기록
pub async fn save(
    ctx: &Ctx,
    admin: &AdminUser,
    product_id: Uuid,
    cfg: DeliveryConfig,
    test_id: Option<Uuid>,
) -> PResult<AdminProduct> {
    admin.require(&[Role::Ops])?;
    let cfg = cfg.normalized();
    let mut tx = ctx.pool.begin().await?;
    let p: ProductRow = sqlx::query_as(&format!("{PRODUCT_SQL} FOR UPDATE OF p"))
        .bind(product_id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| ProcessError::rule(404, "NOT_FOUND", "상품을 찾을 수 없어요"))?;
    let (key, _) = check(ctx, &p, &cfg).await?;
    let before = p.config();
    let changed = before != cfg;
    let tested = match test_id {
        Some(tid) => {
            let ok: Option<(i32,)> = sqlx::query_as(
                "SELECT 1 FROM product_delivery_tests
                 WHERE id = $1 AND product_id = $2 AND config = $3 AND created_at > now() - make_interval(hours => $4)",
            )
            .bind(tid)
            .bind(product_id)
            .bind(&key)
            .bind(TEST_VALID_HOURS as i32)
            .fetch_optional(&mut *tx)
            .await?;
            if ok.is_none() {
                return Err(ProcessError::rule(
                    422,
                    "DELIVERY_TEST_MISMATCH",
                    "이 설정으로 24시간 안에 보낸 테스트 발송이 아니에요. 지금 설정으로 다시 테스트해 주세요",
                ));
            }
            true
        }
        None => false,
    };
    if changed && !tested && p.status == "on_sale" {
        return Err(ProcessError::rule(
            422,
            "DELIVERY_TEST_REQUIRED",
            "판매 중 상품은 바꿀 설정으로 테스트 발송을 마쳐야 저장돼요",
        ));
    }
    if !changed && !tested {
        tx.rollback().await?;
        return admin_products::get(ctx, product_id).await;
    }
    sqlx::query(
        "UPDATE products SET delivery_mode = $2, mms_template_id = $3, mms_display_name = $4, mms_usage_place = $5,
                delivery_tested_at = CASE WHEN $6 THEN now() WHEN $7 THEN NULL ELSE delivery_tested_at END
         WHERE id = $1",
    )
    .bind(product_id)
    .bind(&cfg.delivery_mode)
    .bind(cfg.mms_template_id)
    .bind(&cfg.mms_display_name)
    .bind(&cfg.mms_usage_place)
    .bind(tested)
    .bind(changed)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    audit(
        ctx,
        admin.id,
        "product.delivery_update",
        "product",
        &product_id.to_string(),
        json!({ "before": before, "after": cfg, "testId": test_id }),
    )
    .await?;
    admin_products::get(ctx, product_id).await
}
