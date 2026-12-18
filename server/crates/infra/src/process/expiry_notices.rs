//! 만료 통지 (BR-50, 06-sequences S5) 와 어드민 설정.
//! - 설정(`app_settings.expiry_notice`): 전체 켜기, 대상(받는 분·구매자), 회차(30·7·1일 전). 운영(ops)이 바꾸고 감사 로그를 남긴다
//! - 배치: 매일 10:00 KST(+15:00 재시도). 범위 조회로 밀린 회차를 따라잡되 마지막 회차만 보낸다
//!   (`valid_until - 회차일수 ≤ 오늘(KST)`). 받는 분은 쿠폰 단위, 구매자는 선물 주문 단위로 묶는다
//! - 같은 phone_hash에게 같은 회차가 두 번 가지 않게 한다(본인에게 선물한 주문의 구매자 통지는 `skipped_duplicate`)
//! - 도달 결과를 회차에 연결하고, 실패하면 다음 실행에서 다시 보낸다(최대 3번). 08~21시에만 보낸다(BR-31)
//! - 설정을 끄면 새 통지와 재발송을 만들지 않는다. 이미 큐에 들어간 발송은 그대로 간다
use super::admin_auth::{audit, AdminUser, Role};
use super::{notifications, Ctx, PResult, ProcessError};
use chrono::{DateTime, NaiveDate, Utc};
use domain::coupon::{due_expiry_round, EXPIRY_ROUNDS};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::HashSet;
use uuid::Uuid;

const READERS: &[Role] = &[Role::Ops, Role::Cs, Role::Viewer, Role::Finance];
const EDITORS: &[Role] = &[Role::Ops];
const KEY: &str = "expiry_notice";
const LAST_RUN_KEY: &str = "expiry_notice.last_run";
/// 한 회차의 최대 발송 시도 (처음 1 + 재발송 2)
pub const MAX_ATTEMPTS: i32 = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ExpiryRoundsSetting {
    /// 30일 전 (M-04)
    pub d30: bool,
    /// 7일 전 (M-05)
    pub d7: bool,
    /// 1일 전 (M-06)
    pub d1: bool,
}

/// 만료 통지 설정. `enabled`가 꺼지면 대상·회차와 관계없이 보내지 않는다
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ExpiryNoticeSettings {
    pub enabled: bool,
    /// 받는 분에게 (쿠폰 단위)
    pub recipient: bool,
    /// 선물한 구매자에게 (주문 단위)
    pub buyer: bool,
    pub rounds: ExpiryRoundsSetting,
}

impl Default for ExpiryNoticeSettings {
    fn default() -> Self {
        ExpiryNoticeSettings {
            enabled: true,
            recipient: true,
            buyer: true,
            rounds: ExpiryRoundsSetting {
                d30: true,
                d7: true,
                d1: true,
            },
        }
    }
}

impl ExpiryNoticeSettings {
    fn round_flags(&self) -> [bool; 3] {
        [self.rounds.d30, self.rounds.d7, self.rounds.d1]
    }
    fn active(&self) -> bool {
        self.enabled && (self.recipient || self.buyer) && self.round_flags().iter().any(|b| *b)
    }
    fn round_on(&self, seq: i16) -> bool {
        (1..=3).contains(&seq) && self.round_flags()[(seq - 1) as usize]
    }
    /// 가장 이른 켜진 회차의 일수 (후보 조회 범위)
    fn max_days(&self) -> i64 {
        EXPIRY_ROUNDS
            .iter()
            .zip(self.round_flags())
            .filter(|(_, on)| *on)
            .map(|((_, d), _)| *d)
            .max()
            .unwrap_or(0)
    }
}

/// 배치 한 번의 결과
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ExpiryRunSummary {
    /// 설정이 꺼져 있어 새 통지를 만들지 않았으면 false
    pub enabled: bool,
    pub recipient_sent: i64,
    pub buyer_sent: i64,
    pub skipped_duplicate: i64,
    pub retried: i64,
    /// 도달·실패 결과를 반영한 회차 수
    pub synced: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ExpiryLastRun {
    pub at: DateTime<Utc>,
    /// schedule · admin
    pub trigger: String,
    pub summary: ExpiryRunSummary,
}

/// 회차·대상·상태별 건수 (최근 7일)
#[derive(Debug, Clone, Serialize, sqlx::FromRow, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ExpiryNoticeStat {
    /// recipient · buyer
    pub audience: String,
    /// 1(30일 전) · 2(7일 전) · 3(1일 전)
    pub seq: i16,
    /// pending · sent · delivered · failed · skipped_duplicate
    pub status: String,
    pub count: i64,
}

/// 지금 실행하면 새로 만들 통지 수 (현재 설정 기준)
#[derive(Debug, Clone, Default, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ExpiryDue {
    pub recipient: i64,
    pub buyer: i64,
}

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ExpiryNoticeOverview {
    pub settings: ExpiryNoticeSettings,
    pub updated_at: Option<DateTime<Utc>>,
    pub updated_by: Option<String>,
    pub last_run: Option<ExpiryLastRun>,
    pub due_now: ExpiryDue,
    pub stats: Vec<ExpiryNoticeStat>,
    /// 08~21시 밖이면 다음 발송 가능 시각 (BR-31)
    pub quiet_until: Option<DateTime<Utc>>,
}

/// 저장된 설정. 행이 없거나 형식이 맞지 않으면 기본값(모두 켬)
pub async fn load(ctx: &Ctx) -> PResult<ExpiryNoticeSettings> {
    let v: Option<(serde_json::Value,)> =
        sqlx::query_as("SELECT value FROM app_settings WHERE key = $1")
            .bind(KEY)
            .fetch_optional(&ctx.pool)
            .await?;
    Ok(v.and_then(|(v,)| serde_json::from_value(v).ok())
        .unwrap_or_default())
}

pub async fn overview(ctx: &Ctx, admin: &AdminUser) -> PResult<ExpiryNoticeOverview> {
    admin.require(READERS)?;
    overview_inner(ctx, Utc::now()).await
}

async fn overview_inner(ctx: &Ctx, now: DateTime<Utc>) -> PResult<ExpiryNoticeOverview> {
    let settings = load(ctx).await?;
    let meta: Option<(Option<DateTime<Utc>>, Option<String>)> = sqlx::query_as(
        "SELECT s.updated_at, a.email FROM app_settings s LEFT JOIN admin_users a ON a.id = s.updated_by
         WHERE s.key = $1 AND s.updated_by IS NOT NULL",
    )
    .bind(KEY)
    .fetch_optional(&ctx.pool)
    .await?;
    let (updated_at, updated_by) = meta.unwrap_or((None, None));
    let last_run: Option<(serde_json::Value,)> =
        sqlx::query_as("SELECT value FROM app_settings WHERE key = $1")
            .bind(LAST_RUN_KEY)
            .fetch_optional(&ctx.pool)
            .await?;
    let stats: Vec<ExpiryNoticeStat> = sqlx::query_as(
        "SELECT audience, seq, status, count(*) AS count FROM expiry_notices
         WHERE created_at >= $1 - interval '7 days'
         GROUP BY audience, seq, status ORDER BY audience DESC, seq, status",
    )
    .bind(now)
    .fetch_all(&ctx.pool)
    .await?;
    let today = domain::time::kst_date(now);
    let due_now = if settings.active() {
        let r = if settings.recipient {
            recipient_plan(ctx, &settings, today).await?.len() as i64
        } else {
            0
        };
        let b = if settings.buyer {
            buyer_plan(ctx, &settings, today).await?.len() as i64
        } else {
            0
        };
        ExpiryDue {
            recipient: r,
            buyer: b,
        }
    } else {
        ExpiryDue::default()
    };
    Ok(ExpiryNoticeOverview {
        settings,
        updated_at,
        updated_by,
        last_run: last_run.and_then(|(v,)| serde_json::from_value(v).ok()),
        due_now,
        stats,
        quiet_until: domain::time::quiet_hours_resume(now),
    })
}

/// 설정 변경 (ops). 바뀐 값은 감사 로그에 전후로 남긴다
pub async fn update(
    ctx: &Ctx,
    admin: &AdminUser,
    input: ExpiryNoticeSettings,
) -> PResult<ExpiryNoticeOverview> {
    admin.require(EDITORS)?;
    let before = load(ctx).await?;
    let value = serde_json::to_value(input).map_err(|e| ProcessError::Other(e.into()))?;
    sqlx::query(
        "INSERT INTO app_settings (key, value, updated_by) VALUES ($1, $2, $3)
         ON CONFLICT (key) DO UPDATE SET value = EXCLUDED.value, updated_by = EXCLUDED.updated_by",
    )
    .bind(KEY)
    .bind(&value)
    .bind(admin.id)
    .execute(&ctx.pool)
    .await?;
    audit(
        ctx,
        admin.id,
        "settings.expiry_notice",
        "app_settings",
        KEY,
        json!({ "before": before, "after": input }),
    )
    .await?;
    overview_inner(ctx, Utc::now()).await
}

/// 어드민 "지금 실행" (ops). 스케줄과 같은 배치를 돌린다
pub async fn run_now(ctx: &Ctx, admin: &AdminUser) -> PResult<ExpiryRunSummary> {
    admin.require(EDITORS)?;
    let summary = run(ctx, Utc::now(), "admin").await?;
    audit(
        ctx,
        admin.id,
        "settings.expiry_notice_run",
        "app_settings",
        KEY,
        serde_json::to_value(&summary).map_err(|e| ProcessError::Other(e.into()))?,
    )
    .await?;
    Ok(summary)
}

struct RecipientPlan {
    coupon_id: Uuid,
    valid_until: NaiveDate,
    seq: i16,
    phone_hash: Vec<u8>,
}

struct BuyerPlan {
    order_id: Uuid,
    valid_until: NaiveDate,
    seq: i16,
    phone_hash: Vec<u8>,
    unused: i64,
}

/// 오늘 보낼 받는 분 회차 (아직 없는 것만)
async fn recipient_plan(
    ctx: &Ctx,
    s: &ExpiryNoticeSettings,
    today: NaiveDate,
) -> PResult<Vec<RecipientPlan>> {
    let rows: Vec<(Uuid, NaiveDate, Vec<u8>)> = sqlx::query_as(
        "SELECT c.id, c.valid_until, r.phone_hash FROM coupons c JOIN order_recipients r ON r.id = c.recipient_id
         WHERE c.status = 'active' AND c.valid_until >= $1 AND c.valid_until <= $1 + $2::int
           AND r.phone_enc IS NOT NULL
         ORDER BY c.valid_until, c.id",
    )
    .bind(today)
    .bind(s.max_days() as i32)
    .fetch_all(&ctx.pool)
    .await?;
    let ids: Vec<Uuid> = rows.iter().map(|r| r.0).collect();
    let existing: HashSet<(Uuid, NaiveDate, i16)> = sqlx::query_as::<_, (Uuid, NaiveDate, i16)>(
        "SELECT coupon_id, valid_until, seq FROM expiry_notices WHERE audience = 'recipient' AND coupon_id = ANY($1)",
    )
    .bind(&ids)
    .fetch_all(&ctx.pool)
    .await?
    .into_iter()
    .collect();
    Ok(rows
        .into_iter()
        .filter_map(|(coupon_id, valid_until, phone_hash)| {
            let seq = due_expiry_round(valid_until, today, s.round_flags())?;
            (!existing.contains(&(coupon_id, valid_until, seq))).then_some(RecipientPlan {
                coupon_id,
                valid_until,
                seq,
                phone_hash,
            })
        })
        .collect())
}

/// 오늘 보낼 구매자 회차: 선물 주문을 만료일별로 묶는다 (아직 없는 것만)
async fn buyer_plan(
    ctx: &Ctx,
    s: &ExpiryNoticeSettings,
    today: NaiveDate,
) -> PResult<Vec<BuyerPlan>> {
    let rows: Vec<(Uuid, NaiveDate, Vec<u8>, i64)> = sqlx::query_as(
        "SELECT o.id, c.valid_until, o.buyer_phone_hash, count(*) FROM coupons c
         JOIN order_items oi ON oi.id = c.order_item_id JOIN orders o ON o.id = oi.order_id
         WHERE o.purpose = 'gift' AND o.buyer_phone_enc IS NOT NULL AND c.status = 'active'
           AND c.valid_until >= $1 AND c.valid_until <= $1 + $2::int
         GROUP BY o.id, c.valid_until, o.buyer_phone_hash
         ORDER BY c.valid_until, o.id",
    )
    .bind(today)
    .bind(s.max_days() as i32)
    .fetch_all(&ctx.pool)
    .await?;
    let ids: Vec<Uuid> = rows.iter().map(|r| r.0).collect();
    let existing: HashSet<(Uuid, NaiveDate, i16)> = sqlx::query_as::<_, (Uuid, NaiveDate, i16)>(
        "SELECT order_id, valid_until, seq FROM expiry_notices WHERE audience = 'buyer' AND order_id = ANY($1)",
    )
    .bind(&ids)
    .fetch_all(&ctx.pool)
    .await?
    .into_iter()
    .collect();
    Ok(rows
        .into_iter()
        .filter_map(|(order_id, valid_until, phone_hash, unused)| {
            let seq = due_expiry_round(valid_until, today, s.round_flags())?;
            (!existing.contains(&(order_id, valid_until, seq))).then_some(BuyerPlan {
                order_id,
                valid_until,
                seq,
                phone_hash,
                unused,
            })
        })
        .collect())
}

fn template(seq: i16, buyer: bool) -> String {
    let base = match seq {
        1 => "M-04",
        2 => "M-05",
        _ => "M-06",
    };
    if buyer {
        format!("{base}-b")
    } else {
        base.to_string()
    }
}

fn dedupe_key(notice_id: Uuid, attempt: i32) -> String {
    format!("expiry:{notice_id}:{attempt}")
}

/// 배치 본체. `trigger`는 schedule · admin (마지막 실행 기록용)
pub async fn run(ctx: &Ctx, now: DateTime<Utc>, trigger: &str) -> PResult<ExpiryRunSummary> {
    let settings = load(ctx).await?;
    let mut sum = ExpiryRunSummary {
        enabled: settings.active(),
        synced: sync_results(ctx).await?,
        ..Default::default()
    };
    if sum.enabled {
        let today = domain::time::kst_date(now);
        let not_before = domain::time::quiet_hours_resume(now);
        if settings.recipient {
            for p in recipient_plan(ctx, &settings, today).await? {
                if send_recipient(ctx, &p, not_before).await? {
                    sum.recipient_sent += 1;
                }
            }
        }
        if settings.buyer {
            for p in buyer_plan(ctx, &settings, today).await? {
                match send_buyer(ctx, &p, not_before).await? {
                    Some(true) => sum.buyer_sent += 1,
                    Some(false) => sum.skipped_duplicate += 1,
                    None => {}
                }
            }
        }
        sum.retried = retry_failed(ctx, &settings, today, not_before).await?;
    }
    let last = ExpiryLastRun {
        at: now,
        trigger: trigger.to_string(),
        summary: sum.clone(),
    };
    sqlx::query(
        "INSERT INTO app_settings (key, value) VALUES ($1, $2)
         ON CONFLICT (key) DO UPDATE SET value = EXCLUDED.value",
    )
    .bind(LAST_RUN_KEY)
    .bind(serde_json::to_value(&last).map_err(|e| ProcessError::Other(e.into()))?)
    .execute(&ctx.pool)
    .await?;
    Ok(sum)
}

/// 발송 결과(도달·실패)를 회차에 연결한다
async fn sync_results(ctx: &Ctx) -> PResult<i64> {
    let n = sqlx::query(
        "UPDATE expiry_notices e SET status = n.status FROM notifications n
         WHERE n.id = e.notification_id AND e.status = 'sent' AND n.status IN ('delivered','failed')",
    )
    .execute(&ctx.pool)
    .await?
    .rows_affected();
    Ok(n as i64)
}

/// 받는 분 회차 한 건. 새로 만들었으면 true
async fn send_recipient(
    ctx: &Ctx,
    p: &RecipientPlan,
    not_before: Option<DateTime<Utc>>,
) -> PResult<bool> {
    let mut tx = ctx.pool.begin().await?;
    let id = Uuid::now_v7();
    let inserted = sqlx::query(
        "INSERT INTO expiry_notices (id, audience, coupon_id, phone_hash, valid_until, seq, status)
         VALUES ($1, 'recipient', $2, $3, $4, $5, 'pending') ON CONFLICT DO NOTHING",
    )
    .bind(id)
    .bind(p.coupon_id)
    .bind(&p.phone_hash)
    .bind(p.valid_until)
    .bind(p.seq)
    .execute(&mut *tx)
    .await?
    .rows_affected()
        == 1;
    if !inserted {
        return Ok(false);
    }
    let nid = notifications::enqueue_expiry_recipient(
        &mut tx,
        p.coupon_id,
        &template(p.seq, false),
        &dedupe_key(id, 1),
        not_before,
    )
    .await?;
    mark_sent(&mut tx, id, nid, 1).await?;
    tx.commit().await?;
    Ok(true)
}

/// 구매자 회차 한 건. Some(true) 보냄, Some(false) 중복(같은 번호에게 받는 분 통지가 같은 회차로 감), None 이미 있음
async fn send_buyer(
    ctx: &Ctx,
    p: &BuyerPlan,
    not_before: Option<DateTime<Utc>>,
) -> PResult<Option<bool>> {
    let mut tx = ctx.pool.begin().await?;
    // 본인에게 선물: 이 주문의 같은 만료일 쿠폰 받는 분이 모두 구매자 번호면, 받는 분 통지로 충분하다
    let (others,): (i64,) = sqlx::query_as(
        "SELECT count(*) FROM coupons c JOIN order_items oi ON oi.id = c.order_item_id
         JOIN order_recipients r ON r.id = c.recipient_id
         WHERE oi.order_id = $1 AND c.valid_until = $2 AND c.status = 'active' AND r.phone_hash <> $3",
    )
    .bind(p.order_id)
    .bind(p.valid_until)
    .bind(&p.phone_hash)
    .fetch_one(&mut *tx)
    .await?;
    let duplicate = others == 0;
    let id = Uuid::now_v7();
    let inserted = sqlx::query(
        "INSERT INTO expiry_notices (id, audience, order_id, phone_hash, valid_until, seq, status)
         VALUES ($1, 'buyer', $2, $3, $4, $5, $6) ON CONFLICT DO NOTHING",
    )
    .bind(id)
    .bind(p.order_id)
    .bind(&p.phone_hash)
    .bind(p.valid_until)
    .bind(p.seq)
    .bind(if duplicate {
        "skipped_duplicate"
    } else {
        "pending"
    })
    .execute(&mut *tx)
    .await?
    .rows_affected()
        == 1;
    if !inserted {
        return Ok(None);
    }
    if !duplicate {
        let nid = notifications::enqueue_expiry_buyer(
            &mut tx,
            p.order_id,
            &template(p.seq, true),
            p.valid_until,
            p.unused,
            &dedupe_key(id, 1),
            not_before,
        )
        .await?;
        mark_sent(&mut tx, id, nid, 1).await?;
    }
    tx.commit().await?;
    Ok(Some(!duplicate))
}

async fn mark_sent(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    id: Uuid,
    nid: Option<Uuid>,
    attempts: i32,
) -> PResult<()> {
    // 번호가 파기됐으면 보낼 수 없다 → failed (재발송도 같은 이유로 막힌다)
    sqlx::query(
        "UPDATE expiry_notices SET status = CASE WHEN $2::uuid IS NULL THEN 'failed' ELSE 'sent' END,
                notification_id = COALESCE($2, notification_id), attempts = $3 WHERE id = $1",
    )
    .bind(id)
    .bind(nid)
    .bind(attempts)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// 실패한 회차를 다시 보낸다. 아직 만료 전이고, 대상·회차가 켜져 있고, 시도가 남은 것만
async fn retry_failed(
    ctx: &Ctx,
    s: &ExpiryNoticeSettings,
    today: NaiveDate,
    not_before: Option<DateTime<Utc>>,
) -> PResult<i64> {
    let rows: Vec<(
        Uuid,
        String,
        Option<Uuid>,
        Option<Uuid>,
        NaiveDate,
        i16,
        i32,
    )> = sqlx::query_as(
        "SELECT id, audience, coupon_id, order_id, valid_until, seq, attempts FROM expiry_notices
             WHERE status = 'failed' AND attempts < $1 AND valid_until >= $2 ORDER BY created_at",
    )
    .bind(MAX_ATTEMPTS)
    .bind(today)
    .fetch_all(&ctx.pool)
    .await?;
    let mut n = 0;
    for (id, audience, coupon_id, order_id, valid_until, seq, attempts) in rows {
        if !s.round_on(seq) {
            continue;
        }
        let attempt = attempts + 1;
        let mut tx = ctx.pool.begin().await?;
        let nid = match (audience.as_str(), coupon_id, order_id) {
            ("recipient", Some(cid), _) if s.recipient => {
                let (still,): (bool,) = sqlx::query_as(
                    "SELECT EXISTS (SELECT 1 FROM coupons WHERE id = $1 AND status = 'active' AND valid_until = $2)",
                )
                .bind(cid)
                .bind(valid_until)
                .fetch_one(&mut *tx)
                .await?;
                if !still {
                    continue;
                }
                notifications::enqueue_expiry_recipient(
                    &mut tx,
                    cid,
                    &template(seq, false),
                    &dedupe_key(id, attempt),
                    not_before,
                )
                .await?
            }
            ("buyer", _, Some(oid)) if s.buyer => {
                let (unused,): (i64,) = sqlx::query_as(
                    "SELECT count(*) FROM coupons c JOIN order_items oi ON oi.id = c.order_item_id
                     WHERE oi.order_id = $1 AND c.valid_until = $2 AND c.status = 'active'",
                )
                .bind(oid)
                .bind(valid_until)
                .fetch_one(&mut *tx)
                .await?;
                if unused == 0 {
                    continue;
                }
                notifications::enqueue_expiry_buyer(
                    &mut tx,
                    oid,
                    &template(seq, true),
                    valid_until,
                    unused,
                    &dedupe_key(id, attempt),
                    not_before,
                )
                .await?
            }
            _ => continue,
        };
        if nid.is_none() {
            // 번호가 없어 보낼 수 없다: 시도를 다 쓴 것으로 남긴다
            sqlx::query("UPDATE expiry_notices SET attempts = $2 WHERE id = $1")
                .bind(id)
                .bind(MAX_ATTEMPTS)
                .execute(&mut *tx)
                .await?;
            tx.commit().await?;
            continue;
        }
        mark_sent(&mut tx, id, nid, attempt).await?;
        tx.commit().await?;
        n += 1;
    }
    Ok(n)
}
