//! 받는 분 쿠폰 페이지 `/g/{token}` (05-api §2.4)와 연장(BR-41, outbox `vendor.extend`), 만료 배치(BR-51)
//! 링크 토큰은 저장하지 않는다: HMAC 검증 + `token_version` 비교 (R-02, BR-24)
use super::{Ctx, PResult, ProcessError};
use crate::outbox;
use chrono::{DateTime, NaiveDate, Utc};
use domain::outbox::Topic;
use serde::Serialize;
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CouponAction {
    /// extend · withdraw · refund …
    #[serde(rename = "type")]
    pub action: &'static str,
    pub enabled: bool,
    pub disabled_reason: Option<String>,
}

/// 매장 스캐너용 바코드. 화면에서 그린다 (05-api §2.4). 형식: 바코드 MMS 쿠폰은 문자 이미지와 같게 템플릿 게시본,
/// 그 밖은 벤더 설정(`vendors.barcode_format`, O-13), 직접 발행은 CODE128
#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
pub struct Barcode {
    /// CODE128 · QR
    pub format: &'static str,
    pub value: String,
}

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CouponPage {
    pub coupon_id: Uuid,
    pub status: String,
    pub product_name: String,
    pub brand: String,
    pub usage_place: String,
    pub usage_guide: String,
    /// 사용할 수 있을 때만 (active)
    pub code: Option<String>,
    pub code_formatted: Option<String>,
    /// `code`와 같이 사용할 수 있을 때만
    pub barcode: Option<Barcode>,
    pub valid_until: NaiveDate,
    pub delivery_mode: String,
    pub sender_name: Option<String>,
    pub card_message: Option<String>,
    pub extension_pending: bool,
    pub extend_preview: Option<NaiveDate>,
    pub actions: Vec<CouponAction>,
    /// 셀프 재발송 남은 횟수 (BR-29)
    pub resend_remaining: ResendRemaining,
    /// 최근 환불 (청약철회·만료 후 환불). 없으면 null
    pub refund: Option<super::bank_refunds::CouponRefundView>,
    pub server_time: DateTime<Utc>,
}

/// 셀프 재발송 한도 (BR-29): 하루(KST) 3번, 누적 5번
pub const SELF_RESEND_PER_DAY: i64 = 3;
pub const SELF_RESEND_TOTAL: i32 = 5;

#[derive(Debug, Clone, Copy, Serialize, utoipa::ToSchema)]
pub struct ResendRemaining {
    pub today: i64,
    pub total: i64,
}

#[derive(sqlx::FromRow)]
pub(super) struct PageRow {
    pub(super) id: Uuid,
    pub(super) status: String,
    pub(super) token_version: i16,
    pub(super) token_revoked_reason: Option<String>,
    pub(super) resend_count: i32,
    pub(super) resent_today: i64,
    pub(super) phone_kept: bool,
    pub(super) code_enc: Option<Vec<u8>>,
    pub(super) valid_until: NaiveDate,
    pub(super) issued_at: Option<DateTime<Utc>>,
    pub(super) delivery_mode: String,
    pub(super) product_name: String,
    pub(super) brand: String,
    pub(super) usage_place: String,
    pub(super) usage_guide: String,
    pub(super) sender_name: Option<String>,
    pub(super) card_message: Option<String>,
    pub(super) pending: bool,
    pub(super) barcode_format: String,
}

/// 토큰 → 쿠폰 ID. 서명이 틀리면 404, 지난 version이나 취소된 쿠폰은 410 `LINK_GONE` + 사유 (R-02, BR-24)
pub(super) async fn resolve(ctx: &Ctx, token: &str) -> PResult<PageRow> {
    let (coupon_id, version) = ctx
        .crypto
        .parse_link_token(token)
        .ok_or_else(|| ProcessError::rule(404, "NOT_FOUND", "쿠폰을 찾을 수 없어요"))?;
    let row: PageRow = sqlx::query_as(
        "SELECT c.id, c.status, c.token_version, c.token_revoked_reason, c.resend_count,
                (SELECT count(*) FROM coupon_events ev WHERE ev.coupon_id = c.id AND ev.reason = 'self_resend'
                   AND (ev.created_at AT TIME ZONE 'Asia/Seoul')::date = (now() AT TIME ZONE 'Asia/Seoul')::date) AS resent_today,
                (SELECT r.phone_enc IS NOT NULL FROM order_recipients r WHERE r.id = c.recipient_id) AS phone_kept,
                c.code_enc, c.valid_until, c.issued_at, c.delivery_mode,
                oi.product_name, p.brand, COALESCE(p.mms_usage_place, m.name, p.brand) AS usage_place, p.usage_guide,
                mc.sender_name, mc.message AS card_message,
                EXISTS (SELECT 1 FROM coupon_extensions e WHERE e.coupon_id = c.id AND e.status = 'pending_vendor') AS pending,
                COALESCE(CASE WHEN c.delivery_mode = 'mms_image' THEN tv.barcode_format END, vd.barcode_format, 'code128') AS barcode_format
         FROM coupons c JOIN order_items oi ON oi.id = c.order_item_id JOIN products p ON p.id = c.product_id
         LEFT JOIN vendors vd ON vd.id = p.vendor_id
         LEFT JOIN mms_image_templates t ON t.id = COALESCE(p.mms_template_id, vd.default_mms_template_id)
         LEFT JOIN mms_image_template_versions tv ON tv.template_id = t.id AND tv.version = t.published_version
         LEFT JOIN merchants m ON m.id = p.merchant_id LEFT JOIN message_cards mc ON mc.order_id = oi.order_id
         WHERE c.id = $1",
    )
    .bind(coupon_id)
    .fetch_optional(&ctx.pool)
    .await?
    .ok_or_else(|| ProcessError::rule(404, "NOT_FOUND", "쿠폰을 찾을 수 없어요"))?;
    if row.token_version != version {
        return Err(
            if row.token_revoked_reason.as_deref() == Some("leak_suspected") {
                ProcessError::LinkGone(
                    "revoked",
                    "쓸 수 없는 링크예요. 고객센터에 문의해 주세요".into(),
                )
            } else {
                ProcessError::LinkGone(
                    "reissued",
                    "새 링크가 문자로 발송됐어요. 가장 최근 문자를 확인해 주세요".into(),
                )
            },
        );
    }
    if matches!(
        row.status.as_str(),
        // 계좌 환불이 끝난 쿠폰(refunded)은 환불 결과를 보여 주려고 열어 둔다
        "cancelled" | "issue_failed"
    ) {
        return Err(ProcessError::LinkGone(
            "cancelled",
            "취소된 쿠폰이에요".into(),
        ));
    }
    Ok(row)
}

fn remaining(r: &PageRow) -> ResendRemaining {
    let total = i64::from((SELF_RESEND_TOTAL - r.resend_count).max(0));
    ResendRemaining {
        today: (SELF_RESEND_PER_DAY - r.resent_today).clamp(0, total),
        total,
    }
}

fn resend_check(r: &PageRow) -> Result<(), (u16, &'static str, String)> {
    if r.status != "active" {
        return Err((
            422,
            "COUPON_NOT_ACTIVE",
            "사용할 수 있는 쿠폰만 다시 받을 수 있어요".into(),
        ));
    }
    if !r.phone_kept {
        return Err((
            422,
            "PII_PURGED",
            "받는 분 번호가 없어 보낼 수 없어요".into(),
        ));
    }
    let left = remaining(r);
    if left.total == 0 {
        return Err((
            429,
            "RESEND_LIMIT",
            format!("다시 받기는 쿠폰당 {SELF_RESEND_TOTAL}번까지예요. 고객센터에 문의해 주세요"),
        ));
    }
    if left.today == 0 {
        return Err((
            429,
            "RESEND_LIMIT",
            format!("다시 받기는 하루 {SELF_RESEND_PER_DAY}번까지예요. 내일 다시 시도해 주세요"),
        ));
    }
    Ok(())
}

fn extend_check(r: &PageRow) -> Result<NaiveDate, String> {
    if r.status != "active" {
        return Err("사용할 수 있는 쿠폰만 연장할 수 있어요".into());
    }
    if r.pending {
        return Err("연장을 처리하고 있어요".into());
    }
    let issued = r.issued_at.ok_or("발급 중인 쿠폰이에요")?;
    domain::coupon::extended_until(r.valid_until, issued)
        .ok_or_else(|| "발급일로부터 5년까지만 연장할 수 있어요".into())
}

pub async fn page(ctx: &Ctx, token: &str) -> PResult<CouponPage> {
    let r = resolve(ctx, token).await?;
    let code = match (&r.code_enc, r.status.as_str()) {
        (Some(enc), "active") => Some(
            ctx.crypto
                .decrypt_str(enc)
                .map_err(|e| ProcessError::Other(e.into()))?,
        ),
        _ => None,
    };
    let ext = extend_check(&r);
    let resend = resend_check(&r);
    let refund = super::bank_refunds::refund_check(&r.status);
    let latest = super::bank_refunds::latest_refund(ctx, r.id).await?;
    Ok(CouponPage {
        coupon_id: r.id,
        status: r.status.clone(),
        product_name: r.product_name.clone(),
        brand: r.brand.clone(),
        usage_place: r.usage_place.clone(),
        usage_guide: r.usage_guide.clone(),
        code_formatted: code.as_deref().map(domain::code::format_coupon_code),
        barcode: code.as_ref().map(|c| Barcode {
            format: if r.barcode_format == "qr" {
                "QR"
            } else {
                "CODE128"
            },
            value: c.clone(),
        }),
        code,
        valid_until: r.valid_until,
        delivery_mode: r.delivery_mode.clone(),
        sender_name: r.sender_name.clone(),
        card_message: r.card_message.clone(),
        extension_pending: r.pending,
        extend_preview: ext.as_ref().ok().copied(),
        actions: vec![
            CouponAction {
                action: "resend",
                enabled: resend.is_ok(),
                disabled_reason: resend.err().map(|e| e.2),
            },
            CouponAction {
                action: "extend",
                enabled: ext.is_ok(),
                disabled_reason: ext.err(),
            },
            CouponAction {
                action: "refund",
                enabled: refund.is_ok(),
                disabled_reason: refund.err(),
            },
        ],
        refund: latest,
        resend_remaining: remaining(&r),
        server_time: Utc::now(),
    })
}

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SelfResent {
    /// 받는 분 번호 (마스킹)
    pub to_masked: String,
    pub resend_remaining: ResendRemaining,
}

/// POST /g/{token}/resend → 202. 같은 쿠폰번호·같은 링크를 발급 때 고정된 발송 방식으로 다시 보낸다 (BR-29, BR-25d)
pub async fn resend(ctx: &Ctx, token: &str) -> PResult<SelfResent> {
    let r = resolve(ctx, token).await?;
    let mut tx = ctx.pool.begin().await?;
    // 동시 요청이 한도를 넘지 않게 쿠폰 행을 잠그고 다시 센다
    let (status, resend_count, purpose, masked): (String, i32, String, String) = sqlx::query_as(
        "SELECT c.status, c.resend_count, o.purpose, r.phone_masked
         FROM coupons c JOIN order_items oi ON oi.id = c.order_item_id JOIN orders o ON o.id = oi.order_id
         JOIN order_recipients r ON r.id = c.recipient_id WHERE c.id = $1 FOR UPDATE OF c",
    )
    .bind(r.id)
    .fetch_one(&mut *tx)
    .await?;
    let (resent_today,): (i64,) = sqlx::query_as(
        "SELECT count(*) FROM coupon_events WHERE coupon_id = $1 AND reason = 'self_resend'
           AND (created_at AT TIME ZONE 'Asia/Seoul')::date = (now() AT TIME ZONE 'Asia/Seoul')::date",
    )
    .bind(r.id)
    .fetch_one(&mut *tx)
    .await?;
    let locked = PageRow {
        status,
        resend_count,
        resent_today,
        ..r
    };
    resend_check(&locked).map_err(|(st, code, msg)| ProcessError::rule(st, code, msg))?;
    let template = super::notifications::arrival_template(&purpose, &locked.delivery_mode);
    let nid = super::notifications::enqueue_coupon_resend(
        &mut tx,
        locked.id,
        &template,
        &format!("self:{}", resend_count + 1),
    )
    .await?;
    sqlx::query("UPDATE coupons SET resend_count = resend_count + 1 WHERE id = $1")
        .bind(locked.id)
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        "INSERT INTO coupon_events (coupon_id, from_status, to_status, actor_type, reason, data)
         VALUES ($1, 'active', 'active', 'recipient', 'self_resend', jsonb_build_object('template', $2::text, 'notificationId', $3::text))",
    )
    .bind(locked.id)
    .bind(&template)
    .bind(nid.to_string())
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    let after = PageRow {
        resend_count: locked.resend_count + 1,
        resent_today: locked.resent_today + 1,
        ..locked
    };
    Ok(SelfResent {
        to_masked: masked,
        resend_remaining: remaining(&after),
    })
}

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ExtensionAccepted {
    pub extension_id: Uuid,
    /// pending_vendor (벤더 쿠폰) · applied (직접 발행 쿠폰)
    pub status: &'static str,
    pub new_valid_until: NaiveDate,
}

/// POST /g/{token}/extend → 202. 벤더 쿠폰은 벤더 연장 성공 후에 반영한다 (BR-41, R-13)
pub async fn request_extension(ctx: &Ctx, token: &str) -> PResult<ExtensionAccepted> {
    let r = resolve(ctx, token).await?;
    let mut tx = ctx.pool.begin().await?;
    let (status, source, valid_until): (String, String, NaiveDate) =
        sqlx::query_as("SELECT status, source, valid_until FROM coupons WHERE id = $1 FOR UPDATE")
            .bind(r.id)
            .fetch_one(&mut *tx)
            .await?;
    let locked = PageRow {
        status,
        valid_until,
        ..r
    };
    let new_until =
        extend_check(&locked).map_err(|m| ProcessError::rule(409, "NOT_EXTENDABLE", m))?;
    let id = Uuid::now_v7();
    let direct = source == "direct";
    sqlx::query(
        "INSERT INTO coupon_extensions (id, coupon_id, requested_by, old_valid_until, new_valid_until, status)
         VALUES ($1, $2, 'recipient', $3, $4, $5)",
    )
    .bind(id)
    .bind(locked.id)
    .bind(locked.valid_until)
    .bind(new_until)
    .bind(if direct { "applied" } else { "pending_vendor" })
    .execute(&mut *tx)
    .await?;
    if direct {
        apply_extension(&mut tx, locked.id, new_until).await?;
    } else {
        outbox::enqueue(
            &mut *tx,
            Topic::VendorExtend,
            id,
            serde_json::json!({ "extensionId": id }),
        )
        .await?;
    }
    tx.commit().await?;
    Ok(ExtensionAccepted {
        extension_id: id,
        status: if direct { "applied" } else { "pending_vendor" },
        new_valid_until: new_until,
    })
}

async fn apply_extension(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    coupon_id: Uuid,
    until: NaiveDate,
) -> PResult<()> {
    sqlx::query(
        "UPDATE coupons SET valid_until = $2, extension_count = extension_count + 1 WHERE id = $1",
    )
    .bind(coupon_id)
    .bind(until)
    .execute(&mut **tx)
    .await?;
    sqlx::query(
        "INSERT INTO coupon_events (coupon_id, from_status, to_status, actor_type, reason, data)
         VALUES ($1, 'active', 'active', 'system', 'extended', jsonb_build_object('validUntil', $2::text))",
    )
    .bind(coupon_id)
    .bind(until.to_string())
    .execute(&mut **tx)
    .await?;
    // 만료 통지 재예약은 만료 통지 배치(BR-50)가 새 만료일 기준으로 회차를 만든다
    Ok(())
}

/// outbox `vendor.extend`: 벤더 연장 성공 → 유효기간 반영 (벤더가 돌려준 날짜를 쓴다, R-14)
pub async fn vendor_extend(ctx: &Ctx, extension_id: Uuid) -> PResult<()> {
    let row: Option<(String, Uuid, NaiveDate, Option<String>, Option<String>)> = sqlx::query_as(
        "SELECT e.status, c.id, e.new_valid_until, c.vendor_tr_id, v.code
         FROM coupon_extensions e JOIN coupons c ON c.id = e.coupon_id JOIN products p ON p.id = c.product_id
         LEFT JOIN vendors v ON v.id = p.vendor_id WHERE e.id = $1",
    )
    .bind(extension_id)
    .fetch_optional(&ctx.pool)
    .await?;
    let Some((status, coupon_id, until, tr_id, code)) = row else {
        return Ok(());
    };
    if status != "pending_vendor" {
        return Ok(());
    }
    let code = code.unwrap_or_default();
    let vendor = ctx.ext.vendor(&code).ok_or_else(|| {
        ProcessError::External(integrations::IntegrationError::permanent(
            "registry",
            "NO_ADAPTER",
            format!("벤더 어댑터 없음: {code}"),
        ))
    })?;
    let tr_id = tr_id.ok_or_else(|| ProcessError::Other(anyhow::anyhow!("벤더 거래 ID 없음")))?;
    let applied = vendor.extend(&tr_id, until).await?;
    let mut tx = ctx.pool.begin().await?;
    let n = sqlx::query("UPDATE coupon_extensions SET status = 'applied', new_valid_until = $2 WHERE id = $1 AND status = 'pending_vendor'")
        .bind(extension_id)
        .bind(applied)
        .execute(&mut *tx)
        .await?
        .rows_affected();
    let active: Option<(String,)> =
        sqlx::query_as("SELECT status FROM coupons WHERE id = $1 FOR UPDATE")
            .bind(coupon_id)
            .fetch_optional(&mut *tx)
            .await?;
    if n == 1 && active.is_some_and(|(s,)| s == "active") {
        apply_extension(&mut tx, coupon_id, applied).await?;
    }
    tx.commit().await?;
    Ok(())
}

/// `vendor.extend` dead → 연장 거절 (유효기간은 그대로)
pub async fn on_extend_dead(ctx: &Ctx, extension_id: Uuid, last_error: &str) -> PResult<()> {
    sqlx::query("UPDATE coupon_extensions SET status = 'rejected', reject_reason = left($2, 200) WHERE id = $1 AND status = 'pending_vendor'")
        .bind(extension_id)
        .bind(last_error)
        .execute(&ctx.pool)
        .await?;
    tracing::warn!(%extension_id, error = last_error, "쿠폰 연장 실패");
    Ok(())
}

/// 스케줄 `coupons.expire` (BR-51): 만료일 다음 날 0시(KST)가 지난 active 쿠폰 → expired
pub async fn expire_due(ctx: &Ctx) -> PResult<usize> {
    let today = domain::time::kst_date(Utc::now());
    let mut tx = ctx.pool.begin().await?;
    let rows: Vec<(Uuid,)> = sqlx::query_as(
        "UPDATE coupons SET status = 'expired' WHERE status = 'active' AND valid_until < $1 RETURNING id",
    )
    .bind(today)
    .fetch_all(&mut *tx)
    .await?;
    for (id,) in &rows {
        sqlx::query("INSERT INTO coupon_events (coupon_id, from_status, to_status, actor_type, reason) VALUES ($1, 'active', 'expired', 'system', 'valid_until_passed')")
            .bind(id)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(rows.len())
}
