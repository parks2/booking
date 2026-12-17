//! outbox 소비자 + 스케줄러 (03-architecture §2).
//! 토픽 처리기는 스프린트마다 `handlers`에 추가한다. 처리기가 없는 토픽은 가져오지 않는다.
use anyhow::Context;
use domain::outbox::Topic;
use infra::outbox::{self, FailOutcome, Job};
use sqlx::PgPool;
use std::time::Duration;
use tracing_subscriber::EnvFilter;

/// 지금 처리할 수 있는 토픽. (S2: coupon.issue·notification.send, S5: booking.create …)
fn handled_topics() -> Vec<Topic> {
    vec![]
}

async fn handle(_pool: &PgPool, job: &Job) -> anyhow::Result<()> {
    match Topic::parse(&job.topic) {
        Some(t) => anyhow::bail!("처리기 없음: {}", t.as_str()),
        None => anyhow::bail!("알 수 없는 토픽: {}", job.topic),
    }
}

/// 스케줄 작업은 advisory lock으로 한 인스턴스만 실행한다.
async fn with_lock<F, Fut>(pool: &PgPool, key: i64, f: F) -> anyhow::Result<()>
where
    F: FnOnce() -> Fut,
    Fut: std::future::Future<Output = anyhow::Result<()>>,
{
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
}

const LOCK_RECLAIM: i64 = 0x0b0c_0001;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();
    let pool = infra::db::connect(
        &std::env::var("DATABASE_URL").context("DATABASE_URL 환경 변수가 필요해요")?,
    )
    .await?;
    let topics: Vec<&str> = handled_topics().into_iter().map(Topic::as_str).collect();
    tracing::info!(?topics, "worker started");

    let mut poll = tokio::time::interval(Duration::from_millis(500));
    let mut every_minute = tokio::time::interval(Duration::from_secs(60));
    loop {
        tokio::select! {
            _ = tokio::signal::ctrl_c() => break,
            _ = every_minute.tick() => {
                let p = pool.clone();
                if let Err(e) = with_lock(&pool, LOCK_RECLAIM, || async move {
                    let n = outbox::reclaim_stuck(&p).await?;
                    if n > 0 { tracing::warn!(n, "reclaimed stuck outbox jobs"); }
                    Ok(())
                }).await {
                    tracing::error!(error = %e, "reclaim failed");
                }
            }
            _ = poll.tick(), if !topics.is_empty() => {
                let jobs = match outbox::claim(&pool, &topics, 50).await {
                    Ok(j) => j,
                    Err(e) => { tracing::error!(error = %e, "claim failed"); continue; }
                };
                for job in jobs {
                    let span = tracing::info_span!("job", id = job.id, topic = %job.topic, attempt = job.attempts);
                    let _g = span.enter();
                    match handle(&pool, &job).await {
                        Ok(()) => if !outbox::complete(&pool, &job).await? {
                            tracing::warn!("fenced: result discarded");
                        },
                        Err(e) => match outbox::fail(&pool, &job, &e.to_string()).await? {
                            FailOutcome::Dead => tracing::error!(error = %e, "job dead"),
                            FailOutcome::Retry => tracing::warn!(error = %e, "job retry scheduled"),
                            FailOutcome::Lost => tracing::warn!("fenced on failure"),
                        },
                    }
                }
            }
        }
    }
    tracing::info!("worker stopped");
    Ok(())
}
