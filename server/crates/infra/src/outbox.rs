//! outbox 적재·가져오기·완료 (03-architecture §2). 펜싱: 완료는 `attempts`가 같을 때만 반영한다(R-09).
use chrono::{DateTime, Utc};
use domain::outbox::{backoff, Topic};
use sqlx::{FromRow, PgExecutor, PgPool};
use uuid::Uuid;

#[derive(Debug, Clone, FromRow)]
pub struct Job {
    pub id: i64,
    pub topic: String,
    pub aggregate_id: Uuid,
    pub payload: serde_json::Value,
    pub attempts: i32,
    pub max_attempts: i32,
    pub next_run_at: DateTime<Utc>,
}

/// 상태 변경과 같은 트랜잭션 안에서 호출한다(BR-20). payload에는 ID만 담는다.
pub async fn enqueue<'e>(
    exec: impl PgExecutor<'e>,
    topic: Topic,
    aggregate_id: Uuid,
    payload: serde_json::Value,
) -> sqlx::Result<i64> {
    let (id,): (i64,) = sqlx::query_as(
        "INSERT INTO outbox (topic, aggregate_id, payload, max_attempts) VALUES ($1, $2, $3, $4) RETURNING id",
    )
    .bind(topic.as_str())
    .bind(aggregate_id)
    .bind(payload)
    .bind(topic.max_attempts())
    .fetch_one(exec)
    .await?;
    Ok(id)
}

/// `topics`에 든 토픽만 가져온다 — 처리기가 아직 없는 토픽이 dead로 빠지지 않게 한다.
pub async fn claim(pool: &PgPool, topics: &[&str], batch: i64) -> sqlx::Result<Vec<Job>> {
    sqlx::query_as(
        "WITH job AS (
           SELECT id FROM outbox
           WHERE status = 'pending' AND next_run_at <= now() AND topic = ANY($2)
           ORDER BY id FOR UPDATE SKIP LOCKED LIMIT $1)
         UPDATE outbox o SET status = 'running', locked_until = now() + interval '5 min', attempts = attempts + 1
         FROM job WHERE o.id = job.id
         RETURNING o.id, o.topic, o.aggregate_id, o.payload, o.attempts, o.max_attempts, o.next_run_at",
    )
    .bind(batch)
    .bind(topics)
    .fetch_all(pool)
    .await
}

/// 성공. false면 잠금이 만료돼 다른 워커가 가져간 것이므로 결과를 버린다.
pub async fn complete(pool: &PgPool, job: &Job) -> sqlx::Result<bool> {
    let r = sqlx::query(
        "UPDATE outbox SET status = 'done', done_at = now(), locked_until = NULL
         WHERE id = $1 AND attempts = $2 AND status = 'running'",
    )
    .bind(job.id)
    .bind(job.attempts)
    .execute(pool)
    .await?;
    Ok(r.rows_affected() == 1)
}

#[derive(Debug, PartialEq, Eq)]
pub enum FailOutcome {
    Retry,
    Dead,
    /// 펜싱에 걸림 — 다른 워커가 이미 가져갔다
    Lost,
}

/// 실패. 시도 횟수가 한도에 닿거나 `give_up`(영구 오류)이면 `dead`(호출한 쪽이 토픽별 on_dead를 실행한다).
pub async fn fail(
    pool: &PgPool,
    job: &Job,
    error: &str,
    give_up: bool,
) -> sqlx::Result<FailOutcome> {
    let dead = give_up || job.attempts >= job.max_attempts;
    let delay = backoff(job.attempts);
    let r = sqlx::query(
        "UPDATE outbox SET status = CASE WHEN $3 THEN 'dead' ELSE 'pending' END,
                next_run_at = now() + make_interval(secs => $4),
                locked_until = NULL, last_error = left($5, 2000)
         WHERE id = $1 AND attempts = $2 AND status = 'running'",
    )
    .bind(job.id)
    .bind(job.attempts)
    .bind(dead)
    .bind(delay.as_secs() as f64)
    .bind(error)
    .execute(pool)
    .await?;
    Ok(match (r.rows_affected(), dead) {
        (0, _) => FailOutcome::Lost,
        (_, true) => FailOutcome::Dead,
        _ => FailOutcome::Retry,
    })
}

/// 잠금이 지난 `running` 작업 = 워커가 죽었다 → 다시 `pending`
pub async fn reclaim_stuck(pool: &PgPool) -> sqlx::Result<u64> {
    let r = sqlx::query(
        "UPDATE outbox SET status = 'pending', locked_until = NULL
         WHERE status = 'running' AND locked_until < now()",
    )
    .execute(pool)
    .await?;
    Ok(r.rows_affected())
}
