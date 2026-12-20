//! 가맹점 안내 팝업 (08-partner-admin BR-112·113): 목록·확인.
//! 한 명이 확인하면 그 가맹점 모든 화면에서 닫힌다. 넣거나 확인하면 DB 트리거가 `pg_notify('partner_notice', merchant_id)`를
//! 보내고, api가 SSE(`/events`)로 그 가맹점 화면들에 알린다. 연결이 끊기면 화면이 30초 폴링으로 대신한다.
use super::paging::{counted, Counted, Page, PageParams};
use super::partner_auth::MerchantUser;
use super::{Ctx, PResult, ProcessError};
use chrono::{DateTime, Utc};
use serde::Serialize;
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, sqlx::FromRow, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PartnerNotice {
    pub id: Uuid,
    /// booking_new_approval · booking_new_confirmed · booking_cancelled · checkin_tomorrow · approval_due_soon · admin_notice
    pub event: String,
    pub title: String,
    pub body: String,
    /// 관련 예약 (있으면 화면에서 예약 상세로)
    pub booking_no: Option<String>,
    pub created_at: DateTime<Utc>,
    pub acked_at: Option<DateTime<Utc>>,
    pub acked_by_name: Option<String>,
}

const SELECT: &str = "SELECT n.id, n.event, n.title, n.body, b.booking_no, n.created_at, n.popup_acked_at AS acked_at, u.name AS acked_by_name
   FROM partner_notices n LEFT JOIN bookings b ON b.id = n.booking_id LEFT JOIN merchant_users u ON u.id = n.acked_by";

/// 안내 목록. `unacked`면 확인 안 한 팝업만 (오래된 것부터), 아니면 최근 것부터
pub async fn list(
    ctx: &Ctx,
    user: &MerchantUser,
    unacked: bool,
    page: &PageParams,
) -> PResult<Page<PartnerNotice>> {
    user.require_ready()?;
    let sql = counted(
        &format!(
            "{SELECT} WHERE n.merchant_id = $1 AND n.via_popup
               AND (NOT $2 OR n.popup_acked_at IS NULL)
             ORDER BY CASE WHEN $2 THEN n.created_at END, n.created_at DESC
             LIMIT $3 OFFSET $4"
        ),
        "FROM partner_notices n",
    );
    let rows: Vec<Counted<PartnerNotice>> = sqlx::query_as(&sql)
        .bind(user.merchant_id)
        .bind(unacked)
        .bind(page.size())
        .bind(page.offset())
        .fetch_all(&ctx.pool)
        .await?;
    Ok(page.wrap(rows, |r| r))
}

/// 확인 안 한 팝업 수
pub async fn unacked_count(ctx: &Ctx, merchant_id: Uuid) -> PResult<i64> {
    let (n,): (i64,) = sqlx::query_as(
        "SELECT count(*) FROM partner_notices WHERE merchant_id = $1 AND via_popup AND popup_acked_at IS NULL",
    )
    .bind(merchant_id)
    .fetch_one(&ctx.pool)
    .await?;
    Ok(n)
}

/// 팝업 확인. 이미 다른 사람이 확인했으면 그대로 돌려준다 (멱등)
pub async fn ack(ctx: &Ctx, user: &MerchantUser, id: Uuid) -> PResult<PartnerNotice> {
    user.require_ready()?;
    sqlx::query(
        "UPDATE partner_notices SET popup_acked_at = now(), acked_by = $3
         WHERE id = $1 AND merchant_id = $2 AND via_popup AND popup_acked_at IS NULL",
    )
    .bind(id)
    .bind(user.merchant_id)
    .bind(user.id)
    .execute(&ctx.pool)
    .await?;
    sqlx::query_as(&format!(
        "{SELECT} WHERE n.id = $1 AND n.merchant_id = $2 AND n.via_popup"
    ))
    .bind(id)
    .bind(user.merchant_id)
    .fetch_optional(&ctx.pool)
    .await?
    .ok_or_else(|| ProcessError::rule(404, "NOT_FOUND", "안내를 찾을 수 없어요"))
}
