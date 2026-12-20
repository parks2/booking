//! outbox 소비자 + 스케줄러 (03-architecture §2). 처리 함수는 `infra::process`에 있다.
use anyhow::Context;
use chrono::Timelike;
use infra::process::{
    bookings, coupon_page, expiry_notices, jobs, media, notifications, partner_alerts, payments,
    Settings,
};
use infra::{crypto::Crypto, outbox, Ctx};
use integrations::Integrations;
use sqlx::PgPool;
use std::time::Duration;
use tracing_subscriber::EnvFilter;

/// 스케줄 작업은 advisory lock으로 한 인스턴스만 실행한다.
async fn with_lock<F, Fut>(pool: &PgPool, key: i64, name: &str, f: F)
where
    F: FnOnce() -> Fut,
    Fut: std::future::Future<Output = anyhow::Result<()>>,
{
    let run = async {
        let mut conn = pool.acquire().await?;
        let (got,): (bool,) = sqlx::query_as("SELECT pg_try_advisory_lock($1)")
            .bind(key)
            .fetch_one(&mut *conn)
            .await?;
        if !got {
            return Ok(());
        }
        let result = f().await;
        sqlx::query("SELECT pg_advisory_unlock($1)")
            .bind(key)
            .execute(&mut *conn)
            .await?;
        result
    };
    if let Err(e) = run.await {
        tracing::error!(schedule = name, error = %e, "schedule failed");
    }
}

const LOCK_RECLAIM: i64 = 0x0b0c_0001;
const LOCK_PAYMENTS_RECOVER: i64 = 0x0b0c_0002;
const LOCK_ORDERS_EXPIRE: i64 = 0x0b0c_0003;
const LOCK_BOOKINGS_WATCH: i64 = 0x0b0c_0004;
const LOCK_BOOKINGS_COMPLETE: i64 = 0x0b0c_0005;
const LOCK_BOOKINGS_RECONCILE: i64 = 0x0b0c_0006;
const LOCK_NOTIFICATIONS_SYNC: i64 = 0x0b0c_0007;
const LOCK_COUPONS_EXPIRE: i64 = 0x0b0c_0008;
const LOCK_EXPIRY_NOTICE: i64 = 0x0b0c_0009;
const LOCK_UPLOADS_SWEEP: i64 = 0x0b0c_000a;
const LOCK_PARTNER_ESCALATE: i64 = 0x0b0c_000b;
const LOCK_APPROVAL_DUE_SOON: i64 = 0x0b0c_000c;
const LOCK_CHECKIN_SUMMARY: i64 = 0x0b0c_000d;
const LOCK_HOUSEKEEPING: i64 = 0x0b0c_000e;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    if std::env::var("LOG_FORMAT").as_deref() == Ok("json") {
        tracing_subscriber::fmt()
            .json()
            .with_env_filter(filter)
            .init();
    } else {
        tracing_subscriber::fmt().with_env_filter(filter).init();
    }
    let app_env = infra::env::check()?;
    tracing::info!(?app_env, "실행 환경");
    let pool = infra::db::connect(
        &std::env::var("DATABASE_URL").context("DATABASE_URL 환경 변수가 필요해요")?,
    )
    .await?;
    let ctx = Ctx::new(
        pool.clone(),
        Crypto::from_env()?,
        Integrations::from_env()?,
        Settings::from_env(),
    );
    tracing::info!(
        topics = ?jobs::handled_topic_names(),
        payments = ctx.ext.payments.info().provider,
        messaging = ctx.ext.messenger.info().provider,
        "worker started"
    );

    let mut poll = tokio::time::interval(Duration::from_millis(500));
    let mut every_minute = tokio::time::interval(Duration::from_secs(60));
    let mut last_reconcile: Option<chrono::NaiveDate> = None;
    let mut last_checkin_summary: Option<chrono::NaiveDate> = None;
    let mut last_housekeeping: Option<chrono::NaiveDate> = None;
    // 만료 통지: 10:00 KST 본 실행, 15:00 KST 재시도 (BR-50). (날짜, 슬롯)
    let mut last_expiry_notice: Option<(chrono::NaiveDate, u8)> = None;
    loop {
        tokio::select! {
            _ = tokio::signal::ctrl_c() => break,
            _ = every_minute.tick() => {
                with_lock(&pool, LOCK_RECLAIM, "outbox.reclaim", || async {
                    let n = outbox::reclaim_stuck(&pool).await?;
                    if n > 0 { tracing::warn!(n, "reclaimed stuck outbox jobs"); }
                    Ok(())
                }).await;
                with_lock(&pool, LOCK_PAYMENTS_RECOVER, "payments.recover", || async {
                    payments::recover_stale(&ctx).await?;
                    Ok(())
                }).await;
                with_lock(&pool, LOCK_ORDERS_EXPIRE, "orders.expire_pending", || async {
                    let n = payments::expire_pending(&ctx).await?;
                    if n > 0 { tracing::info!(n, "expired unpaid orders"); }
                    Ok(())
                }).await;
                with_lock(&pool, LOCK_BOOKINGS_WATCH, "bookings.watch_pending", || async {
                    let r = bookings::watch_pending(&ctx).await?;
                    if r != Default::default() { tracing::info!(?r, "booking watch"); }
                    Ok(())
                }).await;
                with_lock(&pool, LOCK_BOOKINGS_COMPLETE, "bookings.complete", || async {
                    let n = bookings::complete_finished(&ctx).await?;
                    if n > 0 { tracing::info!(n, "bookings completed"); }
                    Ok(())
                }).await;
                with_lock(&pool, LOCK_NOTIFICATIONS_SYNC, "notifications.sync", || async {
                    notifications::sync_unresolved(&ctx).await?;
                    Ok(())
                }).await;
                // 가맹점 안내: 팝업 미확인 → 문자 (BR-110), 승인 마감 임박 (M-21)
                with_lock(&pool, LOCK_PARTNER_ESCALATE, "partner_notices.escalate", || async {
                    let n = partner_alerts::escalate(&ctx).await?;
                    if n > 0 { tracing::info!(n, "partner notices escalated to sms"); }
                    Ok(())
                }).await;
                with_lock(&pool, LOCK_APPROVAL_DUE_SOON, "bookings.approval_due_soon", || async {
                    let n = partner_alerts::approval_due_soon(&ctx).await?;
                    if n > 0 { tracing::info!(n, "approval due soon notices"); }
                    Ok(())
                }).await;
                with_lock(&pool, LOCK_COUPONS_EXPIRE, "coupons.expire", || async {
                    let n = coupon_page::expire_due(&ctx).await?;
                    if n > 0 { tracing::info!(n, "coupons expired"); }
                    Ok(())
                }).await;
                // 매일 04:30 KST 공급사 대사 (S12)
                let now = domain::time::to_kst(chrono::Utc::now());
                if now.hour() == 4 && now.minute() >= 30 && last_reconcile != Some(now.date_naive()) {
                    last_reconcile = Some(now.date_naive());
                    with_lock(&pool, LOCK_BOOKINGS_RECONCILE, "bookings.reconcile", || async {
                        let n = bookings::reconcile(&ctx).await?;
                        tracing::info!(n, "supplier reconcile");
                        Ok(())
                    }).await;
                }
                // 매일 03:40 KST 보존 기간 정리 (멱등 OTP·멱등 응답·끝난 작업·웹훅 원문)
                if now.hour() == 3 && now.minute() >= 40 && last_housekeeping != Some(now.date_naive()) {
                    last_housekeeping = Some(now.date_naive());
                    with_lock(&pool, LOCK_HOUSEKEEPING, "housekeeping", || async {
                        let r = infra::process::housekeeping::run(&pool).await?;
                        tracing::info!(?r, "retention cleanup");
                        Ok(())
                    }).await;
                }
                // 매일 18시 KST 내일 체크인 요약 (M-20). 늦게 떠도 그날 안이면 보내고, 가맹점마다 하루 한 번은 DB가 막는다
                if now.hour() >= 18 && last_checkin_summary != Some(now.date_naive()) {
                    last_checkin_summary = Some(now.date_naive());
                    with_lock(&pool, LOCK_CHECKIN_SUMMARY, "partner.checkin_summary", || async {
                        let n = partner_alerts::checkin_tomorrow(&ctx, chrono::Utc::now()).await?;
                        tracing::info!(n, "checkin summaries");
                        Ok(())
                    }).await;
                }
                // 매시 17분: 저장하지 않고 떠난 추가·상세 이미지 정리
                if now.minute() == 17 {
                    with_lock(&pool, LOCK_UPLOADS_SWEEP, "media.sweep_unattached", || async {
                        let n = media::sweep_unattached(&ctx, media::UNATTACHED_TTL_HOURS).await?;
                        if n > 0 { tracing::info!(n, "unattached product images deleted"); }
                        Ok(())
                    }).await;
                }
                let slot = match now.hour() {
                    10..=14 => Some(1),
                    15..=20 => Some(2),
                    _ => None,
                };
                if let Some(slot) = slot {
                    if last_expiry_notice != Some((now.date_naive(), slot)) {
                        last_expiry_notice = Some((now.date_naive(), slot));
                        with_lock(&pool, LOCK_EXPIRY_NOTICE, "coupons.expiry_notice", || async {
                            let r = expiry_notices::run(&ctx, chrono::Utc::now(), "schedule").await?;
                            tracing::info!(?r, "expiry notices");
                            Ok(())
                        }).await;
                    }
                }
            }
            _ = poll.tick() => {
                if let Err(e) = jobs::run_ready(&ctx, 50).await {
                    tracing::error!(error = %e, "job loop error");
                }
            }
        }
    }
    tracing::info!("worker stopped");
    Ok(())
}
