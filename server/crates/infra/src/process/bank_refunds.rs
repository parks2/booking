//! 만료 후 환불 (BR-42, 06-sequences S6): 쿠폰 페이지에서 미리보기 → 구매자 번호 OTP → 계좌·수집 동의로 신청
//! → 예금주 확인 → 운영자 승인(벤더 상태 재조회) → 다른 운영자가 이체 후 지급 완료. 계좌 원문은 지급·거절 때 지운다.
//! 선물 받은 분(양수인)의 환불은 BR-43 비율이 정해질 때까지 막아 둔다(FEATURE_DISABLED).
use super::coupon_page::{resolve, PageRow};
use super::{notifications, Ctx, PResult, ProcessError};
use chrono::{DateTime, NaiveDate, Utc};
use domain::bank;
use integrations::bank::manual::MANUAL_REQUIRED;
use integrations::bank::{HolderQuery, HolderResult};
use integrations::voucher::VendorCouponStatus;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// 계좌 환불을 신청할 때 받아야 하는 약관 (계좌 정보 수집·이용 동의, R-25)
pub const REFUND_TERM_KINDS: &[&str] = &["privacy_recipient_refund"];
/// 지급 예정일: 신청일로부터 영업일 7일 (운영 목표)
pub const PAY_WITHIN_BUSINESS_DAYS: u32 = 7;

#[derive(Debug, Clone, Serialize, sqlx::FromRow, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct RefundTerm {
    pub id: Uuid,
    pub kind: String,
    pub version: String,
    pub body_url: String,
}

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct RefundPreview {
    /// after_expiry
    pub kind: &'static str,
    pub base_amount: i64,
    pub refund_rate_bps: i32,
    pub refund_amount: i64,
    pub expected_paid_by: NaiveDate,
    pub available: bool,
    pub disabled_reason: Option<String>,
    /// 신청할 때 동의받을 약관
    pub terms: Vec<RefundTerm>,
}

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Bank {
    pub code: &'static str,
    pub name: &'static str,
}

pub fn banks() -> Vec<Bank> {
    bank::BANKS
        .iter()
        .map(|(code, name)| Bank { code, name })
        .collect()
}

/// 쿠폰 페이지에 보여 줄 최근 환불 (철회·만료 후 환불)
#[derive(Debug, Clone, Serialize, sqlx::FromRow, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CouponRefundView {
    pub refund_id: Uuid,
    /// withdrawal_7d · after_expiry …
    pub kind: String,
    /// requested · vendor_cancelling · approved · processing · completed · rejected · needs_review
    pub status: String,
    pub refund_amount: i64,
    /// 계좌 환불만: pending · verified · mismatch · not_found
    pub holder_check: Option<String>,
    pub bank_code: Option<String>,
    pub account_masked: Option<String>,
    pub reject_reason: Option<String>,
    pub created_at: DateTime<Utc>,
    pub completed_at: Option<DateTime<Utc>>,
}

pub(super) async fn latest_refund(ctx: &Ctx, coupon_id: Uuid) -> PResult<Option<CouponRefundView>> {
    Ok(sqlx::query_as(
        "SELECT id AS refund_id, kind, status, refund_amount, holder_check, bank_code, account_masked, reject_reason,
                created_at, completed_at
         FROM refunds WHERE coupon_id = $1 ORDER BY created_at DESC LIMIT 1",
    )
    .bind(coupon_id)
    .fetch_optional(&ctx.pool)
    .await?)
}

#[derive(sqlx::FromRow)]
struct CouponFacts {
    paid_amount: i64,
    source: String,
    vendor_tr_id: Option<String>,
    vendor_code: Option<String>,
    order_id: Uuid,
    purpose: String,
    buyer_phone_hash: Vec<u8>,
    recipient_phone_hash: Option<Vec<u8>>,
}

async fn facts(ctx: &Ctx, coupon_id: Uuid) -> PResult<CouponFacts> {
    Ok(sqlx::query_as(
        "SELECT c.paid_amount, c.source, c.vendor_tr_id, v.code AS vendor_code, o.id AS order_id, o.purpose,
                o.buyer_phone_hash, r.phone_hash AS recipient_phone_hash
         FROM coupons c JOIN order_items oi ON oi.id = c.order_item_id JOIN orders o ON o.id = oi.order_id
         JOIN products p ON p.id = c.product_id LEFT JOIN vendors v ON v.id = p.vendor_id
         LEFT JOIN order_recipients r ON r.id = c.recipient_id
         WHERE c.id = $1",
    )
    .bind(coupon_id)
    .fetch_one(&ctx.pool)
    .await?)
}

/// 만료 후 환불을 신청할 수 있는지 (쿠폰 상태만 본다. 신청자 확인은 신청할 때)
pub(super) fn refund_check(status: &str) -> Result<(), String> {
    match status {
        "expired" => Ok(()),
        "active" => Err("유효기간이 지난 뒤에 신청할 수 있어요".into()),
        "refund_pending" => Err("환불을 처리하고 있어요".into()),
        "used" => Err("사용한 쿠폰은 환불할 수 없어요".into()),
        "issuing" => Err("발급 중인 쿠폰이에요".into()),
        _ => Err("환불할 수 없는 쿠폰이에요".into()),
    }
}

async fn refund_terms(ctx: &Ctx) -> PResult<Vec<RefundTerm>> {
    Ok(sqlx::query_as(
        "SELECT DISTINCT ON (kind) id, kind, version, body_url FROM terms
         WHERE required AND kind = ANY($1) AND effective_at <= now() ORDER BY kind, effective_at DESC",
    )
    .bind(REFUND_TERM_KINDS)
    .fetch_all(&ctx.pool)
    .await?)
}

/// GET /g/{token}/refund-preview
pub async fn preview(ctx: &Ctx, token: &str) -> PResult<RefundPreview> {
    let r = resolve(ctx, token).await?;
    let f = facts(ctx, r.id).await?;
    let (bps, amount) = bank::after_expiry_refund(f.paid_amount);
    let check = refund_check(&r.status);
    Ok(RefundPreview {
        kind: "after_expiry",
        base_amount: f.paid_amount,
        refund_rate_bps: bps,
        refund_amount: amount,
        expected_paid_by: domain::time::kst_date(domain::coupon::add_business_days(
            Utc::now(),
            PAY_WITHIN_BUSINESS_DAYS,
        )),
        available: check.is_ok(),
        disabled_reason: check.err(),
        terms: refund_terms(ctx).await?,
    })
}

#[derive(Debug, Clone, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AccountInput {
    /// 은행 코드 3자리 (`GET /banks`)
    pub bank_code: String,
    /// 하이픈은 있어도 된다
    pub account_no: String,
    pub account_holder: String,
}

#[derive(Debug, Clone, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct RefundRequestInput {
    #[serde(flatten)]
    pub account: AccountInput,
    pub agreed_term_ids: Vec<Uuid>,
}

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct RefundAccepted {
    pub refund_id: Uuid,
    pub refund_amount: i64,
    /// requested
    pub status: String,
    /// pending · verified · mismatch · not_found
    pub holder_verification: String,
    pub expected_paid_by: NaiveDate,
}

struct CleanAccount {
    bank_code: String,
    digits: String,
    holder: String,
}

fn clean(a: &AccountInput) -> PResult<CleanAccount> {
    if bank::bank_name(&a.bank_code).is_none() {
        return Err(ProcessError::rule(
            422,
            "INVALID_BANK",
            "은행을 골라 주세요",
        ));
    }
    let digits = bank::normalize_account(&a.account_no).ok_or_else(|| {
        ProcessError::rule(
            422,
            "INVALID_ACCOUNT",
            "계좌번호는 숫자 10~16자리로 적어 주세요",
        )
    })?;
    let holder = a.account_holder.trim().to_string();
    if holder.is_empty() || holder.chars().count() > 30 {
        return Err(ProcessError::rule(
            422,
            "INVALID_HOLDER",
            "예금주 이름을 적어 주세요",
        ));
    }
    Ok(CleanAccount {
        bank_code: a.bank_code.clone(),
        digits,
        holder,
    })
}

/// 신청자 확인: 구매자 번호면 만료 후 환불. 선물 받은 분은 BR-43(flag 꺼짐)
fn requester_check(f: &CouponFacts, phone_hash: &[u8]) -> PResult<()> {
    if f.buyer_phone_hash == phone_hash {
        return Ok(());
    }
    if f.purpose == "gift" && f.recipient_phone_hash.as_deref() == Some(phone_hash) {
        return Err(ProcessError::rule(
            403,
            "FEATURE_DISABLED",
            "선물 받은 분의 환불은 아직 준비 중이에요. 구매하신 분이 신청해 주세요",
        ));
    }
    Err(ProcessError::rule(
        403,
        "NOT_REQUESTER",
        "구매하신 분 휴대폰 번호로 인증해 주세요",
    ))
}

/// 벤더 쿠폰은 신청·승인 때 벤더 상태를 조회한다. 사용됐으면 쿠폰을 used로 바꾸고 409 (BR-42)
pub(super) async fn vendor_used_check(
    ctx: &Ctx,
    coupon_id: Uuid,
    source: &str,
    vendor_code: Option<&str>,
    tr_id: Option<&str>,
    from_status: &str,
) -> PResult<()> {
    if source != "vendor" {
        return Ok(());
    }
    let code = vendor_code.unwrap_or_default();
    let vendor = ctx.ext.vendor(code).ok_or_else(|| {
        ProcessError::External(integrations::IntegrationError::permanent(
            "registry",
            "NO_ADAPTER",
            format!("벤더 어댑터 없음: {code}"),
        ))
    })?;
    let tr_id = tr_id.ok_or_else(|| ProcessError::Other(anyhow::anyhow!("벤더 거래 ID 없음")))?;
    let used = matches!(
        vendor.find(tr_id).await?,
        Some((_, VendorCouponStatus::Used))
    );
    if !used {
        return Ok(());
    }
    let mut tx = ctx.pool.begin().await?;
    let n = sqlx::query(
        "UPDATE coupons SET status = 'used', used_at = COALESCE(used_at, now()) WHERE id = $1 AND status = $2",
    )
    .bind(coupon_id)
    .bind(from_status)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if n == 1 {
        sqlx::query(
            "INSERT INTO coupon_events (coupon_id, from_status, to_status, actor_type, reason) VALUES ($1, $2, 'used', 'vendor', 'vendor_reports_used')",
        )
        .bind(coupon_id)
        .bind(from_status)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Err(ProcessError::rule(
        409,
        "ALREADY_USED",
        "이미 사용된 쿠폰이라 환불할 수 없어요",
    ))
}

/// POST /g/{token}/refund-requests → 202
pub async fn request(
    ctx: &Ctx,
    token: &str,
    phone_hash: &[u8],
    input: &RefundRequestInput,
) -> PResult<RefundAccepted> {
    let r: PageRow = resolve(ctx, token).await?;
    let f = facts(ctx, r.id).await?;
    requester_check(&f, phone_hash)?;
    refund_check(&r.status).map_err(|m| ProcessError::rule(409, "NOT_REFUNDABLE", m))?;
    let acc = clean(&input.account)?;
    let terms = refund_terms(ctx).await?;
    if terms.iter().any(|t| !input.agreed_term_ids.contains(&t.id)) {
        return Err(ProcessError::rule(
            400,
            "TERMS_REQUIRED",
            "계좌 정보 수집·이용에 동의해 주세요",
        ));
    }
    vendor_used_check(
        ctx,
        r.id,
        &f.source,
        f.vendor_code.as_deref(),
        f.vendor_tr_id.as_deref(),
        "expired",
    )
    .await?;

    let (bps, amount) = bank::after_expiry_refund(f.paid_amount);
    let mut tx = ctx.pool.begin().await?;
    let n = sqlx::query(
        "UPDATE coupons SET status = 'refund_pending' WHERE id = $1 AND status = 'expired'",
    )
    .bind(r.id)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if n == 0 {
        return Err(ProcessError::rule(
            409,
            "NOT_REFUNDABLE",
            "환불할 수 없는 상태예요. 화면을 새로 고쳐 주세요",
        ));
    }
    sqlx::query(
        "INSERT INTO coupon_events (coupon_id, from_status, to_status, actor_type, reason) VALUES ($1, 'expired', 'refund_pending', 'buyer', 'after_expiry_requested')",
    )
    .bind(r.id)
    .execute(&mut *tx)
    .await?;
    let refund_id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO refunds (id, coupon_id, order_id, kind, method, requester_type, requester_phone_hash, base_amount, refund_rate_bps,
                              refund_amount, vendor_cancel, status, bank_code, account_enc, account_holder, account_masked, holder_check)
         VALUES ($1, $2, $3, 'after_expiry', 'bank_transfer', 'buyer', $4, $5, $6, $7, 'not_required', 'requested', $8, $9, $10, $11, 'pending')",
    )
    .bind(refund_id)
    .bind(r.id)
    .bind(f.order_id)
    .bind(phone_hash)
    .bind(f.paid_amount)
    .bind(bps)
    .bind(amount)
    .bind(&acc.bank_code)
    .bind(ctx.crypto.encrypt_str(&acc.digits))
    .bind(&acc.holder)
    .bind(bank::mask_account(&acc.digits))
    .execute(&mut *tx)
    .await
    .map_err(|e| match e {
        sqlx::Error::Database(d) if d.is_unique_violation() => {
            ProcessError::rule(409, "REFUND_IN_PROGRESS", "이미 환불이 진행 중이에요")
        }
        other => other.into(),
    })?;
    for t in &terms {
        sqlx::query("INSERT INTO term_agreements (id, term_id, phone_hash, order_id, refund_id) VALUES ($1, $2, $3, $4, $5)")
            .bind(Uuid::now_v7())
            .bind(t.id)
            .bind(phone_hash)
            .bind(f.order_id)
            .bind(refund_id)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    let holder = verify_quietly(ctx, refund_id).await;
    Ok(RefundAccepted {
        refund_id,
        refund_amount: amount,
        status: "requested".into(),
        holder_verification: holder,
        expected_paid_by: domain::time::kst_date(domain::coupon::add_business_days(
            Utc::now(),
            PAY_WITHIN_BUSINESS_DAYS,
        )),
    })
}

/// 신청 직후 예금주 확인. 업체 장애면 pending으로 두고 운영자가 다시 확인한다.
/// 수동 모드(`ACCOUNT_VERIFY_PROVIDER=manual`)면 조용히 pending — 운영자가 직접 확인해 기록한다
async fn verify_quietly(ctx: &Ctx, refund_id: Uuid) -> String {
    match verify_holder(ctx, refund_id).await {
        Ok(s) => s,
        Err(ProcessError::External(e)) if e.code == MANUAL_REQUIRED => "pending".into(),
        Err(e) => {
            tracing::warn!(%refund_id, error = %e, "예금주 확인 보류");
            "pending".into()
        }
    }
}

struct HolderInputs {
    bank_code: String,
    digits: String,
    holder: String,
    check: Option<String>,
    key: String,
}

async fn holder_inputs(ctx: &Ctx, refund_id: Uuid) -> PResult<HolderInputs> {
    let row: Option<(String, Option<String>, Option<Vec<u8>>, Option<String>, Option<String>)> =
        sqlx::query_as(
            "SELECT status, bank_code, account_enc, account_holder, holder_check FROM refunds WHERE id = $1 AND method = 'bank_transfer'",
        )
        .bind(refund_id)
        .fetch_optional(&ctx.pool)
        .await?;
    let Some((status, Some(bank_code), Some(enc), Some(holder), check)) = row else {
        return Err(ProcessError::rule(
            404,
            "NOT_FOUND",
            "계좌 환불을 찾을 수 없어요",
        ));
    };
    if !matches!(status.as_str(), "requested" | "approved" | "needs_review") {
        return Err(ProcessError::rule(409, "REFUND_CLOSED", "끝난 환불이에요"));
    }
    let digits = ctx
        .crypto
        .decrypt_str(&enc)
        .map_err(|e| ProcessError::Other(e.into()))?;
    let key = hex::encode(&ctx.crypto.hash(&format!("{bank_code}:{digits}:{holder}"))[..8]);
    Ok(HolderInputs {
        bank_code,
        digits,
        holder,
        check,
        key,
    })
}

/// 확인 결과 기록. 불일치·없는 계좌면 구매자에게 계좌 다시 입력 안내(M-08-account, 같은 계좌로는 한 번)
async fn apply_holder_result(
    ctx: &Ctx,
    refund_id: Uuid,
    h: &HolderInputs,
    new: &str,
    manual: Option<(Uuid, &str)>,
) -> PResult<()> {
    let mut tx = ctx.pool.begin().await?;
    sqlx::query(
        "UPDATE refunds SET holder_check = $2, holder_checked_at = now(),
                holder_verified_at = CASE WHEN $2 = 'verified' THEN now() END,
                holder_checked_by = $3, holder_check_memo = $4
         WHERE id = $1",
    )
    .bind(refund_id)
    .bind(new)
    .bind(manual.map(|m| m.0))
    .bind(manual.map(|m| m.1))
    .execute(&mut *tx)
    .await?;
    if new != "verified" && h.check.as_deref() != Some(new) {
        notifications::enqueue_refund_message(&mut tx, refund_id, "M-08-account", &h.key).await?;
    }
    tx.commit().await?;
    Ok(())
}

/// 예금주 확인(조회 업체) → holder_check
pub async fn verify_holder(ctx: &Ctx, refund_id: Uuid) -> PResult<String> {
    let h = holder_inputs(ctx, refund_id).await?;
    let result = ctx
        .ext
        .accounts
        .verify_holder(&HolderQuery {
            bank_code: h.bank_code.clone(),
            account_no: h.digits.clone(),
            holder_name: h.holder.clone(),
            idempotency_key: format!("{refund_id}:{}", h.key),
        })
        .await?;
    let new = match result {
        HolderResult::Matched => "verified",
        HolderResult::Mismatch => "mismatch",
        HolderResult::AccountNotFound => "not_found",
    };
    apply_holder_result(ctx, refund_id, &h, new, None).await?;
    Ok(new.into())
}

/// 운영자가 직접 확인한 결과 기록 (수동 모드, 또는 업체 장애로 확인 대기일 때만).
/// 조회 업체가 낸 불일치·없는 계좌를 손으로 뒤집지 못하게 한다
pub async fn record_holder_manually(
    ctx: &Ctx,
    refund_id: Uuid,
    admin_id: Uuid,
    result: &str,
    memo: &str,
) -> PResult<()> {
    if !matches!(result, "verified" | "mismatch" | "not_found") {
        return Err(ProcessError::rule(
            422,
            "INVALID_RESULT",
            "확인 결과를 골라 주세요",
        ));
    }
    let h = holder_inputs(ctx, refund_id).await?;
    let manual_mode = ctx.ext.accounts.info().provider == integrations::bank::manual::PROVIDER;
    if !manual_mode && h.check.as_deref() != Some("pending") {
        return Err(ProcessError::rule(
            409,
            "HOLDER_CHECKED",
            "조회 업체로 이미 확인한 계좌예요. 다시 확인을 눌러 주세요",
        ));
    }
    apply_holder_result(ctx, refund_id, &h, result, Some((admin_id, memo))).await
}

/// PUT /g/{token}/refund-account: 예금주 확인이 안 된 계좌를 바꾼다 → 다시 확인 (BR-42 "계좌를 바꾸면 다시 확인")
pub async fn update_account(
    ctx: &Ctx,
    token: &str,
    phone_hash: &[u8],
    input: &AccountInput,
) -> PResult<RefundAccepted> {
    let r = resolve(ctx, token).await?;
    let f = facts(ctx, r.id).await?;
    requester_check(&f, phone_hash)?;
    let acc = clean(input)?;
    let row: Option<(Uuid, String, i64, Option<String>)> = sqlx::query_as(
        "SELECT id, status, refund_amount, holder_check FROM refunds
         WHERE coupon_id = $1 AND method = 'bank_transfer' AND status IN ('requested','approved')",
    )
    .bind(r.id)
    .fetch_optional(&ctx.pool)
    .await?;
    let Some((refund_id, status, amount, check)) = row else {
        return Err(ProcessError::rule(
            404,
            "NOT_FOUND",
            "진행 중인 계좌 환불이 없어요",
        ));
    };
    if check.as_deref() == Some("verified") {
        return Err(ProcessError::rule(
            409,
            "ACCOUNT_LOCKED",
            "예금주 확인이 끝난 계좌는 바꿀 수 없어요. 고객센터에 문의해 주세요",
        ));
    }
    sqlx::query(
        "UPDATE refunds SET bank_code = $2, account_enc = $3, account_holder = $4, account_masked = $5,
                holder_check = 'pending', holder_verified_at = NULL, holder_checked_at = NULL
         WHERE id = $1",
    )
    .bind(refund_id)
    .bind(&acc.bank_code)
    .bind(ctx.crypto.encrypt_str(&acc.digits))
    .bind(&acc.holder)
    .bind(bank::mask_account(&acc.digits))
    .execute(&ctx.pool)
    .await?;
    let holder = verify_quietly(ctx, refund_id).await;
    Ok(RefundAccepted {
        refund_id,
        refund_amount: amount,
        status,
        holder_verification: holder,
        expected_paid_by: domain::time::kst_date(domain::coupon::add_business_days(
            Utc::now(),
            PAY_WITHIN_BUSINESS_DAYS,
        )),
    })
}
