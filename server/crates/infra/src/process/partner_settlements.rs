//! 벤더(쿠폰)·공급사(숙소·렌터카 API) 월 정산 대사 (BR-93), 항공 제휴 수수료 기록 (BR-95).
//!
//! - 생성(재무): 끝난 달(KST)의 원장 `vendor_cost`·`vendor_recovery`를 상대별·건별로 모아 지급 예정액을 만든다.
//!   건 식별자는 쿠폰이면 벤더 거래 ID, 예약이면 공급사 예약번호(없으면 우리 예약번호).
//! - 정산서 올리기(재무): 상대가 보낸 CSV(`식별자,금액`)를 건별로 맞춘다 → 일치·금액 차이·정산서에 없음·원장에 없음.
//! - 확정(재무): 정산서가 있어야 하고, 차이가 있으면 사유를 남긴다. 지급액은 정산서 금액.
//! - 지급 완료(재무): 확정한 사람과 다른 사람.
//!
//! 공급사 지급은 1단계에서 정산서를 기준으로 운영자가 처리한다(자동 정산 🔜).
use super::admin_auth::{audit, AdminUser, Role};
use super::paging::{Counted, Page, PageParams};
use super::{Ctx, PResult, ProcessError};
use chrono::{DateTime, Duration, NaiveDate, Utc};
use domain::settlement;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::BTreeMap;
use uuid::Uuid;

const READERS: &[Role] = &[Role::Finance, Role::Ops, Role::Viewer];
const FINANCE: &[Role] = &[Role::Finance];
/// 정산서 한 번에 받는 건수 상한
pub const MAX_STATEMENT_LINES: usize = 20_000;

fn not_found() -> ProcessError {
    ProcessError::rule(404, "NOT_FOUND", "정산을 찾을 수 없어요")
}

fn state_error(msg: &str) -> ProcessError {
    ProcessError::rule(409, "SETTLEMENT_STATE", msg.to_string())
}

fn parse_month(month: &str) -> PResult<(NaiveDate, NaiveDate)> {
    settlement::month_bounds(month)
        .ok_or_else(|| ProcessError::rule(422, "INVALID_MONTH", "월을 YYYY-MM으로 적어 주세요"))
}

fn kst_midnight(d: NaiveDate) -> DateTime<Utc> {
    (d.and_hms_opt(0, 0, 0).unwrap() - Duration::hours(9)).and_utc()
}

// ── 대사 (순수 함수) ──

/// 건별 대사 결과
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reconciled {
    pub r#ref: String,
    pub ours: Option<i64>,
    pub theirs: Option<i64>,
    pub result: &'static str,
}

/// 원장(ours)과 정산서(theirs)를 식별자로 맞춘다. 식별자 순서로 돌려준다
pub fn reconcile(ours: &BTreeMap<String, i64>, theirs: &BTreeMap<String, i64>) -> Vec<Reconciled> {
    let mut keys: Vec<&String> = ours.keys().chain(theirs.keys()).collect();
    keys.sort();
    keys.dedup();
    keys.into_iter()
        .map(|k| {
            let (o, t) = (ours.get(k).copied(), theirs.get(k).copied());
            let result = match (o, t) {
                (Some(a), Some(b)) if a == b => "matched",
                (Some(_), Some(_)) => "amount_diff",
                (Some(_), None) => "missing_in_statement",
                _ => "missing_in_ledger",
            };
            Reconciled {
                r#ref: k.clone(),
                ours: o,
                theirs: t,
                result,
            }
        })
        .collect()
}

/// CSV 한 줄을 칸으로 (따옴표·따옴표 안 쉼표 처리)
fn split_csv_line(line: &str) -> Vec<String> {
    let mut out = vec![];
    let mut cur = String::new();
    let mut quoted = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match (c, quoted) {
            ('"', true) if chars.peek() == Some(&'"') => {
                cur.push('"');
                chars.next();
            }
            ('"', _) => quoted = !quoted,
            (',', false) => out.push(std::mem::take(&mut cur)),
            _ => cur.push(c),
        }
    }
    out.push(cur);
    out.into_iter().map(|s| s.trim().to_string()).collect()
}

/// 정산서 CSV → 식별자별 금액 합. 첫 두 칸이 `식별자,금액`. 금액을 읽을 수 없는 첫 줄은 머리줄로 본다.
/// 같은 식별자가 여러 줄이면 더한다(청구·취소). 잘못된 줄은 줄 번호와 함께 422
pub fn parse_statement(text: &str) -> PResult<BTreeMap<String, i64>> {
    let bad = |msg: String| ProcessError::rule(422, "STATEMENT_FORMAT", msg);
    let mut out: BTreeMap<String, i64> = BTreeMap::new();
    let mut n = 0usize;
    for (i, raw) in text.trim_start_matches('\u{feff}').lines().enumerate() {
        if raw.trim().is_empty() {
            continue;
        }
        let cells = split_csv_line(raw);
        let r#ref = cells.first().cloned().unwrap_or_default();
        let amount = cells
            .get(1)
            .map(|a| a.replace([',', '원', ' '], ""))
            .and_then(|a| a.parse::<i64>().ok());
        let Some(amount) = amount else {
            if n == 0 && i == 0 {
                continue; // 머리줄
            }
            return Err(bad(format!("{}번째 줄 금액을 읽을 수 없어요", i + 1)));
        };
        if r#ref.is_empty() || r#ref.chars().count() > 100 {
            return Err(bad(format!(
                "{}번째 줄 식별자가 비었거나 너무 길어요",
                i + 1
            )));
        }
        n += 1;
        if n > MAX_STATEMENT_LINES {
            return Err(bad(format!(
                "정산서는 {MAX_STATEMENT_LINES}줄까지 올릴 수 있어요"
            )));
        }
        *out.entry(r#ref).or_default() += amount;
    }
    if out.is_empty() {
        return Err(bad("정산서에 건이 없어요".into()));
    }
    Ok(out)
}

// ── 화면 모양 ──

#[derive(Debug, Clone, Serialize, sqlx::FromRow, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PartnerSettlementSummary {
    pub id: Uuid,
    /// vendor(쿠폰 벤더) · supplier(숙소·렌터카 공급사)
    pub partner_kind: String,
    pub partner_id: Uuid,
    pub partner_name: String,
    /// stay · car (공급사만)
    pub supplier_kind: Option<String>,
    pub period_start: NaiveDate,
    pub period_end: NaiveDate,
    pub expected_count: i32,
    /// 원장 기준 지급 예정액 (매입 − 회수)
    pub expected_amount: i64,
    pub statement_count: Option<i32>,
    pub statement_amount: Option<i64>,
    /// 일치하지 않는 건수
    pub mismatch_count: i32,
    pub payout_amount: Option<i64>,
    pub diff_reason: Option<String>,
    /// draft · confirmed · paid
    pub status: String,
    pub statement_by: Option<String>,
    pub statement_at: Option<DateTime<Utc>>,
    pub confirmed_by: Option<String>,
    pub confirmed_at: Option<DateTime<Utc>>,
    pub paid_by: Option<String>,
    pub paid_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PartnerSettlementLine {
    /// 벤더 거래 ID · 공급사 예약번호
    #[serde(rename = "ref")]
    pub r#ref: String,
    pub coupon_id: Option<Uuid>,
    pub booking_no: Option<String>,
    /// 상품명 · 숙소/차종
    pub item_name: Option<String>,
    pub our_amount: Option<i64>,
    pub their_amount: Option<i64>,
    /// pending(정산서 전) · matched · amount_diff · missing_in_statement · missing_in_ledger
    pub result: String,
}

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PartnerSettlementDetail {
    #[serde(flatten)]
    pub summary: PartnerSettlementSummary,
    pub lines: Vec<PartnerSettlementLine>,
}

#[derive(Debug, Clone, Default, Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub struct PartnerSettlementFilter {
    /// YYYY-MM
    pub month: Option<String>,
    /// draft · confirmed · paid
    pub status: Option<String>,
    /// vendor · supplier
    pub kind: Option<String>,
}

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PartnerGenerateResult {
    pub month: String,
    pub created: i64,
    pub regenerated: i64,
    /// 확정·지급돼 그대로 둔 곳
    pub locked: i64,
    /// 건이 없어져 지운 draft
    pub removed: i64,
}

const SELECT: &str = "SELECT s.id, CASE WHEN s.vendor_id IS NULL THEN 'supplier' ELSE 'vendor' END AS partner_kind,
        COALESCE(s.vendor_id, s.supplier_id) AS partner_id, COALESCE(v.name, sp.name) AS partner_name,
        sp.kind AS supplier_kind, s.period_start, s.period_end, s.expected_count, s.expected_amount,
        s.statement_count, s.statement_amount, s.mismatch_count, s.payout_amount, s.diff_reason, s.status,
        ub.email::text AS statement_by, s.statement_at, cb.email::text AS confirmed_by, s.confirmed_at,
        pb.email::text AS paid_by, s.paid_at
   FROM partner_settlements s LEFT JOIN vendors v ON v.id = s.vendor_id LEFT JOIN suppliers sp ON sp.id = s.supplier_id
   LEFT JOIN admin_users ub ON ub.id = s.statement_by LEFT JOIN admin_users cb ON cb.id = s.confirmed_by
   LEFT JOIN admin_users pb ON pb.id = s.paid_by";

pub async fn list(
    ctx: &Ctx,
    admin: &AdminUser,
    f: &PartnerSettlementFilter,
    page: &PageParams,
) -> PResult<Page<PartnerSettlementSummary>> {
    admin.require(READERS)?;
    let start = match f.month.as_deref().filter(|m| !m.is_empty()) {
        Some(m) => Some(parse_month(m)?.0),
        None => None,
    };
    let rows: Vec<Counted<PartnerSettlementSummary>> = sqlx::query_as(&format!(
        "{} WHERE ($1::date IS NULL OR s.period_start = $1) AND ($2::text IS NULL OR s.status = $2)
           AND ($3::text IS NULL OR ($3 = 'vendor') = (s.vendor_id IS NOT NULL))
         ORDER BY s.period_start DESC, partner_name, s.id LIMIT $4 OFFSET $5",
        super::paging::counted(SELECT, "FROM partner_settlements s")
    ))
    .bind(start)
    .bind(f.status.as_deref().filter(|s| !s.is_empty()))
    .bind(f.kind.as_deref().filter(|s| !s.is_empty()))
    .bind(page.size())
    .bind(page.offset())
    .fetch_all(&ctx.pool)
    .await?;
    Ok(page.wrap(rows, |r| r))
}

async fn one(ctx: &Ctx, id: Uuid) -> PResult<PartnerSettlementSummary> {
    sqlx::query_as(&format!("{SELECT} WHERE s.id = $1"))
        .bind(id)
        .fetch_optional(&ctx.pool)
        .await?
        .ok_or_else(not_found)
}

pub async fn detail(ctx: &Ctx, admin: &AdminUser, id: Uuid) -> PResult<PartnerSettlementDetail> {
    admin.require(READERS)?;
    let summary = one(ctx, id).await?;
    let lines = sqlx::query_as(
        "SELECT l.ref, l.coupon_id, b.booking_no, COALESCE(oi.product_name, b.item_name || ' · ' || b.option_name) AS item_name,
                l.our_amount, l.their_amount, l.result
         FROM partner_settlement_lines l
         LEFT JOIN coupons c ON c.id = l.coupon_id LEFT JOIN order_items oi ON oi.id = c.order_item_id
         LEFT JOIN bookings b ON b.id = l.booking_id
         WHERE l.settlement_id = $1
         ORDER BY l.result = 'matched', l.result = 'pending', l.ref",
    )
    .bind(id)
    .fetch_all(&ctx.pool)
    .await?;
    Ok(PartnerSettlementDetail { summary, lines })
}

/// 원장 한 건 (상대, 식별자, 쿠폰·예약, 지급 예정액)
#[derive(sqlx::FromRow)]
struct DueRow {
    vendor_id: Option<Uuid>,
    supplier_id: Option<Uuid>,
    r#ref: String,
    coupon_id: Option<Uuid>,
    booking_id: Option<Uuid>,
    amount: i64,
}

/// 월 생성 (재무). 작성 중은 다시 계산(올린 정산서는 지워진다), 확정·지급분은 그대로
pub async fn generate(
    ctx: &Ctx,
    admin: &AdminUser,
    month: &str,
    now: DateTime<Utc>,
) -> PResult<PartnerGenerateResult> {
    admin.require(FINANCE)?;
    let (start, end) = parse_month(month)?;
    if !settlement::month_closed(end, domain::time::kst_date(now)) {
        return Err(ProcessError::rule(
            422,
            "MONTH_NOT_CLOSED",
            "끝난 달만 정산할 수 있어요",
        ));
    }
    let (from, to) = (kst_midnight(start), kst_midnight(end + Duration::days(1)));
    let mut tx = ctx.pool.begin().await?;
    sqlx::query("SELECT pg_advisory_xact_lock(hashtext($1))")
        .bind(format!("partner-settlement:{month}"))
        .execute(&mut *tx)
        .await?;
    // 그 달 원장: 지급 예정액 = −(매입 + 회수). 건마다 합친다
    let due: Vec<DueRow> = sqlx::query_as(
        "SELECT p.vendor_id, NULL::uuid AS supplier_id, COALESCE(c.vendor_tr_id, c.id::text) AS ref,
                c.id AS coupon_id, NULL::uuid AS booking_id, -sum(l.amount)::bigint AS amount
         FROM ledger_entries l JOIN coupons c ON c.id = l.coupon_id JOIN products p ON p.id = c.product_id
         WHERE l.entry_type IN ('vendor_cost','vendor_recovery') AND p.vendor_id IS NOT NULL
           AND l.occurred_at >= $1 AND l.occurred_at < $2
         GROUP BY p.vendor_id, c.id
         UNION ALL
         SELECT NULL, b.supplier_id, COALESCE(b.supplier_ref, b.booking_no), NULL, b.id, -sum(l.amount)::bigint
         FROM ledger_entries l JOIN bookings b ON b.id = l.booking_id JOIN suppliers sp ON sp.id = b.supplier_id
         WHERE l.entry_type IN ('vendor_cost','vendor_recovery') AND sp.mode = 'api'
           AND l.occurred_at >= $1 AND l.occurred_at < $2
         GROUP BY b.supplier_id, b.id
         ORDER BY 3",
    )
    .bind(from)
    .bind(to)
    .fetch_all(&mut *tx)
    .await?;
    let existing: Vec<(Uuid, Uuid, String)> = sqlx::query_as(
        "SELECT id, COALESCE(vendor_id, supplier_id), status FROM partner_settlements WHERE period_start = $1",
    )
    .bind(start)
    .fetch_all(&mut *tx)
    .await?;
    let mut by_partner: BTreeMap<(Option<Uuid>, Option<Uuid>), Vec<DueRow>> = BTreeMap::new();
    for d in due {
        by_partner
            .entry((d.vendor_id, d.supplier_id))
            .or_default()
            .push(d);
    }
    let (mut created, mut regenerated, mut locked) = (0i64, 0i64, 0i64);
    let mut kept = std::collections::HashSet::new();
    for ((vendor_id, supplier_id), rows) in &by_partner {
        let partner = vendor_id.or(*supplier_id).expect("벤더나 공급사");
        kept.insert(partner);
        let prev = existing.iter().find(|e| e.1 == partner);
        if prev.is_some_and(|e| e.2 != "draft") {
            locked += 1;
            continue;
        }
        let id = match prev {
            Some((id, _, _)) => {
                sqlx::query("DELETE FROM partner_settlement_lines WHERE settlement_id = $1")
                    .bind(id)
                    .execute(&mut *tx)
                    .await?;
                regenerated += 1;
                *id
            }
            None => {
                let id = Uuid::now_v7();
                sqlx::query(
                    "INSERT INTO partner_settlements (id, vendor_id, supplier_id, period_start, period_end, generated_by)
                     VALUES ($1, $2, $3, $4, $5, $6)",
                )
                .bind(id)
                .bind(vendor_id)
                .bind(supplier_id)
                .bind(start)
                .bind(end)
                .bind(admin.id)
                .execute(&mut *tx)
                .await?;
                created += 1;
                id
            }
        };
        for d in rows {
            sqlx::query(
                "INSERT INTO partner_settlement_lines (settlement_id, ref, coupon_id, booking_id, our_amount, result)
                 VALUES ($1, $2, $3, $4, $5, 'pending')",
            )
            .bind(id)
            .bind(&d.r#ref)
            .bind(d.coupon_id)
            .bind(d.booking_id)
            .bind(d.amount)
            .execute(&mut *tx)
            .await?;
        }
        sqlx::query(
            "UPDATE partner_settlements SET expected_count = $2, expected_amount = $3, statement_count = NULL,
                    statement_amount = NULL, mismatch_count = 0, statement_by = NULL, statement_at = NULL, generated_by = $4
             WHERE id = $1",
        )
        .bind(id)
        .bind(rows.len() as i32)
        .bind(rows.iter().map(|d| d.amount).sum::<i64>())
        .bind(admin.id)
        .execute(&mut *tx)
        .await?;
    }
    // 원장 건이 없어진 draft는 지운다 (확정분은 그대로)
    let gone: Vec<Uuid> = existing
        .iter()
        .filter(|e| e.2 == "draft" && !kept.contains(&e.1))
        .map(|e| e.0)
        .collect();
    sqlx::query("DELETE FROM partner_settlements WHERE id = ANY($1)")
        .bind(&gone)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    let r = PartnerGenerateResult {
        month: month.to_string(),
        created,
        regenerated,
        locked,
        removed: gone.len() as i64,
    };
    audit(
        ctx,
        admin.id,
        "partner_settlement.generate",
        "settlement_month",
        month,
        json!({ "created": created, "regenerated": regenerated, "locked": locked, "removed": r.removed }),
    )
    .await?;
    Ok(r)
}

/// 정산서 올리기 (재무, 작성 중만). 다시 올리면 새 정산서로 다시 맞춘다
pub async fn upload_statement(
    ctx: &Ctx,
    admin: &AdminUser,
    id: Uuid,
    csv: &str,
) -> PResult<PartnerSettlementDetail> {
    admin.require(FINANCE)?;
    let theirs = parse_statement(csv)?;
    let mut tx = ctx.pool.begin().await?;
    let status: Option<(String,)> =
        sqlx::query_as("SELECT status FROM partner_settlements WHERE id = $1 FOR UPDATE")
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?;
    if status.ok_or_else(not_found)?.0 != "draft" {
        return Err(state_error("작성 중인 정산에만 정산서를 올릴 수 있어요"));
    }
    // 원장 쪽 건 (정산서에만 있던 줄은 지우고 다시 맞춘다)
    sqlx::query(
        "DELETE FROM partner_settlement_lines WHERE settlement_id = $1 AND our_amount IS NULL",
    )
    .bind(id)
    .execute(&mut *tx)
    .await?;
    let ours: Vec<(String, i64)> = sqlx::query_as(
        "SELECT ref, our_amount FROM partner_settlement_lines WHERE settlement_id = $1",
    )
    .bind(id)
    .fetch_all(&mut *tx)
    .await?;
    let ours: BTreeMap<String, i64> = ours.into_iter().collect();
    let lines = reconcile(&ours, &theirs);
    let mut mismatch = 0;
    for l in &lines {
        if l.result != "matched" {
            mismatch += 1;
        }
        if l.ours.is_some() {
            sqlx::query(
                "UPDATE partner_settlement_lines SET their_amount = $3, result = $4 WHERE settlement_id = $1 AND ref = $2",
            )
            .bind(id)
            .bind(&l.r#ref)
            .bind(l.theirs)
            .bind(l.result)
            .execute(&mut *tx)
            .await?;
        } else {
            sqlx::query(
                "INSERT INTO partner_settlement_lines (settlement_id, ref, their_amount, result) VALUES ($1, $2, $3, $4)",
            )
            .bind(id)
            .bind(&l.r#ref)
            .bind(l.theirs)
            .bind(l.result)
            .execute(&mut *tx)
            .await?;
        }
    }
    let amount: i64 = theirs.values().sum();
    sqlx::query(
        "UPDATE partner_settlements SET statement_count = $2, statement_amount = $3, mismatch_count = $4,
                statement_by = $5, statement_at = now()
         WHERE id = $1",
    )
    .bind(id)
    .bind(theirs.len() as i32)
    .bind(amount)
    .bind(mismatch)
    .bind(admin.id)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    audit(
        ctx,
        admin.id,
        "partner_settlement.statement",
        "partner_settlement",
        &id.to_string(),
        json!({ "lines": theirs.len(), "amount": amount, "mismatch": mismatch }),
    )
    .await?;
    detail(ctx, admin, id).await
}

/// 확정 (재무): 정산서가 있어야 하고, 차이가 있으면 사유(300자) 필수. 지급액 = 정산서 금액
pub async fn confirm(
    ctx: &Ctx,
    admin: &AdminUser,
    id: Uuid,
    diff_reason: Option<&str>,
) -> PResult<PartnerSettlementDetail> {
    admin.require(FINANCE)?;
    let reason = diff_reason.map(str::trim).filter(|r| !r.is_empty());
    if reason.is_some_and(|r| r.chars().count() > 300) {
        return Err(ProcessError::rule(
            422,
            "REASON_TOO_LONG",
            "사유는 300자까지예요",
        ));
    }
    let mut tx = ctx.pool.begin().await?;
    let row: Option<(String, Option<i64>, i32)> = sqlx::query_as(
        "SELECT status, statement_amount, mismatch_count FROM partner_settlements WHERE id = $1 FOR UPDATE",
    )
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?;
    let (status, statement, mismatch) = row.ok_or_else(not_found)?;
    if status != "draft" {
        return Err(state_error("작성 중인 정산만 확정할 수 있어요"));
    }
    let Some(statement) = statement else {
        return Err(ProcessError::rule(
            409,
            "NO_STATEMENT",
            "상대가 보낸 정산서를 먼저 올려 주세요",
        ));
    };
    if mismatch > 0 && reason.is_none() {
        return Err(ProcessError::rule(
            422,
            "DIFF_REASON_REQUIRED",
            format!("원장과 다른 건이 {mismatch}건 있어요. 확인한 내용을 사유로 적어 주세요"),
        ));
    }
    sqlx::query(
        "UPDATE partner_settlements SET status = 'confirmed', payout_amount = $2, diff_reason = $3,
                confirmed_by = $4, confirmed_at = now()
         WHERE id = $1",
    )
    .bind(id)
    .bind(statement)
    .bind(reason.filter(|_| mismatch > 0))
    .bind(admin.id)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    audit(
        ctx,
        admin.id,
        "partner_settlement.confirm",
        "partner_settlement",
        &id.to_string(),
        json!({ "payoutAmount": statement, "mismatch": mismatch, "reason": reason }),
    )
    .await?;
    detail(ctx, admin, id).await
}

/// 지급 완료 (재무, 확정한 사람과 다른 사람)
pub async fn mark_paid(ctx: &Ctx, admin: &AdminUser, id: Uuid) -> PResult<PartnerSettlementDetail> {
    admin.require(FINANCE)?;
    let mut tx = ctx.pool.begin().await?;
    let row: Option<(String, Option<Uuid>, Option<i64>)> = sqlx::query_as(
        "SELECT status, confirmed_by, payout_amount FROM partner_settlements WHERE id = $1 FOR UPDATE",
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
    sqlx::query("UPDATE partner_settlements SET status = 'paid', paid_by = $2, paid_at = now() WHERE id = $1")
        .bind(id)
        .bind(admin.id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    audit(
        ctx,
        admin.id,
        "partner_settlement.paid",
        "partner_settlement",
        &id.to_string(),
        json!({ "payoutAmount": payout }),
    )
    .await?;
    detail(ctx, admin, id).await
}

// ── 항공 제휴 수수료 ──

pub const FLIGHT_PARTNER: &str = "flight_affiliate";

#[derive(Debug, Clone, Serialize, sqlx::FromRow, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AffiliateStatement {
    pub partner: String,
    pub period_start: NaiveDate,
    /// 우리 기록 (항공 검색 → 제휴처 이동)
    pub clicks: i32,
    pub reported_clicks: Option<i32>,
    pub reported_bookings: i32,
    pub commission_amount: i64,
    pub memo: Option<String>,
    /// recorded · received
    pub status: String,
    pub recorded_by: Option<String>,
    pub recorded_at: Option<DateTime<Utc>>,
    pub received_by: Option<String>,
    pub received_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AffiliateInput {
    /// 제휴처가 보고한 이동 수 (모르면 비움)
    pub reported_clicks: Option<i32>,
    pub reported_bookings: i32,
    pub commission_amount: i64,
    pub memo: Option<String>,
}

async fn month_clicks(ctx: &Ctx, start: NaiveDate, end: NaiveDate) -> PResult<i32> {
    let (n,): (i64,) = sqlx::query_as(
        "SELECT count(*) FROM affiliate_clicks WHERE partner = $1 AND placement = 'flight_search'
           AND created_at >= $2 AND created_at < $3",
    )
    .bind(FLIGHT_PARTNER)
    .bind(kst_midnight(start))
    .bind(kst_midnight(end + Duration::days(1)))
    .fetch_one(&ctx.pool)
    .await?;
    Ok(n as i32)
}

/// 그 달 항공 제휴 기록 (없으면 우리 이동 수만 채운 빈 기록)
pub async fn affiliate_month(
    ctx: &Ctx,
    admin: &AdminUser,
    month: &str,
) -> PResult<AffiliateStatement> {
    admin.require(READERS)?;
    let (start, end) = parse_month(month)?;
    let row: Option<AffiliateStatement> = sqlx::query_as(
        "SELECT a.partner, a.period_start, a.clicks, a.reported_clicks, a.reported_bookings, a.commission_amount, a.memo,
                a.status, rb.email::text AS recorded_by, a.recorded_at, cb.email::text AS received_by, a.received_at
         FROM affiliate_statements a JOIN admin_users rb ON rb.id = a.recorded_by
         LEFT JOIN admin_users cb ON cb.id = a.received_by
         WHERE a.partner = $1 AND a.period_start = $2",
    )
    .bind(FLIGHT_PARTNER)
    .bind(start)
    .fetch_optional(&ctx.pool)
    .await?;
    match row {
        Some(r) => Ok(r),
        None => Ok(AffiliateStatement {
            partner: FLIGHT_PARTNER.into(),
            period_start: start,
            clicks: month_clicks(ctx, start, end).await?,
            reported_clicks: None,
            reported_bookings: 0,
            commission_amount: 0,
            memo: None,
            status: "none".into(),
            recorded_by: None,
            recorded_at: None,
            received_by: None,
            received_at: None,
        }),
    }
}

/// 제휴처 월 보고 기록 (재무, 끝난 달, 입금 확인 전까지 고칠 수 있음)
pub async fn record_affiliate(
    ctx: &Ctx,
    admin: &AdminUser,
    month: &str,
    input: &AffiliateInput,
    now: DateTime<Utc>,
) -> PResult<AffiliateStatement> {
    admin.require(FINANCE)?;
    let (start, end) = parse_month(month)?;
    if !settlement::month_closed(end, domain::time::kst_date(now)) {
        return Err(ProcessError::rule(
            422,
            "MONTH_NOT_CLOSED",
            "끝난 달만 기록할 수 있어요",
        ));
    }
    if input.reported_bookings < 0
        || input.commission_amount < 0
        || input.reported_clicks.is_some_and(|c| c < 0)
    {
        return Err(ProcessError::rule(
            422,
            "INVALID_AMOUNT",
            "0 이상으로 적어 주세요",
        ));
    }
    let memo = input
        .memo
        .as_deref()
        .map(str::trim)
        .filter(|m| !m.is_empty());
    if memo.is_some_and(|m| m.chars().count() > 300) {
        return Err(ProcessError::rule(
            422,
            "MEMO_TOO_LONG",
            "메모는 300자까지예요",
        ));
    }
    let clicks = month_clicks(ctx, start, end).await?;
    let n = sqlx::query(
        "INSERT INTO affiliate_statements (id, partner, period_start, clicks, reported_clicks, reported_bookings,
                                           commission_amount, memo, recorded_by)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)
         ON CONFLICT (partner, period_start) DO UPDATE SET clicks = EXCLUDED.clicks, reported_clicks = EXCLUDED.reported_clicks,
             reported_bookings = EXCLUDED.reported_bookings, commission_amount = EXCLUDED.commission_amount,
             memo = EXCLUDED.memo, recorded_by = EXCLUDED.recorded_by, recorded_at = now()
         WHERE affiliate_statements.status = 'recorded'",
    )
    .bind(Uuid::now_v7())
    .bind(FLIGHT_PARTNER)
    .bind(start)
    .bind(clicks)
    .bind(input.reported_clicks)
    .bind(input.reported_bookings)
    .bind(input.commission_amount)
    .bind(memo)
    .bind(admin.id)
    .execute(&ctx.pool)
    .await?
    .rows_affected();
    if n == 0 {
        return Err(state_error("입금을 확인한 달은 고칠 수 없어요"));
    }
    audit(
        ctx,
        admin.id,
        "affiliate.record",
        "affiliate_month",
        month,
        json!({ "partner": FLIGHT_PARTNER, "bookings": input.reported_bookings, "commission": input.commission_amount }),
    )
    .await?;
    affiliate_month(ctx, admin, month).await
}

/// 제휴 수수료 입금 확인 (재무, 기록한 사람과 다른 사람)
pub async fn affiliate_received(
    ctx: &Ctx,
    admin: &AdminUser,
    month: &str,
) -> PResult<AffiliateStatement> {
    admin.require(FINANCE)?;
    let (start, _) = parse_month(month)?;
    let row: Option<(String, Uuid)> = sqlx::query_as(
        "SELECT status, recorded_by FROM affiliate_statements WHERE partner = $1 AND period_start = $2",
    )
    .bind(FLIGHT_PARTNER)
    .bind(start)
    .fetch_optional(&ctx.pool)
    .await?;
    let Some((status, recorded_by)) = row else {
        return Err(state_error("먼저 제휴처 보고를 기록해 주세요"));
    };
    if status != "recorded" {
        return Err(state_error("이미 입금을 확인했어요"));
    }
    if recorded_by == admin.id {
        return Err(ProcessError::rule(
            409,
            "SAME_ADMIN",
            "기록한 사람과 다른 사람이 입금을 확인해야 해요",
        ));
    }
    sqlx::query(
        "UPDATE affiliate_statements SET status = 'received', received_by = $3, received_at = now()
         WHERE partner = $1 AND period_start = $2",
    )
    .bind(FLIGHT_PARTNER)
    .bind(start)
    .bind(admin.id)
    .execute(&ctx.pool)
    .await?;
    audit(
        ctx,
        admin.id,
        "affiliate.received",
        "affiliate_month",
        month,
        json!({ "partner": FLIGHT_PARTNER }),
    )
    .await?;
    affiliate_month(ctx, admin, month).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn statement_csv_and_reconcile() {
        let csv = "\u{feff}거래ID,금액,비고\nC1,\"1,000\",청구\nC2,500\nC2,-500,취소\nX9,700원\n\n";
        let t = parse_statement(csv).unwrap();
        assert_eq!(
            t.into_iter().collect::<Vec<_>>(),
            vec![("C1".into(), 1000), ("C2".into(), 0), ("X9".into(), 700)]
        );
        assert!(parse_statement("ref,amount\n").is_err(), "건 없음");
        let e = parse_statement("C1,100\nC2,abc").unwrap_err();
        assert!(e.to_string().contains("2번째"), "{e}");

        let ours = BTreeMap::from([
            ("C1".to_string(), 1000),
            ("C2".to_string(), 900),
            ("C3".to_string(), 10),
        ]);
        let theirs = BTreeMap::from([
            ("C1".to_string(), 1000),
            ("C2".to_string(), 0),
            ("X9".to_string(), 700),
        ]);
        let lines = reconcile(&ours, &theirs);
        let r: Vec<(&str, &str)> = lines.iter().map(|l| (l.r#ref.as_str(), l.result)).collect();
        assert_eq!(
            r,
            vec![
                ("C1", "matched"),
                ("C2", "amount_diff"),
                ("C3", "missing_in_statement"),
                ("X9", "missing_in_ledger")
            ]
        );
    }

    #[test]
    fn csv_quotes() {
        assert_eq!(
            split_csv_line(r#"a,"b,""c""",d"#),
            vec!["a", "b,\"c\"", "d"]
        );
    }
}
