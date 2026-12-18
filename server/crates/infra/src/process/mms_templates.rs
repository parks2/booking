//! 바코드 이미지 생성기 (F-812, BR-25g) 운영 처리: 초안 저장(저장 시 검사) → 미리보기 → 테스트 발송 → 게시(스캔 확인 필수, 관리자만)
//! → 버전 목록·되돌리기. 게시본(`mms_image_template_versions`)은 append-only, 되돌리기는 이전 버전을 다시 게시.
//! 발송(worker)과 미리보기가 같은 렌더러(`mms_render`)를 쓴다.
use super::admin_auth::{audit, AdminUser, Role};
use super::{Ctx, PResult, ProcessError};
use base64::Engine;
use chrono::{DateTime, Utc};
use integrations::messaging::{Body, OutboundMessage};
use mms_render::{BarcodeFormat, Layout, RenderError, Template, Vars};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use uuid::Uuid;

/// 편집 중인 초안 (`mms_image_templates.draft_layout`에 그대로 저장)
#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Draft {
    /// image_top · brand_color · image_full
    pub preset: String,
    /// code128 · qr
    pub barcode_format: String,
    pub canvas_w: u32,
    pub canvas_h: u32,
    /// `{background, elements:[{type, x, y, w, h, …}]}` (mms_render 레이아웃)
    #[schema(value_type = Object)]
    pub layout: Value,
}

impl Draft {
    pub fn from_preset(preset: &str, barcode_format: &str) -> PResult<Self> {
        let layout = mms_render::preset_json(preset)
            .ok_or_else(|| ProcessError::rule(422, "UNKNOWN_PRESET", "없는 기본 틀이에요"))?;
        parse_format(barcode_format)?;
        Ok(Draft {
            preset: preset.into(),
            barcode_format: barcode_format.into(),
            canvas_w: 640,
            canvas_h: 960,
            layout,
        })
    }

    /// 저장된 값 → 초안. 레이아웃만 들어 있던 예전 형식(개발 시드)도 읽는다
    fn from_db(v: &Value) -> Self {
        serde_json::from_value(v.clone()).unwrap_or_else(|_| Draft {
            preset: "image_top".into(),
            barcode_format: "code128".into(),
            canvas_w: 640,
            canvas_h: 960,
            layout: v.clone(),
        })
    }

    /// 렌더러 템플릿 + 저장 시 검사 (BR-25g)
    pub fn template(&self) -> PResult<Template> {
        if !mms_render::PRESETS.contains(&self.preset.as_str()) {
            return Err(ProcessError::rule(
                422,
                "UNKNOWN_PRESET",
                "없는 기본 틀이에요",
            ));
        }
        if !(320..=1500).contains(&self.canvas_w) || !(320..=1500).contains(&self.canvas_h) {
            return Err(ProcessError::rule(
                422,
                "CANVAS_SIZE",
                "이미지 크기는 가로·세로 320~1500px이에요",
            ));
        }
        let t = Template {
            canvas_w: self.canvas_w,
            canvas_h: self.canvas_h,
            barcode_format: parse_format(&self.barcode_format)?,
            layout: Layout::from_json(&self.layout).map_err(render_rule)?,
        };
        mms_render::check(&t).map_err(render_rule)?;
        Ok(t)
    }
}

fn parse_format(s: &str) -> PResult<BarcodeFormat> {
    BarcodeFormat::parse(s)
        .ok_or_else(|| ProcessError::rule(422, "BARCODE_FORMAT", "바코드 형식은 code128·qr이에요"))
}

/// 렌더러 오류 → 422 (05-api §4 `BARCODE_TOO_SMALL`·`ELEMENT_OVERLAP` 등)
fn render_rule(e: RenderError) -> ProcessError {
    ProcessError::rule(422, e.code(), e.to_string())
}

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct TemplateSummary {
    pub id: Uuid,
    pub name: String,
    /// draft · published · archived
    pub status: String,
    pub published_version: Option<i32>,
    /// 이 템플릿을 쓰는 상품 수
    pub product_count: i64,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct TemplateDetail {
    pub id: Uuid,
    pub name: String,
    pub status: String,
    pub published_version: Option<i32>,
    pub draft: Draft,
    /// 초안이 게시본과 다른가 (게시 버튼 표시)
    pub draft_changed: bool,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct VersionInfo {
    pub version: i32,
    pub preset: String,
    pub barcode_format: String,
    pub published_at: DateTime<Utc>,
    pub published_by: String,
    pub current: bool,
}

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Preview {
    /// `data:image/jpeg;base64,…`
    pub image: String,
    pub bytes: usize,
    pub width: u32,
    pub height: u32,
    pub quality: u8,
    /// 미리보기에 쓴 쿠폰번호 (샘플)
    pub code: String,
}

pub async fn list(ctx: &Ctx) -> PResult<Vec<TemplateSummary>> {
    let rows: Vec<(Uuid, String, String, Option<i32>, i64, DateTime<Utc>)> = sqlx::query_as(
        "SELECT t.id, t.name, t.status, t.published_version,
                (SELECT count(*) FROM products p WHERE p.mms_template_id = t.id), t.updated_at
         FROM mms_image_templates t ORDER BY t.status = 'archived', t.updated_at DESC",
    )
    .fetch_all(&ctx.pool)
    .await?;
    Ok(rows
        .into_iter()
        .map(
            |(id, name, status, published_version, product_count, updated_at)| TemplateSummary {
                id,
                name,
                status,
                published_version,
                product_count,
                updated_at,
            },
        )
        .collect())
}

pub async fn get(ctx: &Ctx, id: Uuid) -> PResult<TemplateDetail> {
    let row: Option<(String, String, Option<i32>, Value, DateTime<Utc>, Option<Value>, Option<String>, Option<String>, Option<i32>, Option<i32>)> =
        sqlx::query_as(
            "SELECT t.name, t.status, t.published_version, t.draft_layout, t.updated_at,
                    v.layout, v.preset, v.barcode_format, v.canvas_w, v.canvas_h
             FROM mms_image_templates t
             LEFT JOIN mms_image_template_versions v ON v.template_id = t.id AND v.version = t.published_version
             WHERE t.id = $1",
        )
        .bind(id)
        .fetch_optional(&ctx.pool)
        .await?;
    let Some((name, status, published_version, draft, updated_at, pl, pp, pf, pw, ph)) = row else {
        return Err(not_found());
    };
    let draft = Draft::from_db(&draft);
    let draft_changed = match (pl, pp, pf, pw, ph) {
        (Some(l), Some(p), Some(f), Some(w), Some(h)) => {
            l != draft.layout
                || p != draft.preset
                || f != draft.barcode_format
                || w as u32 != draft.canvas_w
                || h as u32 != draft.canvas_h
        }
        _ => true,
    };
    Ok(TemplateDetail {
        id,
        name,
        status,
        published_version,
        draft,
        draft_changed,
        updated_at,
    })
}

fn not_found() -> ProcessError {
    ProcessError::rule(404, "NOT_FOUND", "템플릿을 찾을 수 없어요")
}

fn check_name(name: &str) -> PResult<String> {
    let n = name.trim();
    if n.is_empty() || n.chars().count() > 40 {
        return Err(ProcessError::rule(422, "NAME", "이름은 1~40자로 써 주세요"));
    }
    Ok(n.to_string())
}

pub async fn create(
    ctx: &Ctx,
    admin: &AdminUser,
    name: &str,
    preset: &str,
    barcode_format: &str,
) -> PResult<TemplateDetail> {
    admin.require(&[Role::Ops])?;
    let name = check_name(name)?;
    let draft = Draft::from_preset(preset, barcode_format)?;
    let id = Uuid::now_v7();
    let r = sqlx::query("INSERT INTO mms_image_templates (id, name, draft_layout, created_by) VALUES ($1, $2, $3, $4)")
        .bind(id)
        .bind(&name)
        .bind(serde_json::to_value(&draft).expect("draft json"))
        .bind(admin.id)
        .execute(&ctx.pool)
        .await;
    name_taken(r)?;
    audit(
        ctx,
        admin.id,
        "mms_template.create",
        "mms_template",
        &id.to_string(),
        json!({ "name": name, "preset": preset }),
    )
    .await?;
    get(ctx, id).await
}

fn name_taken(r: Result<sqlx::postgres::PgQueryResult, sqlx::Error>) -> PResult<u64> {
    match r {
        Err(sqlx::Error::Database(e)) if e.is_unique_violation() => Err(ProcessError::rule(
            409,
            "NAME_TAKEN",
            "같은 이름의 템플릿이 있어요",
        )),
        r => Ok(r?.rows_affected()),
    }
}

/// 고정 문구만 남긴다: `{brand}` 같은 값 넣기 자리는 공백으로 (금칙어 검사용)
fn strip_vars(v: &str) -> String {
    let mut out = String::new();
    let mut in_var = false;
    for c in v.chars() {
        match (in_var, c) {
            (false, '{') => in_var = true,
            (true, '}') => {
                in_var = false;
                out.push(' ');
            }
            (false, _) => out.push(c),
            (true, _) => {}
        }
    }
    out
}

/// 초안 저장. 저장할 때 검사한다 (바코드 크기·겹침·캔버스 밖 → 422)
pub async fn save_draft(
    ctx: &Ctx,
    admin: &AdminUser,
    id: Uuid,
    name: Option<&str>,
    draft: &Draft,
) -> PResult<TemplateDetail> {
    admin.require(&[Role::Ops])?;
    draft.template()?;
    let name = name.map(check_name).transpose()?;
    // 고정 문구는 금칙어 검사 ({brand} 같은 값 넣기 자리는 빼고)
    let fixed: Vec<String> = draft.layout["elements"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|e| e["type"] == "text")
        .filter_map(|e| e["value"].as_str())
        .map(strip_vars)
        .collect();
    let refs: Vec<&str> = fixed.iter().map(String::as_str).collect();
    super::banned_words::check_admin(ctx, &refs).await?;
    let n = name_taken(
        sqlx::query(
            "UPDATE mms_image_templates SET draft_layout = $2, name = COALESCE($3, name), updated_at = now()
             WHERE id = $1 AND status <> 'archived'",
        )
        .bind(id)
        .bind(serde_json::to_value(draft).expect("draft json"))
        .bind(&name)
        .execute(&ctx.pool)
        .await,
    )?;
    if n == 0 {
        return Err(not_found());
    }
    audit(
        ctx,
        admin.id,
        "mms_template.save_draft",
        "mms_template",
        &id.to_string(),
        json!({ "preset": draft.preset }),
    )
    .await?;
    get(ctx, id).await
}

/// 미리보기 값: 상품을 고르면 그 상품의 제휴 상품명·사용처·이미지, 아니면 샘플
async fn preview_inputs(ctx: &Ctx, product_id: Option<Uuid>) -> PResult<(Vars, Option<Vec<u8>>)> {
    let mut v = Vars {
        brand: "브랜드 이름".into(),
        display_name: "제휴 상품명 예시 (최대 40자)".into(),
        coupon_code: mms_render::SAMPLE_CODE.into(),
        valid_until: (Utc::now().date_naive() + chrono::Days::new(90))
            .format("%Y.%m.%d")
            .to_string(),
        usage_place: "사용처 문구 예시".into(),
        service_name: ctx.settings.service_name.clone(),
    };
    let Some(pid) = product_id else {
        return Ok((v, None));
    };
    let row: Option<(String, String, String, i32, Option<String>)> = sqlx::query_as(
        "SELECT p.brand, COALESCE(p.mms_display_name, p.name), COALESCE(p.mms_usage_place, m.name, p.brand), p.valid_days, p.mms_image_key
         FROM products p LEFT JOIN merchants m ON m.id = p.merchant_id WHERE p.id = $1",
    )
    .bind(pid)
    .fetch_optional(&ctx.pool)
    .await?;
    let Some((brand, display, place, days, key)) = row else {
        return Err(ProcessError::rule(
            404,
            "NOT_FOUND",
            "상품을 찾을 수 없어요",
        ));
    };
    v.brand = brand;
    v.display_name = display;
    v.usage_place = place;
    v.valid_until = (Utc::now().date_naive() + chrono::Days::new(days.max(0) as u64))
        .format("%Y.%m.%d")
        .to_string();
    let image = match key.filter(|k| integrations::storage::is_stored_key(k)) {
        Some(k) => ctx.ext.storage.get(&k).await?,
        None => None,
    };
    Ok((v, image))
}

pub(crate) async fn render(
    t: Template,
    vars: Vars,
    image: Option<Vec<u8>>,
) -> PResult<mms_render::Rendered> {
    tokio::task::spawn_blocking(move || mms_render::render(&t, &vars, image.as_deref()))
        .await
        .map_err(|e| ProcessError::Other(e.into()))?
        .map_err(render_rule)
}

fn to_preview(r: mms_render::Rendered, code: String) -> Preview {
    Preview {
        image: format!(
            "data:image/jpeg;base64,{}",
            base64::engine::general_purpose::STANDARD.encode(&r.jpg)
        ),
        bytes: r.jpg.len(),
        width: r.width,
        height: r.height,
        quality: r.quality,
        code,
    }
}

/// 미리보기: 저장된 초안 또는 화면에서 고친 초안(`draft`)으로 합성
pub async fn preview(
    ctx: &Ctx,
    admin: &AdminUser,
    id: Uuid,
    draft: Option<&Draft>,
    product_id: Option<Uuid>,
) -> PResult<Preview> {
    admin.require(&[Role::Ops, Role::Cs, Role::Viewer])?;
    let draft = match draft {
        Some(d) => d.clone(),
        None => get(ctx, id).await?.draft,
    };
    let t = draft.template()?;
    let (vars, image) = preview_inputs(ctx, product_id).await?;
    let code = vars.coupon_code.clone();
    Ok(to_preview(render(t, vars, image).await?, code))
}

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct TestSent {
    pub to_masked: String,
    pub bytes: usize,
}

/// 테스트 발송: 저장된 초안을 샘플 쿠폰번호로 합성해 운영자 번호로 MMS (BR-25g 게시 전 확인)
pub async fn test_send(
    ctx: &Ctx,
    admin: &AdminUser,
    id: Uuid,
    phone: &str,
    product_id: Option<Uuid>,
) -> PResult<TestSent> {
    admin.require(&[Role::Ops])?;
    let phone = domain::phone::Phone::parse(phone)
        .map_err(|_| ProcessError::rule(422, "INVALID_PHONE", "휴대폰 번호를 확인해 주세요"))?;
    let t = get(ctx, id).await?.draft.template()?;
    let (vars, image) = preview_inputs(ctx, product_id).await?;
    let r = render(t, vars, image).await?;
    let m = &ctx.ext.messenger;
    let image_id = m.upload_mms_image(&r.jpg).await?;
    let rid = m.prepare().await?;
    m.send(
        &rid,
        &OutboundMessage {
            to: phone.as_str().to_string(),
            body: Body::Mms {
                subject: format!("[{}] 테스트", ctx.settings.service_name),
                text: format!(
                    "[{}] 바코드 이미지 테스트 발송입니다. 매장 스캐너로 읽어 보세요.",
                    ctx.settings.service_name
                ),
                image_id,
            },
        },
    )
    .await?;
    audit(
        ctx,
        admin.id,
        "mms_template.test_send",
        "mms_template",
        &id.to_string(),
        json!({ "to": phone.masked() }),
    )
    .await?;
    Ok(TestSent {
        to_masked: phone.masked(),
        bytes: r.jpg.len(),
    })
}

/// 게시: 관리자만, 미리보기·테스트 발송·스캔 확인을 마쳤다는 체크가 있어야 한다 (BR-25g)
pub async fn publish(
    ctx: &Ctx,
    admin: &AdminUser,
    id: Uuid,
    scan_checked: bool,
) -> PResult<TemplateDetail> {
    admin.require(&[])?;
    if !scan_checked {
        return Err(ProcessError::rule(
            422,
            "SCAN_NOT_CHECKED",
            "미리보기·테스트 발송으로 바코드가 읽히는지 확인한 뒤 게시해 주세요",
        ));
    }
    let d = get(ctx, id).await?;
    if d.status == "archived" {
        return Err(not_found());
    }
    d.draft.template()?;
    let mut tx = ctx.pool.begin().await?;
    sqlx::query("SELECT 1 FROM mms_image_templates WHERE id = $1 FOR UPDATE")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    let (version,): (i32,) = sqlx::query_as("SELECT COALESCE(max(version), 0) + 1 FROM mms_image_template_versions WHERE template_id = $1")
        .bind(id)
        .fetch_one(&mut *tx)
        .await?;
    sqlx::query(
        "INSERT INTO mms_image_template_versions (template_id, version, preset, canvas_w, canvas_h, barcode_format, layout, preview_checked_by, published_by)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $8)",
    )
    .bind(id)
    .bind(version)
    .bind(&d.draft.preset)
    .bind(d.draft.canvas_w as i32)
    .bind(d.draft.canvas_h as i32)
    .bind(&d.draft.barcode_format)
    .bind(&d.draft.layout)
    .bind(admin.id)
    .execute(&mut *tx)
    .await?;
    sqlx::query("UPDATE mms_image_templates SET status = 'published', published_version = $2, updated_at = now() WHERE id = $1")
        .bind(id)
        .bind(version)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    audit(
        ctx,
        admin.id,
        "mms_template.publish",
        "mms_template",
        &id.to_string(),
        json!({ "version": version }),
    )
    .await?;
    get(ctx, id).await
}

pub async fn versions(ctx: &Ctx, id: Uuid) -> PResult<Vec<VersionInfo>> {
    let rows: Vec<(i32, String, String, DateTime<Utc>, Option<String>, bool)> = sqlx::query_as(
        "SELECT v.version, v.preset, v.barcode_format, v.published_at, a.email::text, v.version = t.published_version
         FROM mms_image_template_versions v JOIN mms_image_templates t ON t.id = v.template_id
         LEFT JOIN admin_users a ON a.id = v.published_by
         WHERE v.template_id = $1 ORDER BY v.version DESC",
    )
    .bind(id)
    .fetch_all(&ctx.pool)
    .await?;
    Ok(rows
        .into_iter()
        .map(
            |(version, preset, barcode_format, published_at, by, current)| VersionInfo {
                version,
                preset,
                barcode_format,
                published_at,
                published_by: by.unwrap_or_else(|| "(개발 시드)".into()),
                current,
            },
        )
        .collect())
}

/// 되돌리기: 이전 게시본을 다시 게시 (게시본은 고치지 않는다). 초안도 그 버전으로 맞춘다
pub async fn republish(
    ctx: &Ctx,
    admin: &AdminUser,
    id: Uuid,
    version: i32,
) -> PResult<TemplateDetail> {
    admin.require(&[])?;
    let row: Option<(String, String, i32, i32, Value)> = sqlx::query_as(
        "SELECT preset, barcode_format, canvas_w, canvas_h, layout FROM mms_image_template_versions WHERE template_id = $1 AND version = $2",
    )
    .bind(id)
    .bind(version)
    .fetch_optional(&ctx.pool)
    .await?;
    let Some((preset, barcode_format, w, h, layout)) = row else {
        return Err(ProcessError::rule(404, "NOT_FOUND", "그 버전이 없어요"));
    };
    let draft = Draft {
        preset,
        barcode_format,
        canvas_w: w as u32,
        canvas_h: h as u32,
        layout,
    };
    sqlx::query("UPDATE mms_image_templates SET status = 'published', published_version = $2, draft_layout = $3, updated_at = now() WHERE id = $1")
        .bind(id)
        .bind(version)
        .bind(serde_json::to_value(&draft).expect("draft json"))
        .execute(&ctx.pool)
        .await?;
    audit(
        ctx,
        admin.id,
        "mms_template.republish",
        "mms_template",
        &id.to_string(),
        json!({ "version": version }),
    )
    .await?;
    get(ctx, id).await
}

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ProductMmsPreview {
    pub preview: Preview,
    pub template_id: Uuid,
    pub template_version: i32,
    /// 이미지를 못 보낼 때 대체 문자 (BR-25 SMS 쿠폰번호 단문)
    pub sms_text: String,
    pub sms_bytes: usize,
}

/// 상품 발송 설정 미리보기: 상품(없으면 벤더 기본)의 **게시본** + 상품 값 + 샘플 바코드 (05-api §4 `mms-preview`)
pub async fn product_preview(
    ctx: &Ctx,
    admin: &AdminUser,
    product_id: Uuid,
) -> PResult<ProductMmsPreview> {
    admin.require(&[Role::Ops, Role::Cs, Role::Viewer])?;
    let row: Option<(Uuid, i32, String, i32, i32, String, Value)> = sqlx::query_as(
        "SELECT t.id, v.version, v.barcode_format, v.canvas_w, v.canvas_h, v.preset, v.layout
         FROM products p LEFT JOIN vendors vd ON vd.id = p.vendor_id
         JOIN mms_image_templates t ON t.id = COALESCE(p.mms_template_id, vd.default_mms_template_id)
         JOIN mms_image_template_versions v ON v.template_id = t.id AND v.version = t.published_version
         WHERE p.id = $1",
    )
    .bind(product_id)
    .fetch_optional(&ctx.pool)
    .await?;
    let Some((tid, version, fmt, w, h, preset, layout)) = row else {
        return Err(ProcessError::rule(
            422,
            "NO_PUBLISHED_TEMPLATE",
            "이 상품에 게시된 바코드 템플릿이 없어요",
        ));
    };
    let t = Draft {
        preset,
        barcode_format: fmt,
        canvas_w: w as u32,
        canvas_h: h as u32,
        layout,
    }
    .template()?;
    let (vars, image) = preview_inputs(ctx, Some(product_id)).await?;
    let (fallback,): (String,) =
        sqlx::query_as("SELECT fallback_body FROM message_templates WHERE code = 'M-02-mms'")
            .fetch_one(&ctx.pool)
            .await?;
    let mut sv: HashMap<&str, String> = HashMap::new();
    sv.insert("service", vars.service_name.clone());
    sv.insert("short_name", vars.display_name.clone());
    sv.insert("code", vars.coupon_code.clone());
    sv.insert("until", vars.valid_until.get(5..).unwrap_or("").to_string());
    let sms_text = domain::template::fit_sms(&fallback, &sv, "short_name");
    let code = vars.coupon_code.clone();
    Ok(ProductMmsPreview {
        preview: to_preview(render(t, vars, image).await?, code),
        template_id: tid,
        template_version: version,
        sms_bytes: domain::template::sms_bytes(&sms_text),
        sms_text,
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn strip_vars_keeps_fixed_text() {
        assert_eq!(
            super::strip_vars("{brand} 특가 {valid_until}까지"),
            "  특가  까지"
        );
    }
}
