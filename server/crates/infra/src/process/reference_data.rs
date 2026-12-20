//! 운영 기준 데이터: 메시지 템플릿·약관. 운영 DB에는 개발 시드(`seeds/dev.sql`)가 들어가지 않으므로
//! 운영 어드민에서 등록한다. 템플릿은 코드가 쓰는 목록(카탈로그)과 쓸 수 있는 변수가 정해져 있고,
//! 바꿀 때마다 법무 승인 기록과 함께 이전 문구를 남긴다(`message_template_versions`).
//! 약관 원문은 객체 저장소에 올리고 sha256을 남긴다(동의 당시 원문 증빙, R-25).
use super::admin_auth::{audit, AdminUser, Role};
use super::{Ctx, PResult, ProcessError};
use chrono::{DateTime, Utc};
use domain::template::{missing_var, render, sms_bytes, SMS_MAX_BYTES};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use uuid::Uuid;

const EDITORS: &[Role] = &[Role::Ops];
const READERS: &[Role] = &[Role::Ops, Role::Cs, Role::Viewer, Role::Finance];

const COUPON: &[&str] = &[
    "service",
    "sender",
    "card",
    "product",
    "short_name",
    "code",
    "code_fmt",
    "until",
    "until_full",
    "d_day",
    "place",
    "link",
    "order_no",
    "count",
];
const ORDER: &[&str] = &["service", "product", "count", "sender", "card", "order_no"];
const EXPIRY_BUYER: &[&str] = &[
    "service",
    "product",
    "unused",
    "until_full",
    "order_no",
    "count",
];
const REFUND: &[&str] = &[
    "service", "product", "amount", "bank", "account", "reason", "order_no", "link", "sender",
];
const BOOKING: &[&str] = &[
    "service",
    "booking_no",
    "item",
    "option",
    "period",
    "product",
    "amount",
    "order_no",
];
const PARTNER: &[&str] = &["service", "title", "text", "merchant"];

pub struct CatalogEntry {
    pub code: &'static str,
    pub name: &'static str,
    pub recipient: &'static str,
    pub vars: &'static [&'static str],
    /// 08~21시에만 보내는 템플릿 (만료 통지, R-25)
    pub quiet_hours: bool,
}

const fn e(
    code: &'static str,
    name: &'static str,
    recipient: &'static str,
    vars: &'static [&'static str],
) -> CatalogEntry {
    CatalogEntry {
        code,
        name,
        recipient,
        vars,
        quiet_hours: false,
    }
}

const fn q(
    code: &'static str,
    name: &'static str,
    recipient: &'static str,
    vars: &'static [&'static str],
) -> CatalogEntry {
    CatalogEntry {
        code,
        name,
        recipient,
        vars,
        quiet_hours: true,
    }
}

/// 코드가 보내는 모든 템플릿. 여기 없는 코드는 등록할 수 없고, 여기 있는데 등록 안 된 것은 「운영 점검」에 뜬다
pub const CATALOG: &[CatalogEntry] = &[
    e("M-01-link", "선물 쿠폰 도착 (링크)", "받는 분", COUPON),
    e(
        "M-01-mms",
        "선물 쿠폰 도착 (바코드 이미지)",
        "받는 분",
        COUPON,
    ),
    e(
        "M-01-text",
        "선물 쿠폰 도착 (문자 쿠폰번호)",
        "받는 분",
        COUPON,
    ),
    e("M-02-link", "구매 쿠폰 도착 (링크)", "구매자", COUPON),
    e(
        "M-02-mms",
        "구매 쿠폰 도착 (바코드 이미지)",
        "구매자",
        COUPON,
    ),
    e(
        "M-02-text",
        "구매 쿠폰 도착 (문자 쿠폰번호)",
        "구매자",
        COUPON,
    ),
    e("M-03", "선물 발송 완료", "구매자", ORDER),
    q("M-04", "만료 30일 전", "받는 분", COUPON),
    q("M-05", "만료 7일 전", "받는 분", COUPON),
    q("M-06", "만료 1일 전", "받는 분", COUPON),
    q(
        "M-04-b",
        "만료 30일 전 (선물한 구매자)",
        "구매자",
        EXPIRY_BUYER,
    ),
    q(
        "M-05-b",
        "만료 7일 전 (선물한 구매자)",
        "구매자",
        EXPIRY_BUYER,
    ),
    q(
        "M-06-b",
        "만료 1일 전 (선물한 구매자)",
        "구매자",
        EXPIRY_BUYER,
    ),
    e("M-08", "취소·환불 완료", "구매자", REFUND),
    e("M-08-account", "환불 계좌 다시 입력", "구매자", REFUND),
    e("M-08-bank", "계좌 환불 지급 완료", "구매자", REFUND),
    e("M-08-merchant", "사용처 사정 전액 환불", "구매자", REFUND),
    e("M-08-reject", "환불 신청 거절", "구매자", REFUND),
    e(
        "M-11-merchant",
        "선물 취소 (사용처 사정)",
        "받는 분",
        REFUND,
    ),
    e("M-12", "예약 확정", "구매자", BOOKING),
    e("M-13", "예약 실패·전액 환불", "구매자", BOOKING),
    e("M-14", "예약 취소 완료", "구매자", BOOKING),
    e("M-16", "공급사 사정 예약 취소", "구매자", BOOKING),
    e("M-17", "가맹점: 새 예약 승인 요청", "가맹점", PARTNER),
    e("M-18", "가맹점: 새 예약", "가맹점", PARTNER),
    e("M-19", "가맹점: 예약 취소", "가맹점", PARTNER),
    e("M-20", "가맹점: 내일 체크인 요약", "가맹점", PARTNER),
    e("M-21", "가맹점: 승인 마감 임박", "가맹점", PARTNER),
    e("M-22", "가맹점: 운영팀 안내", "가맹점", PARTNER),
];

pub fn catalog(code: &str) -> Option<&'static CatalogEntry> {
    CATALOG.iter().find(|c| c.code == code)
}

/// 미리보기용 예시 값
fn sample(var: &str) -> &'static str {
    match var {
        "service" => "여기선물",
        "sender" => "김민지",
        "card" => "생일 축하해!",
        "product" => "속초 서핑 1회 체험권",
        "short_name" => "서핑 체험권",
        "code" => "123456789012",
        "code_fmt" => "1234-5678-9012",
        "until" => "03.16",
        "until_full" => "2027.03.16",
        "d_day" => "7일 남음",
        "place" => "속초 서핑 스쿨",
        "link" => "https://example.com/g/abcdef",
        "order_no" => "O2612200001",
        "count" => "2",
        "unused" => "1",
        "amount" => "13,050원",
        "bank" => "국민은행",
        "account" => "1234****9012",
        "reason" => "이미 사용된 쿠폰이에요",
        "booking_no" => "B261220000001",
        "item" => "속초 파도소리 스테이",
        "option" => "오션 디럭스 더블",
        "period" => "12.26(토)~12.27(일)",
        "title" => "새 예약 승인 요청",
        "text" => "오션 디럭스 더블 12.26(토)~12.27(일) 김*지님 · 30분 안에 승인해 주세요",
        "merchant" => "속초 파도소리 스테이",
        _ => "",
    }
}

fn sample_vars(entry: &CatalogEntry) -> HashMap<&'static str, String> {
    entry
        .vars
        .iter()
        .map(|v| (*v, sample(v).to_string()))
        .collect()
}

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MessageTemplate {
    pub code: String,
    pub name: String,
    pub recipient: String,
    /// 쓸 수 있는 변수 (`{이름}`)
    pub vars: Vec<String>,
    pub quiet_hours: bool,
    /// 아직 등록 안 됨 → 이 템플릿을 쓰는 발송이 실패한다
    pub missing: bool,
    pub channel: Option<String>,
    pub kakao_template_id: Option<String>,
    pub body: Option<String>,
    pub fallback_body: Option<String>,
    pub version: Option<i32>,
    pub active: Option<bool>,
    pub approved_by_legal_at: Option<DateTime<Utc>>,
}

#[derive(sqlx::FromRow)]
struct TemplateRow {
    code: String,
    channel: String,
    kakao_template_id: Option<String>,
    body: String,
    fallback_body: String,
    version: i32,
    active: bool,
    approved_by_legal_at: DateTime<Utc>,
}

fn view(entry: &CatalogEntry, row: Option<TemplateRow>) -> MessageTemplate {
    MessageTemplate {
        code: entry.code.into(),
        name: entry.name.into(),
        recipient: entry.recipient.into(),
        vars: entry.vars.iter().map(|v| v.to_string()).collect(),
        quiet_hours: entry.quiet_hours,
        missing: row.is_none(),
        channel: row.as_ref().map(|r| r.channel.clone()),
        kakao_template_id: row.as_ref().and_then(|r| r.kakao_template_id.clone()),
        body: row.as_ref().map(|r| r.body.clone()),
        fallback_body: row.as_ref().map(|r| r.fallback_body.clone()),
        version: row.as_ref().map(|r| r.version),
        active: row.as_ref().map(|r| r.active),
        approved_by_legal_at: row.map(|r| r.approved_by_legal_at),
    }
}

const SELECT: &str = "SELECT code, channel, kakao_template_id, body, fallback_body, version, active, approved_by_legal_at FROM message_templates";

pub async fn list_templates(ctx: &Ctx, admin: &AdminUser) -> PResult<Vec<MessageTemplate>> {
    admin.require(READERS)?;
    let rows: Vec<TemplateRow> = sqlx::query_as(SELECT).fetch_all(&ctx.pool).await?;
    let mut by_code: HashMap<String, TemplateRow> =
        rows.into_iter().map(|r| (r.code.clone(), r)).collect();
    Ok(CATALOG
        .iter()
        .map(|c| view(c, by_code.remove(c.code)))
        .collect())
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MessageTemplateVersion {
    pub version: i32,
    pub channel: String,
    pub kakao_template_id: Option<String>,
    pub body: String,
    pub fallback_body: String,
    pub active: bool,
    pub legal_note: String,
    pub changed_by: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MessageTemplateDetail {
    #[serde(flatten)]
    pub template: MessageTemplate,
    /// 바꾼 기록 (최근부터)
    pub versions: Vec<MessageTemplateVersion>,
}

fn unknown_template() -> ProcessError {
    ProcessError::rule(404, "NOT_FOUND", "코드가 보내지 않는 템플릿이에요")
}

pub async fn template_detail(
    ctx: &Ctx,
    admin: &AdminUser,
    code: &str,
) -> PResult<MessageTemplateDetail> {
    admin.require(READERS)?;
    let entry = catalog(code).ok_or_else(unknown_template)?;
    let row: Option<TemplateRow> = sqlx::query_as(&format!("{SELECT} WHERE code = $1"))
        .bind(code)
        .fetch_optional(&ctx.pool)
        .await?;
    let versions: Vec<MessageTemplateVersion> = sqlx::query_as(
        "SELECT v.version, v.channel, v.kakao_template_id, v.body, v.fallback_body, v.active, v.legal_note,
                a.email::text AS changed_by, v.created_at
         FROM message_template_versions v JOIN admin_users a ON a.id = v.changed_by
         WHERE v.code = $1 ORDER BY v.version DESC",
    )
    .bind(code)
    .fetch_all(&ctx.pool)
    .await?;
    Ok(MessageTemplateDetail {
        template: view(entry, row),
        versions,
    })
}

#[derive(Debug, Clone, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MessageTemplateInput {
    /// alimtalk · sms · mms
    pub channel: String,
    /// 알림톡이면 카카오 검수를 통과한 템플릿 ID
    pub kakao_template_id: Option<String>,
    pub body: String,
    /// 알림톡 실패 때 보낼 문자, MMS면 이미지 실패 때 단문 (없으면 빈 값)
    #[serde(default)]
    pub fallback_body: String,
    #[serde(default = "yes")]
    pub active: bool,
    /// 법무 승인 기록 (2~200자, 예: "법무팀 홍길동 2027-01-05 검토 #12")
    #[serde(default)]
    pub legal_note: String,
}

fn yes() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MessageTemplatePreview {
    /// 예시 값으로 채운 본문
    pub text: String,
    pub fallback: String,
    /// 본문 바이트 (EUC-KR 기준)
    pub bytes: usize,
    /// 문자로 보낼 때 sms(90바이트 이하) · lms
    pub sms_kind: String,
    pub fallback_bytes: usize,
}

fn invalid(code: &'static str, msg: impl Into<String>) -> ProcessError {
    ProcessError::rule(422, code, msg)
}

/// 검사 + 예시 값 미리보기. 쓸 수 없는 변수·빈 본문·알림톡 ID 없음·MMS 단문 없음은 422
pub fn check(
    entry: &CatalogEntry,
    input: &MessageTemplateInput,
) -> PResult<MessageTemplatePreview> {
    if !matches!(input.channel.as_str(), "alimtalk" | "sms" | "mms") {
        return Err(invalid(
            "INVALID_CHANNEL",
            "채널은 알림톡·문자·MMS 중 하나예요",
        ));
    }
    let body = input.body.trim();
    if body.is_empty() || body.chars().count() > 1000 {
        return Err(invalid("INVALID_BODY", "본문은 1~1000자로 적어 주세요"));
    }
    if input.fallback_body.chars().count() > 1000 {
        return Err(invalid("INVALID_BODY", "대체 문자는 1000자까지예요"));
    }
    if input.channel == "alimtalk"
        && input
            .kakao_template_id
            .as_deref()
            .is_none_or(|s| s.trim().is_empty())
    {
        return Err(invalid(
            "KAKAO_TEMPLATE_REQUIRED",
            "알림톡은 카카오 검수를 통과한 템플릿 ID가 필요해요",
        ));
    }
    if input.channel == "mms" && input.fallback_body.trim().is_empty() {
        return Err(invalid(
            "FALLBACK_REQUIRED",
            "MMS는 이미지를 못 만들 때 보낼 단문(쿠폰번호)이 필요해요",
        ));
    }
    let vars = sample_vars(entry);
    let text = render(body, &vars);
    let fallback = render(input.fallback_body.trim(), &vars);
    if let Some(v) = missing_var(&text).or_else(|| missing_var(&fallback)) {
        return Err(invalid(
            "UNKNOWN_VAR",
            format!(
                "이 템플릿에서 쓸 수 없는 변수예요: {{{v}}}. 쓸 수 있는 변수: {}",
                entry
                    .vars
                    .iter()
                    .map(|v| format!("{{{v}}}"))
                    .collect::<Vec<_>>()
                    .join(" ")
            ),
        ));
    }
    let bytes = sms_bytes(&text);
    Ok(MessageTemplatePreview {
        sms_kind: if bytes <= SMS_MAX_BYTES { "sms" } else { "lms" }.into(),
        bytes,
        fallback_bytes: sms_bytes(&fallback),
        text,
        fallback,
    })
}

pub fn preview(
    admin: &AdminUser,
    code: &str,
    input: &MessageTemplateInput,
) -> PResult<MessageTemplatePreview> {
    admin.require(READERS)?;
    check(catalog(code).ok_or_else(unknown_template)?, input)
}

/// 저장: 법무 승인 기록이 있어야 한다. 새 판(version + 1)으로 바꾸고 이전 문구는 기록에 남는다
pub async fn save_template(
    ctx: &Ctx,
    admin: &AdminUser,
    code: &str,
    input: &MessageTemplateInput,
) -> PResult<MessageTemplateDetail> {
    admin.require(EDITORS)?;
    let entry = catalog(code).ok_or_else(unknown_template)?;
    check(entry, input)?;
    let note = input.legal_note.trim();
    if !(2..=200).contains(&note.chars().count()) {
        return Err(invalid(
            "LEGAL_NOTE_REQUIRED",
            "법무 승인 기록을 2~200자로 적어 주세요 (예: 법무팀 검토 일자·문서 번호)",
        ));
    }
    let kakao = input
        .kakao_template_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty() && input.channel == "alimtalk");
    let mut tx = ctx.pool.begin().await?;
    let (version,): (i32,) = sqlx::query_as(
        "INSERT INTO message_templates (code, version, channel, kakao_template_id, body, fallback_body, quiet_hours, approved_by_legal_at, active)
         VALUES ($1, 1, $2, $3, $4, $5, $6, now(), $7)
         ON CONFLICT (code) DO UPDATE SET version = message_templates.version + 1, channel = $2, kakao_template_id = $3,
            body = $4, fallback_body = $5, quiet_hours = $6, approved_by_legal_at = now(), active = $7
         RETURNING version",
    )
    .bind(code)
    .bind(&input.channel)
    .bind(kakao)
    .bind(input.body.trim())
    .bind(input.fallback_body.trim())
    .bind(entry.quiet_hours)
    .bind(input.active)
    .fetch_one(&mut *tx)
    .await?;
    sqlx::query(
        "INSERT INTO message_template_versions (code, version, channel, kakao_template_id, body, fallback_body, active, legal_note, changed_by)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
    )
    .bind(code)
    .bind(version)
    .bind(&input.channel)
    .bind(kakao)
    .bind(input.body.trim())
    .bind(input.fallback_body.trim())
    .bind(input.active)
    .bind(note)
    .bind(admin.id)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    audit(
        ctx,
        admin.id,
        "message_template.save",
        "message_template",
        code,
        serde_json::json!({ "version": version, "channel": input.channel, "legalNote": note }),
    )
    .await?;
    template_detail(ctx, admin, code).await
}

// ---------------------------------------------------------------------
// 약관
// ---------------------------------------------------------------------

pub const TERM_KINDS: [&str; 8] = [
    "service",
    "privacy",
    "privacy_recipient_refund",
    "refund",
    "minor_notice",
    "marketing",
    "travel_terms",
    "privacy_third_party",
];

/// 화면이 동의를 받는 약관 (없으면 주문·환불을 받을 수 없다)
pub const REQUIRED_TERM_KINDS: [&str; 5] = [
    "service",
    "privacy",
    "refund",
    "privacy_recipient_refund",
    "travel_terms",
];

#[derive(Debug, Clone, Serialize, sqlx::FromRow, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct TermView {
    pub id: Uuid,
    pub kind: String,
    pub version: String,
    pub required: bool,
    pub body_url: String,
    pub body_sha256: String,
    pub effective_at: DateTime<Utc>,
    /// 지금 고객에게 보이는 판
    pub current: bool,
    pub created_by: Option<String>,
}

pub async fn list_terms(ctx: &Ctx, admin: &AdminUser) -> PResult<Vec<TermView>> {
    admin.require(READERS)?;
    Ok(sqlx::query_as(
        "SELECT t.id, t.kind, t.version, t.required, t.body_url, t.body_sha256, t.effective_at,
                t.id = (SELECT x.id FROM terms x WHERE x.kind = t.kind AND x.effective_at <= now() ORDER BY x.effective_at DESC LIMIT 1) AS current,
                a.email::text AS created_by
         FROM terms t LEFT JOIN admin_users a ON a.id = t.created_by
         ORDER BY t.kind, t.effective_at DESC",
    )
    .fetch_all(&ctx.pool)
    .await?)
}

#[derive(Debug, Clone, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct NewTerm {
    pub kind: String,
    /// 판 이름 (영문 소문자·숫자·`.-`, 예: 2027.01)
    pub version: String,
    pub required: bool,
    /// 시행 시각 (지금 이후면 그때부터 고객에게 보임)
    pub effective_at: DateTime<Utc>,
    /// 약관 원문 HTML (법률 검토를 마친 최종본)
    pub body_html: String,
}

pub async fn create_term(ctx: &Ctx, admin: &AdminUser, input: &NewTerm) -> PResult<TermView> {
    admin.require(EDITORS)?;
    if !TERM_KINDS.contains(&input.kind.as_str()) {
        return Err(invalid("INVALID_KIND", "약관 종류를 골라 주세요"));
    }
    let version = input.version.trim();
    if version.is_empty()
        || version.len() > 20
        || !version
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'.' || b == b'-')
    {
        return Err(invalid(
            "INVALID_VERSION",
            "판 이름은 영문 소문자·숫자·점·하이픈 20자까지예요 (예: 2027.01)",
        ));
    }
    let body = input.body_html.trim();
    if body.chars().count() < 20 || body.len() > 500_000 {
        return Err(invalid("INVALID_BODY", "약관 원문이 너무 짧거나 길어요"));
    }
    if input.effective_at < Utc::now() - chrono::Duration::minutes(10) {
        return Err(invalid(
            "INVALID_EFFECTIVE_AT",
            "시행 시각은 지금 이후로 정해 주세요 (지난 시각으로 바꾸면 이미 받은 동의와 어긋나요)",
        ));
    }
    let (exists,): (bool,) =
        sqlx::query_as("SELECT EXISTS (SELECT 1 FROM terms WHERE kind = $1 AND version = $2)")
            .bind(&input.kind)
            .bind(version)
            .fetch_one(&ctx.pool)
            .await?;
    if exists {
        return Err(ProcessError::rule(
            409,
            "VERSION_EXISTS",
            "같은 판이 이미 있어요. 약관은 고치지 않고 새 판으로 올려요",
        ));
    }
    let doc = format!(
        "<!doctype html><html lang=\"ko\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width,initial-scale=1\"></head><body>{body}</body></html>"
    );
    let sha = hex::encode(Sha256::digest(doc.as_bytes()));
    let key = format!(
        "terms/{}/{}-{}.html",
        input.kind.replace('_', "-"),
        version,
        &sha[..12]
    );
    ctx.ext
        .storage
        .put(&key, doc.into_bytes(), "text/html; charset=utf-8")
        .await?;
    let id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO terms (id, kind, version, required, body_url, body_sha256, effective_at, created_by)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
    )
    .bind(id)
    .bind(&input.kind)
    .bind(version)
    .bind(input.required)
    .bind(ctx.ext.storage.public_url(&key))
    .bind(&sha)
    .bind(input.effective_at)
    .bind(admin.id)
    .execute(&ctx.pool)
    .await?;
    audit(
        ctx,
        admin.id,
        "terms.create",
        "terms",
        &id.to_string(),
        serde_json::json!({ "kind": input.kind, "version": version, "sha256": sha, "effectiveAt": input.effective_at }),
    )
    .await?;
    list_terms(ctx, admin)
        .await?
        .into_iter()
        .find(|t| t.id == id)
        .ok_or_else(|| ProcessError::Other(anyhow::anyhow!("방금 넣은 약관이 없음")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(channel: &str, body: &str, fallback: &str) -> MessageTemplateInput {
        MessageTemplateInput {
            channel: channel.into(),
            kakao_template_id: None,
            body: body.into(),
            fallback_body: fallback.into(),
            active: true,
            legal_note: String::new(),
        }
    }

    #[test]
    fn template_checks() {
        let m12 = catalog("M-12").unwrap();
        let p = check(
            m12,
            &input("sms", "[{service}] {item} 예약 확정 {booking_no}", ""),
        )
        .unwrap();
        assert!(p.text.contains("속초 파도소리 스테이"));
        assert_eq!(p.sms_kind, "sms");
        let e = check(m12, &input("sms", "{code_fmt} 쿠폰", "")).unwrap_err();
        assert!(
            e.to_string().contains("{code_fmt}"),
            "예약 템플릿에 쿠폰번호 변수 없음"
        );
        assert!(
            check(m12, &input("alimtalk", "{item}", "")).is_err(),
            "알림톡 ID 필요"
        );
        let m01 = catalog("M-01-mms").unwrap();
        assert!(
            check(m01, &input("mms", "{code_fmt}", "")).is_err(),
            "MMS 단문 필요"
        );
        assert!(check(m01, &input("mms", "{code_fmt}", "{code_fmt}")).is_ok());
        assert!(catalog("M-99").is_none());
    }
}
