//! 운영 어드민 환불 (05-api §4 환불, BR-40·42·44, 06-sequences S6).
//! - 목록: 기본은 진행 중. 청약철회는 3영업일 기한(BR-40) 1영업일 전부터 경보
//! - 계좌 환불: 승인(벤더 상태 재조회) → 예금주 확인 → 계좌 보기(사유·감사 로그) → 이체 후 지급 완료
//!   (10만원 이상은 승인자와 다른 사람, DB CHECK와 같음) → 원장·주문·쿠폰 반영, 계좌 원문 파기, 구매자 안내
//! - 거절: 쿠폰을 원래 상태로 되돌리고 계좌를 지운다. needs_review는 다시 시도·벤더 취소 확인·거절로 판단
use super::admin_auth::{audit, AdminUser, Role};
use super::admin_orders::{check_reason, mask_name};
use super::paging::{counted, Counted, Page, PageParams};
use super::{bank_refunds, notifications, Ctx, PResult, ProcessError};
use crate::outbox;
use chrono::{DateTime, Utc};
use domain::bank;
use domain::outbox::Topic;
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

const READERS: &[Role] = &[Role::Ops, Role::Cs, Role::Viewer, Role::Finance];
const CHECKERS: &[Role] = &[Role::Ops, Role::Cs, Role::Finance];
const APPROVERS: &[Role] = &[Role::Ops, Role::Finance];
const PAYERS: &[Role] = &[Role::Finance];

const OPEN: &[&str] = &[
    "requested",
    "vendor_cancelling",
    "approved",
    "processing",
    "needs_review",
];

fn not_found() -> ProcessError {
    ProcessError::rule(404, "NOT_FOUND", "환불을 찾을 수 없어요")
}

fn state_error(msg: &str) -> ProcessError {
    ProcessError::rule(409, "REFUND_STATE", msg.to_string())
}

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = AdminRefundSummary)]
pub struct RefundSummary {
    pub id: Uuid,
    /// withdrawal_7d · after_expiry · issue_failed · booking_cancel …
    pub kind: String,
    /// pg_cancel · bank_transfer
    pub method: String,
    /// requested · vendor_cancelling · approved · processing · completed · rejected · needs_review
    pub status: String,
    /// not_required · pending · succeeded · failed_used · failed_error · skipped(벤더 도산 일괄 환불에서 생략)
    pub vendor_cancel: String,
    pub order_no: String,
    pub coupon_id: Option<Uuid>,
    pub coupon_status: Option<String>,
    pub product_name: String,
    pub base_amount: i64,
    pub refund_rate_bps: i32,
    pub refund_amount: i64,
    pub bank_name: Option<String>,
    pub account_masked: Option<String>,
    /// 가린 예금주
    pub account_holder: Option<String>,
    /// pending · verified · mismatch · not_found (계좌 환불만)
    pub holder_check: Option<String>,
    pub approved_by: Option<String>,
    pub approved_at: Option<DateTime<Utc>>,
    pub paid_by: Option<String>,
    pub due_at: Option<DateTime<Utc>>,
    /// 청약철회 기한이 1영업일 안으로 다가왔거나 지났는데 끝나지 않음 (BR-40)
    pub overdue: bool,
    /// 지급 완료는 승인자와 다른 운영자만 (10만원 이상 계좌 환불)
    pub dual_control: bool,
    pub reject_reason: Option<String>,
    pub created_at: DateTime<Utc>,
    pub completed_at: Option<DateTime<Utc>>,
}

#[derive(sqlx::FromRow)]
struct Row {
    id: Uuid,
    kind: String,
    method: String,
    status: String,
    vendor_cancel: String,
    order_no: String,
    coupon_id: Option<Uuid>,
    coupon_status: Option<String>,
    product_name: Option<String>,
    base_amount: i64,
    refund_rate_bps: i32,
    refund_amount: i64,
    bank_code: Option<String>,
    account_masked: Option<String>,
    account_holder: Option<String>,
    holder_check: Option<String>,
    approved_by_id: Option<Uuid>,
    approved_by: Option<String>,
    approved_at: Option<DateTime<Utc>>,
    paid_by: Option<String>,
    due_at: Option<DateTime<Utc>>,
    reject_reason: Option<String>,
    created_at: DateTime<Utc>,
    completed_at: Option<DateTime<Utc>>,
}

const SELECT: &str = "SELECT r.id, r.kind, r.method, r.status, r.vendor_cancel, o.order_no, r.coupon_id, c.status AS coupon_status,
        COALESCE(oi.product_name, b.item_name) AS product_name, r.base_amount, r.refund_rate_bps, r.refund_amount,
        r.bank_code, r.account_masked, r.account_holder, r.holder_check, r.approved_by AS approved_by_id,
        ua.email AS approved_by, r.approved_at, up.email AS paid_by, r.due_at, r.reject_reason, r.created_at, r.completed_at
    FROM refunds r JOIN orders o ON o.id = r.order_id
    LEFT JOIN coupons c ON c.id = r.coupon_id LEFT JOIN order_items oi ON oi.id = c.order_item_id
    LEFT JOIN bookings b ON b.id = r.booking_id
    LEFT JOIN admin_users ua ON ua.id = r.approved_by LEFT JOIN admin_users up ON up.id = r.paid_by";

fn is_overdue(r: &Row, now: DateTime<Utc>) -> bool {
    OPEN.contains(&r.status.as_str())
        && r.due_at
            .is_some_and(|due| domain::coupon::add_business_days(now, 1) >= due)
}

fn summary(r: Row, now: DateTime<Utc>) -> RefundSummary {
    RefundSummary {
        overdue: is_overdue(&r, now),
        dual_control: r.method == "bank_transfer" && r.refund_amount >= bank::DUAL_CONTROL_AMOUNT,
        bank_name: r
            .bank_code
            .as_deref()
            .and_then(bank::bank_name)
            .map(String::from),
        account_holder: r.account_holder.as_deref().map(mask_name),
        product_name: r.product_name.unwrap_or_default(),
        id: r.id,
        kind: r.kind,
        method: r.method,
        status: r.status,
        vendor_cancel: r.vendor_cancel,
        order_no: r.order_no,
        coupon_id: r.coupon_id,
        coupon_status: r.coupon_status,
        base_amount: r.base_amount,
        refund_rate_bps: r.refund_rate_bps,
        refund_amount: r.refund_amount,
        account_masked: r.account_masked,
        holder_check: r.holder_check,
        approved_by: r.approved_by,
        approved_at: r.approved_at,
        paid_by: r.paid_by,
        due_at: r.due_at,
        reject_reason: r.reject_reason,
        created_at: r.created_at,
        completed_at: r.completed_at,
    }
}

#[derive(Debug, Default, Clone, Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub struct RefundFilter {
    /// open(기본, 진행 중 전체) · all · requested · approved · needs_review · completed · rejected …
    pub status: Option<String>,
    /// withdrawal_7d · after_expiry …
    pub kind: Option<String>,
    /// true면 기한 경보만 (BR-40)
    pub overdue: Option<bool>,
    /// 가맹점 일괄 환불 묶음 (BR-43a)
    pub batch: Option<Uuid>,
}

/// 환불 목록: 기한 가까운 순, 쪽 나눔
pub async fn list(
    ctx: &Ctx,
    admin: &AdminUser,
    f: &RefundFilter,
    page: &PageParams,
) -> PResult<Page<RefundSummary>> {
    admin.require(READERS)?;
    let status = f.status.as_deref().unwrap_or("open");
    let statuses: Vec<String> = match status {
        "open" => OPEN.iter().map(|s| s.to_string()).collect(),
        "all" => vec![],
        s => vec![s.to_string()],
    };
    let now = Utc::now();
    // 기한 경보(`is_overdue`)와 같은 조건: 진행 중이고 기한이 다음 영업일 안
    let overdue_by = f
        .overdue
        .unwrap_or(false)
        .then(|| domain::coupon::add_business_days(now, 1));
    let open: Vec<String> = OPEN.iter().map(|s| s.to_string()).collect();
    let rows: Vec<Counted<Row>> = sqlx::query_as(&format!(
        "{} WHERE (cardinality($1::text[]) = 0 OR r.status = ANY($1)) AND ($2::text IS NULL OR r.kind = $2)
           AND ($3::uuid IS NULL OR r.batch_id = $3)
           AND ($4::timestamptz IS NULL OR (r.due_at <= $4 AND r.status = ANY($5)))
         ORDER BY r.due_at ASC NULLS LAST, r.created_at DESC, r.id LIMIT $6 OFFSET $7",
        counted(SELECT, "FROM refunds r")
    ))
    .bind(&statuses)
    .bind(f.kind.as_deref().filter(|k| !k.is_empty()))
    .bind(f.batch)
    .bind(overdue_by)
    .bind(&open)
    .bind(page.size())
    .bind(page.offset())
    .fetch_all(&ctx.pool)
    .await?;
    Ok(page.wrap(rows, |r| summary(r, now)))
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = AdminRefundLog)]
pub struct RefundLog {
    pub action: String,
    pub admin_email: String,
    pub detail: Option<serde_json::Value>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = AdminRefundDetail)]
pub struct RefundDetail {
    #[serde(flatten)]
    pub summary: RefundSummary,
    /// 운영자 처리 기록 (감사 로그)
    pub logs: Vec<RefundLog>,
    /// 예금주 조회 업체가 없어(수동 모드) 운영자가 직접 확인해 기록한다
    pub holder_manual_mode: bool,
}

async fn one(ctx: &Ctx, id: Uuid) -> PResult<Row> {
    sqlx::query_as(&format!("{SELECT} WHERE r.id = $1"))
        .bind(id)
        .fetch_optional(&ctx.pool)
        .await?
        .ok_or_else(not_found)
}

pub async fn detail(ctx: &Ctx, admin: &AdminUser, id: Uuid) -> PResult<RefundDetail> {
    admin.require(READERS)?;
    let row = one(ctx, id).await?;
    let logs: Vec<RefundLog> = sqlx::query_as(
        "SELECT l.action, u.email AS admin_email, l.detail, l.created_at FROM admin_audit_logs l
         JOIN admin_users u ON u.id = l.admin_user_id
         WHERE l.target_type = 'refund' AND l.target_id = $1 ORDER BY l.id",
    )
    .bind(id.to_string())
    .fetch_all(&ctx.pool)
    .await?;
    Ok(RefundDetail {
        summary: summary(row, Utc::now()),
        logs,
        holder_manual_mode: ctx.ext.accounts.info().provider
            == integrations::bank::manual::PROVIDER,
    })
}

/// 승인 (계좌 환불): 벤더 상태를 다시 조회해 사용됐으면 거절 (BR-42)
pub async fn approve(ctx: &Ctx, admin: &AdminUser, id: Uuid) -> PResult<RefundDetail> {
    admin.require(APPROVERS)?;
    let r = one(ctx, id).await?;
    if r.method != "bank_transfer" || r.status != "requested" {
        return Err(state_error("접수된 계좌 환불만 승인할 수 있어요"));
    }
    let coupon_id = r.coupon_id.ok_or_else(not_found)?;
    let (source, vendor_code, tr_id): (String, Option<String>, Option<String>) = sqlx::query_as(
        "SELECT c.source, v.code, c.vendor_tr_id FROM coupons c JOIN products p ON p.id = c.product_id
         LEFT JOIN vendors v ON v.id = p.vendor_id WHERE c.id = $1",
    )
    .bind(coupon_id)
    .fetch_one(&ctx.pool)
    .await?;
    if let Err(e) = bank_refunds::vendor_used_check(
        ctx,
        coupon_id,
        &source,
        vendor_code.as_deref(),
        tr_id.as_deref(),
        "refund_pending",
    )
    .await
    {
        if matches!(e, ProcessError::Rule(_, "ALREADY_USED", _)) {
            // 쿠폰은 used로 바뀌었다 → 환불은 거절로 닫는다
            close_rejected(ctx, id, "벤더 조회 결과 사용된 쿠폰", None).await?;
            audit(
                ctx,
                admin.id,
                "refund.approve_blocked",
                "refund",
                &id.to_string(),
                json!({ "reason": "vendor_used" }),
            )
            .await?;
        }
        return Err(e);
    }
    let n = sqlx::query(
        "UPDATE refunds SET status = 'approved', approved_by = $2, approved_at = now() WHERE id = $1 AND status = 'requested'",
    )
    .bind(id)
    .bind(admin.id)
    .execute(&ctx.pool)
    .await?
    .rows_affected();
    if n == 0 {
        return Err(state_error("다른 운영자가 먼저 처리했어요"));
    }
    audit(
        ctx,
        admin.id,
        "refund.approve",
        "refund",
        &id.to_string(),
        json!({ "amount": r.refund_amount }),
    )
    .await?;
    detail(ctx, admin, id).await
}

/// 예금주 다시 확인 (업체 장애로 보류됐거나 고객이 계좌를 바꿨을 때)
pub async fn verify_holder(ctx: &Ctx, admin: &AdminUser, id: Uuid) -> PResult<RefundDetail> {
    admin.require(CHECKERS)?;
    let result = bank_refunds::verify_holder(ctx, id).await?;
    audit(
        ctx,
        admin.id,
        "refund.verify_holder",
        "refund",
        &id.to_string(),
        json!({ "result": result }),
    )
    .await?;
    detail(ctx, admin, id).await
}

#[derive(Debug, Clone, serde::Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ManualHolderCheck {
    /// verified · mismatch · not_found
    pub result: String,
    /// 어떻게 확인했는지 (2~200자, 예: 은행 앱 이체 화면 예금주 확인)
    pub memo: String,
}

/// 예금주 직접 확인 기록 (수동 모드, 또는 업체 장애로 확인 대기일 때)
pub async fn record_holder(
    ctx: &Ctx,
    admin: &AdminUser,
    id: Uuid,
    input: &ManualHolderCheck,
) -> PResult<RefundDetail> {
    admin.require(CHECKERS)?;
    let memo = input.memo.trim();
    if !(2..=200).contains(&memo.chars().count()) {
        return Err(ProcessError::rule(
            422,
            "INVALID_MEMO",
            "어떻게 확인했는지 2~200자로 적어 주세요",
        ));
    }
    bank_refunds::record_holder_manually(ctx, id, admin.id, &input.result, memo).await?;
    audit(
        ctx,
        admin.id,
        "refund.holder_manual",
        "refund",
        &id.to_string(),
        json!({ "result": input.result, "memo": memo }),
    )
    .await?;
    detail(ctx, admin, id).await
}

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = AdminRefundAccount)]
pub struct RefundAccount {
    pub bank_code: String,
    pub bank_name: String,
    pub account_no: String,
    pub account_holder: String,
    pub refund_amount: i64,
}

/// 이체할 계좌 원문 보기: 지급 담당만, 승인된 환불만, 사유와 함께 감사 로그
pub async fn reveal_account(
    ctx: &Ctx,
    admin: &AdminUser,
    id: Uuid,
    reason: &str,
) -> PResult<RefundAccount> {
    admin.require(PAYERS)?;
    let reason = check_reason(reason)?;
    let row: Option<(String, i64, Option<String>, Option<Vec<u8>>, Option<String>)> =
        sqlx::query_as(
            "SELECT status, refund_amount, bank_code, account_enc, account_holder FROM refunds WHERE id = $1 AND method = 'bank_transfer'",
        )
        .bind(id)
        .fetch_optional(&ctx.pool)
        .await?;
    let Some((status, amount, Some(bank_code), enc, Some(holder))) = row else {
        return Err(not_found());
    };
    if status != "approved" {
        return Err(state_error("승인된 환불만 계좌를 볼 수 있어요"));
    }
    let enc = enc.ok_or_else(|| state_error("계좌가 이미 파기됐어요"))?;
    let account_no = ctx
        .crypto
        .decrypt_str(&enc)
        .map_err(|e| ProcessError::Other(e.into()))?;
    audit(
        ctx,
        admin.id,
        "refund.reveal_account",
        "refund",
        &id.to_string(),
        json!({ "reason": reason }),
    )
    .await?;
    Ok(RefundAccount {
        bank_name: bank::bank_name(&bank_code).unwrap_or("").into(),
        bank_code,
        account_no,
        account_holder: holder,
        refund_amount: amount,
    })
}

/// 지급 완료: 은행 이체를 마친 뒤 누른다. 원장·주문·쿠폰 반영, 계좌 원문 파기, 구매자 안내(M-08-bank) — 한 트랜잭션
pub async fn mark_paid(ctx: &Ctx, admin: &AdminUser, id: Uuid) -> PResult<RefundDetail> {
    admin.require(PAYERS)?;
    let r = one(ctx, id).await?;
    if r.method != "bank_transfer" || r.status != "approved" {
        return Err(state_error("승인된 계좌 환불만 지급 완료할 수 있어요"));
    }
    if r.holder_check.as_deref() != Some("verified") {
        return Err(ProcessError::rule(
            409,
            "HOLDER_NOT_VERIFIED",
            "예금주 확인이 끝나야 지급할 수 있어요",
        ));
    }
    if r.refund_amount >= bank::DUAL_CONTROL_AMOUNT && r.approved_by_id == Some(admin.id) {
        return Err(ProcessError::rule(
            409,
            "DUAL_CONTROL",
            "10만원 이상은 승인한 운영자와 다른 사람이 지급 완료를 눌러야 해요",
        ));
    }
    let mut tx = ctx.pool.begin().await?;
    let n = sqlx::query(
        "UPDATE refunds SET status = 'completed', completed_at = now(), paid_by = $2,
                account_enc = NULL, account_purged_at = now()
         WHERE id = $1 AND status = 'approved'",
    )
    .bind(id)
    .bind(admin.id)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if n == 0 {
        return Err(state_error("다른 운영자가 먼저 처리했어요"));
    }
    let (order_id,): (Uuid,) = sqlx::query_as("SELECT order_id FROM refunds WHERE id = $1")
        .bind(id)
        .fetch_one(&mut *tx)
        .await?;
    sqlx::query(
        "UPDATE orders SET refunded_total = refunded_total + $2,
                status = CASE WHEN refunded_total + $2 >= total THEN 'refunded' ELSE 'partially_refunded' END
         WHERE id = $1",
    )
    .bind(order_id)
    .bind(r.refund_amount)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "INSERT INTO ledger_entries (coupon_id, order_id, entry_type, amount, refund_id, memo) VALUES ($1, $2, 'bank_refund', $3, $4, $5)",
    )
    .bind(r.coupon_id)
    .bind(order_id)
    .bind(-r.refund_amount)
    .bind(id)
    .bind(format!("{} 환불", kind_label(&r.kind)))
    .execute(&mut *tx)
    .await?;
    if let Some(coupon_id) = r.coupon_id {
        let n = sqlx::query(
            "UPDATE coupons SET status = 'refunded' WHERE id = $1 AND status = 'refund_pending'",
        )
        .bind(coupon_id)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        if n == 1 {
            sqlx::query(
                "INSERT INTO coupon_events (coupon_id, from_status, to_status, actor_type, actor_id, reason) VALUES ($1, 'refund_pending', 'refunded', 'admin', $2, 'refund_completed')",
            )
            .bind(coupon_id)
            .bind(admin.id)
            .execute(&mut *tx)
            .await?;
        }
    }
    notifications::enqueue_refund_message(&mut tx, id, "M-08-bank", "1").await?;
    tx.commit().await?;
    audit(
        ctx,
        admin.id,
        "refund.paid",
        "refund",
        &id.to_string(),
        json!({ "amount": r.refund_amount }),
    )
    .await?;
    detail(ctx, admin, id).await
}

fn kind_label(kind: &str) -> &'static str {
    match kind {
        "after_expiry" => "만료 후",
        "withdrawal_7d" => "청약철회",
        "merchant_unavailable" => "사용 불가",
        _ => "기타",
    }
}

/// 환불을 거절로 닫는다: 쿠폰을 신청 전 상태로(만료 후 → expired, 청약철회 → active), 계좌 파기, 구매자 안내
async fn close_rejected(ctx: &Ctx, id: Uuid, reason: &str, admin_id: Option<Uuid>) -> PResult<()> {
    let mut tx = ctx.pool.begin().await?;
    let row: Option<(String, Option<Uuid>, String)> = sqlx::query_as(
        "UPDATE refunds SET status = 'rejected', reject_reason = $2, account_enc = NULL,
                account_purged_at = CASE WHEN method = 'bank_transfer' THEN now() END
         WHERE id = $1 AND status IN ('requested','approved','needs_review')
         RETURNING kind, coupon_id, method",
    )
    .bind(id)
    .bind(reason)
    .fetch_optional(&mut *tx)
    .await?;
    let Some((kind, coupon_id, _)) = row else {
        return Err(state_error("거절할 수 없는 상태예요"));
    };
    let back = match kind.as_str() {
        "after_expiry" => Some("expired"),
        "withdrawal_7d" => Some("active"),
        _ => None,
    };
    if let (Some(coupon_id), Some(back)) = (coupon_id, back) {
        let n = sqlx::query(
            "UPDATE coupons SET status = $2 WHERE id = $1 AND status = 'refund_pending'",
        )
        .bind(coupon_id)
        .bind(back)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        if n == 1 {
            sqlx::query(
                "INSERT INTO coupon_events (coupon_id, from_status, to_status, actor_type, actor_id, reason) VALUES ($1, 'refund_pending', $2, $3, $4, 'refund_rejected')",
            )
            .bind(coupon_id)
            .bind(back)
            .bind(if admin_id.is_some() { "admin" } else { "system" })
            .bind(admin_id)
            .execute(&mut *tx)
            .await?;
        }
    }
    notifications::enqueue_refund_message(&mut tx, id, "M-08-reject", "1").await?;
    tx.commit().await?;
    Ok(())
}

/// 거절 (사유는 구매자에게도 문자로 간다)
pub async fn reject(ctx: &Ctx, admin: &AdminUser, id: Uuid, reason: &str) -> PResult<RefundDetail> {
    admin.require(APPROVERS)?;
    let reason = check_reason(reason)?;
    let r = one(ctx, id).await?;
    if r.status == "approved" && r.method == "pg_cancel" {
        return Err(state_error("카드 취소가 진행 중인 환불은 거절할 수 없어요"));
    }
    close_rejected(ctx, id, &reason, Some(admin.id)).await?;
    audit(
        ctx,
        admin.id,
        "refund.reject",
        "refund",
        &id.to_string(),
        json!({ "reason": reason }),
    )
    .await?;
    detail(ctx, admin, id).await
}

#[derive(Debug, Clone, Copy, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ResolveAction {
    /// 실패한 단계(벤더 취소 또는 카드 취소)를 다시 시도
    Retry,
    /// 벤더 관리 화면에서 취소된 것을 확인함 → 카드 취소로 넘어감
    VendorCancelled,
}

/// needs_review 판단 (BR-40: 벤더 취소 기술 실패, PG 취소 실패). 거절은 `reject`로
pub async fn resolve(
    ctx: &Ctx,
    admin: &AdminUser,
    id: Uuid,
    action: ResolveAction,
    reason: &str,
) -> PResult<RefundDetail> {
    admin.require(APPROVERS)?;
    let reason = check_reason(reason)?;
    let r = one(ctx, id).await?;
    if r.status != "needs_review" {
        return Err(state_error("확인 필요 상태만 판단할 수 있어요"));
    }
    let vendor_failed = r.vendor_cancel == "failed_error";
    let mut tx = ctx.pool.begin().await?;
    let topic = match (action, vendor_failed) {
        (ResolveAction::Retry, true) => {
            sqlx::query("UPDATE refunds SET status = 'vendor_cancelling', vendor_cancel = 'pending' WHERE id = $1")
                .bind(id)
                .execute(&mut *tx)
                .await?;
            Topic::VendorCancel
        }
        (ResolveAction::VendorCancelled, true) => {
            sqlx::query(
                "UPDATE refunds SET status = 'approved', vendor_cancel = 'succeeded' WHERE id = $1",
            )
            .bind(id)
            .execute(&mut *tx)
            .await?;
            super::coupons::record_vendor_recovery(&mut tx, id).await?;
            Topic::PaymentCancel
        }
        (ResolveAction::Retry, false) if r.method == "pg_cancel" => {
            sqlx::query("UPDATE refunds SET status = 'approved' WHERE id = $1")
                .bind(id)
                .execute(&mut *tx)
                .await?;
            Topic::PaymentCancel
        }
        _ => {
            return Err(state_error("이 환불에는 맞지 않는 처리예요"));
        }
    };
    outbox::enqueue(&mut *tx, topic, id, json!({ "refundId": id })).await?;
    tx.commit().await?;
    audit(
        ctx,
        admin.id,
        "refund.resolve",
        "refund",
        &id.to_string(),
        json!({ "action": action_name(action), "reason": reason }),
    )
    .await?;
    detail(ctx, admin, id).await
}

fn action_name(a: ResolveAction) -> &'static str {
    match a {
        ResolveAction::Retry => "retry",
        ResolveAction::VendorCancelled => "vendor_cancelled",
    }
}
