//! 가맹점 월 정산 (BR-60·61, F-807, 05-api §4 정산).
//! - 생성(재무): 끝난 달(KST)만. 그 달에 **사용된 직접 발행 쿠폰**을 가맹점별로 묶어 draft를 만든다.
//!   벤더 쿠폰은 벤더와 따로 정산하므로 넣지 않는다. 쿠폰 하나는 한 번만(items.coupon_id UNIQUE),
//!   같은 가맹점의 기간은 겹치지 않는다(EXCLUDE). draft는 다시 만들면 새로 계산하고, 확정·지급된 정산은 건드리지 않는다
//! - 금액은 판매가(order_items.unit_price) — 할인은 우리 부담이라 가맹점 정산에 반영하지 않는다
//! - 수수료 = 총액 × 수수료율(생성 시점 값을 남김), 원 미만 버림. 쿠폰별로 비례 배분해 합을 맞춘다
//! - 확정(재무): 가맹점 정산 계좌가 있어야 한다(예금주 확인 후 등록). 계좌는 은행·끝 4자리를 스냅샷
//! - 지급 완료(재무): **확정한 사람과 다른 사람**만. 원장 merchant_payout(−지급액)을 쿠폰마다 기록
//! - CSV: 정산 명세(쿠폰별), 이체 목록(확정분, 계좌 원문 — 재무만, 감사 로그)
use super::admin_auth::{audit, AdminUser, Role};
use super::paging::{Page, PageParams};
use super::partner_auth::MerchantUser;
use super::{Ctx, PResult, ProcessError};
use chrono::{DateTime, Duration, NaiveDate, Utc};
use domain::{bank, settlement};
use integrations::bank::{HolderQuery, HolderResult};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::BTreeMap;
use uuid::Uuid;

const READERS: &[Role] = &[Role::Finance, Role::Ops, Role::Viewer];
const FINANCE: &[Role] = &[Role::Finance];

fn not_found() -> ProcessError {
    ProcessError::rule(404, "NOT_FOUND", "정산을 찾을 수 없어요")
}

fn state_error(msg: &str) -> ProcessError {
    ProcessError::rule(409, "SETTLEMENT_STATE", msg.to_string())
}

// ── 정산 계좌 ──

#[derive(Debug, Clone, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SettleAccountInput {
    /// 은행 코드 3자리
    pub bank_code: String,
    pub account: String,
    /// 예금주 (사업자명)
    pub holder: String,
    /// 예금주 조회 업체가 없을 때(수동 모드): 통장 사본 등으로 직접 확인했음
    #[serde(default)]
    pub manual_confirmed: bool,
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SettleAccountView {
    pub bank_code: String,
    pub bank_name: String,
    pub account_masked: String,
    pub holder: String,
    /// 예금주 확인·등록 시각 (= 마지막 변경 시각)
    pub verified_at: DateTime<Utc>,
    /// 마지막으로 바꾼 운영자
    pub changed_by: Option<String>,
    /// api(조회 업체) · manual(운영자가 직접 확인)
    pub holder_check: Option<String>,
}

/// 계좌를 바꾼 사람이 그 가맹점 정산을 확정하지 못하는 시간
pub const SELF_CONFIRM_BLOCK_HOURS: i64 = 24;

/// 가맹점 정산 계좌 (없으면 None)
pub async fn settle_account(
    ctx: &Ctx,
    admin: &AdminUser,
    merchant_id: Uuid,
) -> PResult<Option<SettleAccountView>> {
    admin.require(READERS)?;
    account_view(ctx, merchant_id).await
}

async fn account_view(ctx: &Ctx, merchant_id: Uuid) -> PResult<Option<SettleAccountView>> {
    #[allow(clippy::type_complexity)]
    let row: Option<(Option<String>, Option<String>, Option<String>, Option<DateTime<Utc>>, Option<String>, Option<String>)> =
        sqlx::query_as(
            "SELECT m.settle_bank_code, m.settle_account_masked, m.settle_holder, m.settle_verified_at, a.email::text, m.settle_holder_check
             FROM merchants m LEFT JOIN admin_users a ON a.id = m.settle_changed_by WHERE m.id = $1",
        )
        .bind(merchant_id)
        .fetch_optional(&ctx.pool)
        .await?;
    let Some(row) = row else {
        return Err(ProcessError::rule(
            404,
            "NOT_FOUND",
            "가맹점을 찾을 수 없어요",
        ));
    };
    Ok(match row {
        (Some(code), Some(masked), Some(holder), Some(at), changed_by, holder_check) => {
            Some(SettleAccountView {
                bank_name: bank::bank_name(&code).unwrap_or("").to_string(),
                bank_code: code,
                account_masked: masked,
                holder,
                verified_at: at,
                changed_by,
                holder_check,
            })
        }
        _ => None,
    })
}

/// 정산 계좌 등록·변경 (재무). 예금주가 맞아야 저장한다. 원문은 암호화, 감사 로그에는 끝 4자리만
pub async fn set_settle_account(
    ctx: &Ctx,
    admin: &AdminUser,
    merchant_id: Uuid,
    input: &SettleAccountInput,
) -> PResult<SettleAccountView> {
    admin.require(FINANCE)?;
    if bank::bank_name(&input.bank_code).is_none() {
        return Err(ProcessError::rule(
            422,
            "INVALID_BANK",
            "은행을 다시 골라 주세요",
        ));
    }
    let digits = bank::normalize_account(&input.account).ok_or_else(|| {
        ProcessError::rule(422, "INVALID_ACCOUNT", "계좌번호를 다시 확인해 주세요")
    })?;
    let holder = input.holder.trim().to_string();
    if holder.chars().count() < 2 || holder.chars().count() > 40 {
        return Err(ProcessError::rule(
            422,
            "INVALID_HOLDER",
            "예금주를 2~40자로 적어 주세요",
        ));
    }
    let key = hex::encode(
        &ctx.crypto
            .hash(&format!("settle:{}:{digits}:{holder}", input.bank_code))[..8],
    );
    let result = ctx
        .ext
        .accounts
        .verify_holder(&HolderQuery {
            bank_code: input.bank_code.clone(),
            account_no: digits.clone(),
            holder_name: holder.clone(),
            idempotency_key: format!("{merchant_id}:{key}"),
        })
        .await;
    let how = match result {
        Ok(HolderResult::Matched) => "api",
        Ok(HolderResult::Mismatch) => {
            return Err(ProcessError::rule(
                422,
                "HOLDER_MISMATCH",
                "예금주가 계좌와 맞지 않아요",
            ))
        }
        Ok(HolderResult::AccountNotFound) => {
            return Err(ProcessError::rule(
                422,
                "ACCOUNT_NOT_FOUND",
                "없는 계좌예요",
            ))
        }
        // 조회 업체 계약 전(수동 모드): 통장 사본 등으로 직접 확인했다고 표시해야 저장한다
        Err(e) if e.code == integrations::bank::manual::MANUAL_REQUIRED => {
            if !input.manual_confirmed {
                return Err(ProcessError::rule(
                    422,
                    "MANUAL_CHECK_REQUIRED",
                    "예금주 조회 업체가 없어요. 통장 사본으로 예금주를 확인한 뒤 '직접 확인했어요'를 체크해 주세요",
                ));
            }
            "manual"
        }
        Err(e) => return Err(e.into()),
    };
    let masked = bank::mask_account(&digits);
    let n = sqlx::query(
        "UPDATE merchants SET settle_bank_enc = $2, settle_bank_code = $3, settle_account_masked = $4,
                settle_holder = $5, settle_verified_at = now(), settle_changed_by = $6, settle_holder_check = $7 WHERE id = $1",
    )
    .bind(merchant_id)
    .bind(ctx.crypto.encrypt_str(&digits))
    .bind(&input.bank_code)
    .bind(&masked)
    .bind(&holder)
    .bind(admin.id)
    .bind(how)
    .execute(&ctx.pool)
    .await?
    .rows_affected();
    if n == 0 {
        return Err(ProcessError::rule(
            404,
            "NOT_FOUND",
            "가맹점을 찾을 수 없어요",
        ));
    }
    audit(
        ctx,
        admin.id,
        "merchant.settle_account",
        "merchant",
        &merchant_id.to_string(),
        json!({ "bankCode": input.bank_code, "accountMasked": masked, "holder": holder, "holderCheck": how }),
    )
    .await?;
    account_view(ctx, merchant_id).await?.ok_or_else(not_found)
}

// ── 정산 ──

#[derive(Debug, Clone, Serialize, sqlx::FromRow, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SettlementSummary {
    pub id: Uuid,
    pub merchant_id: Uuid,
    pub merchant_name: String,
    pub period_start: NaiveDate,
    pub period_end: NaiveDate,
    pub used_count: i32,
    pub gross_amount: i64,
    /// 생성 시점 수수료율
    pub commission_bps: i32,
    pub commission: i64,
    pub payout_amount: i64,
    /// draft · confirmed · paid
    pub status: String,
    /// 확정 때 남긴 계좌 (은행 이름·끝 4자리)
    pub bank_name: Option<String>,
    pub account_masked: Option<String>,
    /// 가맹점에 정산 계좌가 등록돼 있는지 (확정 가능 여부)
    pub has_settle_account: bool,
    /// 가맹점 정산 계좌를 마지막으로 바꾼 시각·운영자 (작성 중 정산에서 최근 변경 경고)
    pub account_changed_at: Option<DateTime<Utc>>,
    pub account_changed_by: Option<String>,
    pub confirmed_by: Option<String>,
    pub confirmed_at: Option<DateTime<Utc>>,
    pub paid_by: Option<String>,
    pub paid_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    /// 이월 쿠폰 수 (정산 기간 전에 사용, 늦게 확인)
    pub carried_count: i64,
    /// 직접 계약 숙소 예약 건수 (`used_count`에 포함, BR-105)
    pub booking_count: i64,
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SettlementItem {
    /// coupon · booking
    pub kind: String,
    pub coupon_id: Option<Uuid>,
    pub booking_id: Option<Uuid>,
    pub booking_no: Option<String>,
    /// 상품명 (예약은 숙소 · 객실)
    pub product_name: String,
    /// 쿠폰 사용 시각 또는 예약 이용 완료 시각
    pub used_at: DateTime<Utc>,
    /// 판매가 (예약은 결제 금액 − 환불)
    pub amount: i64,
    pub commission: i64,
    pub payout: i64,
    /// 정산 기간 전에 사용됐는데 그 달 정산이 끝난 뒤 확인돼 이번 정산에 넣은 쿠폰 (이월)
    pub carried_over: bool,
}

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SettlementDetail {
    #[serde(flatten)]
    pub summary: SettlementSummary,
    pub items: Vec<SettlementItem>,
}

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct GenerateResult {
    pub month: String,
    /// 새로 만든 draft
    pub created: i64,
    /// 다시 계산한 draft
    pub regenerated: i64,
    /// 이미 확정·지급돼 건드리지 않은 가맹점
    pub locked: i64,
    /// 쿠폰이 없어져 지운 draft
    pub removed: i64,
    /// 지난달 이전에 사용됐지만 늦게 확인돼 이번 달로 이월한 쿠폰 수
    pub carried_over: i64,
    pub settlements: Vec<SettlementSummary>,
}

#[derive(Debug, Clone, Default, Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub struct SettlementFilter {
    /// YYYY-MM
    pub month: Option<String>,
    /// draft · confirmed · paid
    pub status: Option<String>,
    pub merchant: Option<Uuid>,
}

const SELECT: &str = "SELECT s.id, s.merchant_id, m.name AS merchant_name, s.period_start, s.period_end, s.used_count,
        s.gross_amount, s.commission_bps, s.commission, s.payout_amount, s.status,
        NULL::text AS bank_name, s.account_masked, (m.settle_bank_code IS NOT NULL) AS has_settle_account,
        m.settle_verified_at AS account_changed_at, cha.email::text AS account_changed_by,
        ca.email::text AS confirmed_by, s.confirmed_at, pa.email::text AS paid_by, s.paid_at, s.created_at, s.bank_code,
        (SELECT count(*) FROM merchant_settlement_items ci
          WHERE ci.settlement_id = s.id AND ci.used_at < (s.period_start::timestamp AT TIME ZONE 'Asia/Seoul')) AS carried_count,
        (SELECT count(*) FROM merchant_settlement_items bi WHERE bi.settlement_id = s.id AND bi.booking_id IS NOT NULL) AS booking_count
   FROM merchant_settlements s JOIN merchants m ON m.id = s.merchant_id
   LEFT JOIN admin_users ca ON ca.id = s.confirmed_by LEFT JOIN admin_users pa ON pa.id = s.paid_by
   LEFT JOIN admin_users cha ON cha.id = m.settle_changed_by";

#[derive(sqlx::FromRow)]
struct Row {
    #[sqlx(flatten)]
    s: SettlementSummary,
    bank_code: Option<String>,
}

fn finish(r: Row) -> SettlementSummary {
    let mut s = r.s;
    s.bank_name = r
        .bank_code
        .as_deref()
        .and_then(bank::bank_name)
        .map(str::to_string);
    s
}

fn parse_month(month: &str) -> PResult<(NaiveDate, NaiveDate)> {
    settlement::month_bounds(month)
        .ok_or_else(|| ProcessError::rule(422, "INVALID_MONTH", "월을 YYYY-MM으로 적어 주세요"))
}

/// KST 날짜 0시 → UTC
fn kst_midnight(d: NaiveDate) -> DateTime<Utc> {
    (d.and_hms_opt(0, 0, 0).unwrap() - Duration::hours(9)).and_utc()
}

/// 정산 목록 한 쪽 + 조건 전체 합계 (화면 위 합계 줄)
#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SettlementList {
    pub items: Vec<SettlementSummary>,
    pub page: i64,
    pub size: i64,
    pub total: i64,
    /// 사용 쿠폰 수 합계
    pub used_count: i64,
    pub gross_amount: i64,
    pub commission: i64,
    pub payout_amount: i64,
    /// 확정(이체 대기) 건수
    pub confirmed_count: i64,
}

#[derive(sqlx::FromRow)]
struct ListRow {
    #[sqlx(flatten)]
    r: Row,
    total: i64,
    sum_used: i64,
    sum_gross: i64,
    sum_commission: i64,
    sum_payout: i64,
    confirmed_count: i64,
}

/// 정산 목록: 최근 달·가맹점 이름 순, 쪽 나눔
pub async fn list(
    ctx: &Ctx,
    admin: &AdminUser,
    f: &SettlementFilter,
    page: &PageParams,
) -> PResult<SettlementList> {
    admin.require(READERS)?;
    let start = match f.month.as_deref().filter(|m| !m.is_empty()) {
        Some(m) => Some(parse_month(m)?.0),
        None => None,
    };
    let select = SELECT.replacen(
        "FROM merchant_settlements s",
        ", count(*) OVER () AS total, (sum(s.used_count) OVER ())::bigint AS sum_used,
           (sum(s.gross_amount) OVER ())::bigint AS sum_gross,
           (sum(s.commission) OVER ())::bigint AS sum_commission, (sum(s.payout_amount) OVER ())::bigint AS sum_payout,
           count(*) FILTER (WHERE s.status = 'confirmed') OVER () AS confirmed_count
         FROM merchant_settlements s",
        1,
    );
    let rows: Vec<ListRow> = sqlx::query_as(&format!(
        "{select} WHERE ($1::date IS NULL OR s.period_start = $1) AND ($2::text IS NULL OR s.status = $2)
           AND ($3::uuid IS NULL OR s.merchant_id = $3)
         ORDER BY s.period_start DESC, m.name, s.id LIMIT $4 OFFSET $5"
    ))
    .bind(start)
    .bind(f.status.as_deref().filter(|s| !s.is_empty()))
    .bind(f.merchant)
    .bind(page.size())
    .bind(page.offset())
    .fetch_all(&ctx.pool)
    .await?;
    let head = rows.first();
    let pick = |g: fn(&ListRow) -> i64| head.map(g).unwrap_or(0);
    Ok(SettlementList {
        total: pick(|r| r.total),
        used_count: pick(|r| r.sum_used),
        gross_amount: pick(|r| r.sum_gross),
        commission: pick(|r| r.sum_commission),
        payout_amount: pick(|r| r.sum_payout),
        confirmed_count: pick(|r| r.confirmed_count),
        page: page.page(),
        size: page.size(),
        items: rows.into_iter().map(|l| finish(l.r)).collect(),
    })
}

async fn one(ctx: &Ctx, id: Uuid) -> PResult<SettlementSummary> {
    let r: Row = sqlx::query_as(&format!("{SELECT} WHERE s.id = $1"))
        .bind(id)
        .fetch_optional(&ctx.pool)
        .await?
        .ok_or_else(not_found)?;
    Ok(finish(r))
}

async fn items(ctx: &Ctx, id: Uuid) -> PResult<Vec<SettlementItem>> {
    Ok(sqlx::query_as(
        "SELECT CASE WHEN i.booking_id IS NULL THEN 'coupon' ELSE 'booking' END AS kind, i.coupon_id, i.booking_id,
                b.booking_no, COALESCE(oi.product_name, b.item_name || ' · ' || b.option_name) AS product_name,
                i.used_at, i.amount, i.commission, i.amount - i.commission AS payout,
                i.used_at < (s.period_start::timestamp AT TIME ZONE 'Asia/Seoul') AS carried_over
         FROM merchant_settlement_items i JOIN merchant_settlements s ON s.id = i.settlement_id
         LEFT JOIN coupons c ON c.id = i.coupon_id LEFT JOIN order_items oi ON oi.id = c.order_item_id
         LEFT JOIN bookings b ON b.id = i.booking_id
         WHERE i.settlement_id = $1 ORDER BY i.used_at, i.id",
    )
    .bind(id)
    .fetch_all(&ctx.pool)
    .await?)
}

pub async fn detail(ctx: &Ctx, admin: &AdminUser, id: Uuid) -> PResult<SettlementDetail> {
    admin.require(READERS)?;
    Ok(SettlementDetail {
        summary: one(ctx, id).await?,
        items: items(ctx, id).await?,
    })
}

/// 월 정산 생성 (재무). `now`는 끝난 달인지 판단하는 기준 (테스트에서 고정)
pub async fn generate(
    ctx: &Ctx,
    admin: &AdminUser,
    month: &str,
    now: DateTime<Utc>,
) -> PResult<GenerateResult> {
    admin.require(FINANCE)?;
    let (start, end) = parse_month(month)?;
    if !settlement::month_closed(end, domain::time::kst_date(now)) {
        return Err(ProcessError::rule(
            422,
            "MONTH_NOT_CLOSED",
            "끝난 달만 정산할 수 있어요",
        ));
    }
    let from = kst_midnight(start);
    let to = kst_midnight(end + Duration::days(1));
    let mut tx = ctx.pool.begin().await?;
    // 정산 생성은 한 번에 하나만: 이월 쿠폰을 두 달이 동시에 가져가지 않게 (달마다가 아니라 전체 잠금)
    sqlx::query("SELECT pg_advisory_xact_lock(hashtext($1))")
        .bind("settlement:generate")
        .execute(&mut *tx)
        .await?;
    // 이 달의 draft는 지우고 다시 계산한다 (확정·지급분은 그대로)
    let drafts: Vec<(Uuid, Uuid)> = sqlx::query_as(
        "SELECT id, merchant_id FROM merchant_settlements WHERE period_start = $1 AND period_end = $2 AND status = 'draft'",
    )
    .bind(start)
    .bind(end)
    .fetch_all(&mut *tx)
    .await?;
    let draft_ids: Vec<Uuid> = drafts.iter().map(|d| d.0).collect();
    sqlx::query("DELETE FROM merchant_settlement_items WHERE settlement_id = ANY($1)")
        .bind(&draft_ids)
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM merchant_settlements WHERE id = ANY($1)")
        .bind(&draft_ids)
        .execute(&mut *tx)
        .await?;
    let locked: Vec<(Uuid,)> = sqlx::query_as(
        "SELECT merchant_id FROM merchant_settlements WHERE period_start = $1 AND period_end = $2 AND status <> 'draft'",
    )
    .bind(start)
    .bind(end)
    .fetch_all(&mut *tx)
    .await?;
    let locked: std::collections::HashSet<Uuid> = locked.into_iter().map(|r| r.0).collect();

    // 정산할 항목 (아직 어느 정산에도 없는 것):
    // - 사용 확인된 직접 발행 쿠폰 (판매가)
    // - 직접 계약 숙소의 이용 완료·노쇼 예약 (결제 금액 − 환불, BR-105). 기준 시각은 이용 완료 시각
    // 이 달 것과, 이전 달 것인데 늦게 확인돼 아직 정산되지 않은 것(이월).
    // 이월은 그 가맹점의 그 달 정산이 작성 중이면 하지 않는다: 그 draft를 다시 만들 때 들어간다
    let rows: Vec<(Option<Uuid>, Option<Uuid>, Uuid, i64, DateTime<Utc>)> = sqlx::query_as(
        "WITH due AS (
           SELECT c.id AS coupon_id, NULL::uuid AS booking_id, x.merchant_id, oi.unit_price::bigint AS amount, c.used_at AS at
           FROM coupons c JOIN products p ON p.id = c.product_id JOIN order_items oi ON oi.id = c.order_item_id
           CROSS JOIN LATERAL (SELECT COALESCE(c.used_merchant_id, p.merchant_id) AS merchant_id) x
           WHERE c.source = 'direct' AND c.status = 'used' AND x.merchant_id IS NOT NULL
             AND NOT EXISTS (SELECT 1 FROM merchant_settlement_items i WHERE i.coupon_id = c.id)
           UNION ALL
           SELECT NULL, b.id, sp.merchant_id,
                  (b.amount - COALESCE((SELECT sum(r.refund_amount) FROM refunds r
                                        WHERE r.booking_id = b.id AND r.status = 'completed'), 0))::bigint,
                  COALESCE(b.completed_at, b.end_at)
           FROM bookings b JOIN suppliers sp ON sp.id = b.supplier_id
           WHERE sp.mode = 'direct' AND b.status IN ('completed', 'no_show')
             AND NOT EXISTS (SELECT 1 FROM merchant_settlement_items i WHERE i.booking_id = b.id)
         )
         SELECT coupon_id, booking_id, merchant_id, amount, at FROM due
         WHERE at < $2 AND amount > 0
           AND (at >= $1 OR NOT EXISTS (
                 SELECT 1 FROM merchant_settlements d
                  WHERE d.merchant_id = due.merchant_id AND d.status = 'draft'
                    AND d.period_start = date_trunc('month', due.at AT TIME ZONE 'Asia/Seoul')::date))
         ORDER BY at, coupon_id, booking_id",
    )
    .bind(from)
    .bind(to)
    .fetch_all(&mut *tx)
    .await?;
    type Item = (Option<Uuid>, Option<Uuid>, i64, DateTime<Utc>);
    let mut by_merchant: BTreeMap<Uuid, Vec<Item>> = BTreeMap::new();
    for (coupon, booking, merchant, amount, at) in rows {
        by_merchant
            .entry(merchant)
            .or_default()
            .push((coupon, booking, amount, at));
    }
    let previous: std::collections::HashSet<Uuid> = drafts.iter().map(|d| d.1).collect();
    let (mut created, mut regenerated, mut locked_n) = (0i64, 0i64, 0i64);
    let mut ids = vec![];
    let mut carried = 0i64;
    for (merchant_id, coupons) in &by_merchant {
        if locked.contains(merchant_id) {
            locked_n += 1;
            continue;
        }
        carried += coupons.iter().filter(|c| c.3 < from).count() as i64;
        let (bps,): (i32,) = sqlx::query_as("SELECT commission_bps FROM merchants WHERE id = $1")
            .bind(merchant_id)
            .fetch_one(&mut *tx)
            .await?;
        let amounts: Vec<i64> = coupons.iter().map(|c| c.2).collect();
        let gross: i64 = amounts.iter().sum();
        let (commission, parts) = settlement::split_commission(&amounts, bps);
        let id = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO merchant_settlements (id, merchant_id, period_start, period_end, used_count, gross_amount, commission,
                                               payout_amount, status, commission_bps, generated_by)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, 'draft', $9, $10)",
        )
        .bind(id)
        .bind(merchant_id)
        .bind(start)
        .bind(end)
        .bind(coupons.len() as i32)
        .bind(gross)
        .bind(commission)
        .bind(gross - commission)
        .bind(bps)
        .bind(admin.id)
        .execute(&mut *tx)
        .await?;
        for ((coupon, booking, amount, used_at), c) in coupons.iter().zip(parts) {
            sqlx::query(
                "INSERT INTO merchant_settlement_items (settlement_id, coupon_id, booking_id, amount, commission, used_at)
                 VALUES ($1, $2, $3, $4, $5, $6)",
            )
            .bind(id)
            .bind(coupon)
            .bind(booking)
            .bind(amount)
            .bind(c)
            .bind(used_at)
            .execute(&mut *tx)
            .await?;
        }
        if previous.contains(merchant_id) {
            regenerated += 1;
        } else {
            created += 1;
        }
        ids.push(id);
    }
    let removed = previous
        .iter()
        .filter(|m| !by_merchant.contains_key(m))
        .count() as i64;
    tx.commit().await?;
    audit(
        ctx,
        admin.id,
        "settlement.generate",
        "settlement_month",
        month,
        json!({ "created": created, "regenerated": regenerated, "locked": locked_n, "removed": removed, "carriedOver": carried }),
    )
    .await?;
    let mut settlements = vec![];
    for id in ids {
        settlements.push(one(ctx, id).await?);
    }
    Ok(GenerateResult {
        month: month.to_string(),
        created,
        regenerated,
        locked: locked_n,
        removed,
        carried_over: carried,
        settlements,
    })
}

/// 확정 (재무): 정산 계좌를 스냅샷한다. 계좌가 없으면 409 NO_SETTLE_ACCOUNT
pub async fn confirm(ctx: &Ctx, admin: &AdminUser, id: Uuid) -> PResult<SettlementDetail> {
    admin.require(FINANCE)?;
    let mut tx = ctx.pool.begin().await?;
    // 가맹점 행도 잠가 확정하는 동안 계좌가 바뀌지 않게
    #[allow(clippy::type_complexity)]
    let row: Option<(String, Option<String>, Option<String>, Option<Vec<u8>>, Option<String>, bool)> = sqlx::query_as(
        "SELECT s.status, m.settle_bank_code, m.settle_account_masked, m.settle_bank_enc, m.settle_holder,
                (m.settle_changed_by = $2 AND m.settle_verified_at > now() - make_interval(hours => $3)) IS TRUE
         FROM merchant_settlements s JOIN merchants m ON m.id = s.merchant_id WHERE s.id = $1 FOR UPDATE",
    )
    .bind(id)
    .bind(admin.id)
    .bind(SELF_CONFIRM_BLOCK_HOURS as i32)
    .fetch_optional(&mut *tx)
    .await?;
    let (status, code, masked, enc, holder, changed_by_me) = row.ok_or_else(not_found)?;
    if status != "draft" {
        return Err(state_error("작성 중인 정산만 확정할 수 있어요"));
    }
    let (Some(code), Some(masked), Some(enc), Some(holder)) = (code, masked, enc, holder) else {
        return Err(ProcessError::rule(
            409,
            "NO_SETTLE_ACCOUNT",
            "가맹점 정산 계좌를 먼저 등록해 주세요",
        ));
    };
    if changed_by_me {
        return Err(ProcessError::rule(
            409,
            "ACCOUNT_CHANGED_BY_SELF",
            "정산 계좌를 직접 바꾼 지 24시간이 안 돼 확정할 수 없어요. 다른 재무 담당이 계좌를 확인하고 확정해 주세요",
        ));
    }
    sqlx::query(
        "UPDATE merchant_settlements SET status = 'confirmed', confirmed_by = $2, confirmed_at = now(), bank_code = $3, account_masked = $4,
                account_enc = $5, account_holder = $6
         WHERE id = $1",
    )
    .bind(id)
    .bind(admin.id)
    .bind(&code)
    .bind(&masked)
    .bind(&enc)
    .bind(&holder)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    audit(
        ctx,
        admin.id,
        "settlement.confirm",
        "settlement",
        &id.to_string(),
        json!({ "accountMasked": masked }),
    )
    .await?;
    detail(ctx, admin, id).await
}

/// 지급 완료 (재무, 확정자와 다른 사람). 원장 merchant_payout을 쿠폰마다 남긴다
pub async fn mark_paid(ctx: &Ctx, admin: &AdminUser, id: Uuid) -> PResult<SettlementDetail> {
    admin.require(FINANCE)?;
    let mut tx = ctx.pool.begin().await?;
    let row: Option<(String, Option<Uuid>, i64)> = sqlx::query_as(
        "SELECT status, confirmed_by, payout_amount FROM merchant_settlements WHERE id = $1 FOR UPDATE",
    )
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?;
    let (status, confirmed_by, payout) = row.ok_or_else(not_found)?;
    if status != "confirmed" {
        return Err(state_error("확정된 정산만 지급 완료로 바꿀 수 있어요"));
    }
    if confirmed_by == Some(admin.id) {
        return Err(ProcessError::rule(
            409,
            "SAME_ADMIN",
            "확정한 사람과 다른 사람이 지급 완료를 눌러야 해요",
        ));
    }
    sqlx::query(
        "INSERT INTO ledger_entries (coupon_id, booking_id, order_id, entry_type, amount, settlement_id, memo)
         SELECT i.coupon_id, i.booking_id, COALESCE(oi.order_id, b.order_id), 'merchant_payout', -(i.amount - i.commission),
                i.settlement_id, '가맹점 정산 지급'
         FROM merchant_settlement_items i
         LEFT JOIN coupons c ON c.id = i.coupon_id LEFT JOIN order_items oi ON oi.id = c.order_item_id
         LEFT JOIN bookings b ON b.id = i.booking_id
         WHERE i.settlement_id = $1",
    )
    .bind(id)
    .execute(&mut *tx)
    .await?;
    sqlx::query("UPDATE merchant_settlements SET status = 'paid', paid_by = $2, paid_at = now() WHERE id = $1")
        .bind(id)
        .bind(admin.id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    audit(
        ctx,
        admin.id,
        "settlement.paid",
        "settlement",
        &id.to_string(),
        json!({ "payoutAmount": payout }),
    )
    .await?;
    detail(ctx, admin, id).await
}

// ── CSV ──

/// CSV 칸: 따옴표 처리 + 수식으로 읽히는 첫 글자 막기
fn cell(s: &str) -> String {
    let s = if s.starts_with(['=', '+', '-', '@']) {
        format!("'{s}")
    } else {
        s.to_string()
    };
    if s.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s
    }
}

fn line(cells: &[String]) -> String {
    let mut l = cells.iter().map(|c| cell(c)).collect::<Vec<_>>().join(",");
    l.push_str("\r\n");
    l
}

fn kst_str(t: DateTime<Utc>) -> String {
    domain::time::to_kst(t).format("%Y-%m-%d %H:%M").to_string()
}

/// 정산 명세 CSV (쿠폰별). 개인정보 없음
pub async fn items_csv(ctx: &Ctx, admin: &AdminUser, id: Uuid) -> PResult<(String, String)> {
    Ok(csv_of(&detail(ctx, admin, id).await?))
}

fn csv_of(d: &SettlementDetail) -> (String, String) {
    let s = &d.summary;
    let mut out = line(&[
        "가맹점".into(),
        s.merchant_name.clone(),
        "기간".into(),
        format!("{} ~ {}", s.period_start, s.period_end),
        "수수료율".into(),
        format!("{}%", f64::from(s.commission_bps) / 100.0),
    ]);
    out += &line(&[
        "쿠폰·예약".into(),
        "상품".into(),
        "사용·이용 완료(KST)".into(),
        "판매가".into(),
        "수수료".into(),
        "지급액".into(),
        "비고".into(),
    ]);
    for i in &d.items {
        out += &line(&[
            match (&i.booking_no, i.coupon_id) {
                (Some(no), _) => format!("예약 {no}"),
                (None, Some(c)) => c.to_string(),
                _ => String::new(),
            },
            i.product_name.clone(),
            kst_str(i.used_at),
            i.amount.to_string(),
            i.commission.to_string(),
            i.payout.to_string(),
            if i.carried_over {
                format!("이월({} 사용, 늦게 확인)", &kst_str(i.used_at)[..7])
            } else {
                String::new()
            },
        ]);
    }
    out += &line(&[
        "합계".into(),
        format!("{}건", s.used_count),
        String::new(),
        s.gross_amount.to_string(),
        s.commission.to_string(),
        s.payout_amount.to_string(),
        if s.carried_count > 0 {
            format!("이월 {}건 포함", s.carried_count)
        } else {
            String::new()
        },
    ]);
    let name = format!(
        "settlement-{}-{}.csv",
        s.period_start.format("%Y-%m"),
        &s.id.simple().to_string()[..8]
    );
    (name, out)
}

/// 이체 목록 CSV (재무): 그 달의 확정된 정산과 **확정 때 남긴** 계좌 원문. 내려받을 때마다 감사 로그
pub async fn transfers_csv(ctx: &Ctx, admin: &AdminUser, month: &str) -> PResult<(String, String)> {
    admin.require(FINANCE)?;
    let (start, _) = parse_month(month)?;
    let rows: Vec<(Uuid, String, String, Option<String>, Option<Vec<u8>>, Option<String>, i64)> = sqlx::query_as(
        "SELECT s.id, m.name, m.business_no, s.bank_code, s.account_enc, s.account_holder, s.payout_amount
         FROM merchant_settlements s JOIN merchants m ON m.id = s.merchant_id
         WHERE s.period_start = $1 AND s.status = 'confirmed' ORDER BY m.name",
    )
    .bind(start)
    .fetch_all(&ctx.pool)
    .await?;
    let mut out = line(&[
        "가맹점".into(),
        "사업자번호".into(),
        "은행".into(),
        "계좌번호".into(),
        "예금주".into(),
        "지급액".into(),
        "정산 ID".into(),
    ]);
    let mut total = 0i64;
    for (id, name, biz, code, enc, holder, payout) in &rows {
        let account = match enc {
            Some(e) => ctx
                .crypto
                .decrypt_str(e)
                .map_err(|e| ProcessError::Other(e.into()))?,
            None => String::new(),
        };
        let code = code.clone().unwrap_or_default();
        out += &line(&[
            name.clone(),
            biz.clone(),
            bank::bank_name(&code).unwrap_or(&code).to_string(),
            account,
            holder.clone().unwrap_or_default(),
            payout.to_string(),
            id.to_string(),
        ]);
        total += payout;
    }
    out += &line(&[
        "합계".into(),
        format!("{}곳", rows.len()),
        String::new(),
        String::new(),
        String::new(),
        total.to_string(),
        String::new(),
    ]);
    audit(
        ctx,
        admin.id,
        "settlement.export_transfers",
        "settlement_month",
        month,
        json!({ "count": rows.len(), "total": total }),
    )
    .await?;
    Ok((format!("settlement-transfers-{month}.csv"), out))
}

// ── 가맹점 어드민: 자기 정산 보기 (대표 계정, 확정·지급분만) ──

/// 가맹점에게 보여 주는 정산 (운영자 이메일·계좌 변경 이력 같은 내부 정보는 빼고)
#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PartnerSettlement {
    pub id: Uuid,
    pub period_start: NaiveDate,
    pub period_end: NaiveDate,
    /// 쿠폰 + 예약 건수
    pub used_count: i32,
    /// 그중 숙소 예약 (BR-105)
    pub booking_count: i64,
    /// 그중 이월 (지난 기간에 사용, 늦게 확인)
    pub carried_count: i64,
    pub gross_amount: i64,
    pub commission_bps: i32,
    pub commission: i64,
    pub payout_amount: i64,
    /// confirmed(지급 예정) · paid(지급 완료)
    pub status: String,
    /// 지급 계좌 (확정 때 남긴 은행·끝 4자리)
    pub bank_name: Option<String>,
    pub account_masked: Option<String>,
    pub confirmed_at: Option<DateTime<Utc>>,
    pub paid_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PartnerSettlementView {
    #[serde(flatten)]
    pub summary: PartnerSettlement,
    pub items: Vec<SettlementItem>,
}

fn for_partner(s: SettlementSummary) -> PartnerSettlement {
    PartnerSettlement {
        id: s.id,
        period_start: s.period_start,
        period_end: s.period_end,
        used_count: s.used_count,
        booking_count: s.booking_count,
        carried_count: s.carried_count,
        gross_amount: s.gross_amount,
        commission_bps: s.commission_bps,
        commission: s.commission,
        payout_amount: s.payout_amount,
        status: s.status,
        bank_name: s.bank_name,
        account_masked: s.account_masked,
        confirmed_at: s.confirmed_at,
        paid_at: s.paid_at,
    }
}

#[derive(sqlx::FromRow)]
struct PartnerRow {
    #[sqlx(flatten)]
    r: Row,
    total: i64,
}

/// 내 가맹점 정산 목록 (최근 달부터). 작성 중(draft)은 금액이 바뀔 수 있어 보여 주지 않는다
pub async fn partner_list(
    ctx: &Ctx,
    user: &MerchantUser,
    year: Option<i32>,
    page: &PageParams,
) -> PResult<Page<PartnerSettlement>> {
    user.require_ready()?;
    user.require_owner()?;
    let select = super::paging::counted(SELECT, "FROM merchant_settlements s");
    let rows: Vec<PartnerRow> = sqlx::query_as(&format!(
        "{select} WHERE s.merchant_id = $1 AND s.status <> 'draft'
           AND ($2::int IS NULL OR extract(year FROM s.period_start)::int = $2)
         ORDER BY s.period_start DESC, s.id LIMIT $3 OFFSET $4"
    ))
    .bind(user.merchant_id)
    .bind(year)
    .bind(page.size())
    .bind(page.offset())
    .fetch_all(&ctx.pool)
    .await?;
    Ok(Page {
        total: rows.first().map(|r| r.total).unwrap_or(0),
        page: page.page(),
        size: page.size(),
        items: rows.into_iter().map(|r| for_partner(finish(r.r))).collect(),
    })
}

/// 내 가맹점 정산 상세. 다른 가맹점 것이나 작성 중인 것은 없는 것처럼 404
pub async fn partner_detail(
    ctx: &Ctx,
    user: &MerchantUser,
    id: Uuid,
) -> PResult<PartnerSettlementView> {
    user.require_ready()?;
    user.require_owner()?;
    let s = one(ctx, id).await?;
    if s.merchant_id != user.merchant_id || s.status == "draft" {
        return Err(not_found());
    }
    Ok(PartnerSettlementView {
        summary: for_partner(s),
        items: items(ctx, id).await?,
    })
}

/// 내 가맹점 정산 명세 CSV (운영 어드민과 같은 형식)
pub async fn partner_csv(ctx: &Ctx, user: &MerchantUser, id: Uuid) -> PResult<(String, String)> {
    let v = partner_detail(ctx, user, id).await?;
    let s = one(ctx, id).await?;
    Ok(csv_of(&SettlementDetail {
        summary: s,
        items: v.items,
    }))
}
