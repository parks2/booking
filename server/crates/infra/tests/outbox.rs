use domain::outbox::Topic;
use infra::outbox::{self, FailOutcome};
use sqlx::PgPool;
use uuid::Uuid;

const ALL: &[&str] = &["coupon.issue", "notification.send"];

#[sqlx::test(migrator = "infra::db::MIGRATOR")]
async fn claim_complete_and_fencing(pool: PgPool) {
    let agg = Uuid::now_v7();
    outbox::enqueue(
        &pool,
        Topic::CouponIssue,
        agg,
        serde_json::json!({ "couponId": agg }),
    )
    .await
    .unwrap();

    let jobs = outbox::claim(&pool, ALL, 10).await.unwrap();
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0].attempts, 1);
    assert_eq!(jobs[0].max_attempts, 8);
    // 이미 running이라 다시 가져가지 않는다
    assert!(outbox::claim(&pool, ALL, 10).await.unwrap().is_empty());

    // 잠금 만료 → 다른 워커가 다시 가져감 → 처음 워커의 완료는 버려진다
    sqlx::query("UPDATE outbox SET locked_until = now() - interval '1 s'")
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(outbox::reclaim_stuck(&pool).await.unwrap(), 1);
    let again = outbox::claim(&pool, ALL, 10).await.unwrap();
    assert_eq!(again[0].attempts, 2);
    assert!(
        !outbox::complete(&pool, &jobs[0]).await.unwrap(),
        "stale worker must be fenced"
    );
    assert!(outbox::complete(&pool, &again[0]).await.unwrap());
}

#[sqlx::test(migrator = "infra::db::MIGRATOR")]
async fn fail_retries_then_dies(pool: PgPool) {
    outbox::enqueue(
        &pool,
        Topic::NotificationSend,
        Uuid::now_v7(),
        serde_json::json!({}),
    )
    .await
    .unwrap();
    for attempt in 1..=3 {
        sqlx::query("UPDATE outbox SET next_run_at = now()")
            .execute(&pool)
            .await
            .unwrap();
        let job = outbox::claim(&pool, ALL, 1).await.unwrap().remove(0);
        assert_eq!(job.attempts, attempt);
        let out = outbox::fail(&pool, &job, "solapi 503", false)
            .await
            .unwrap();
        assert_eq!(
            out,
            if attempt < 3 {
                FailOutcome::Retry
            } else {
                FailOutcome::Dead
            }
        );
    }
    let (status, err): (String, String) = sqlx::query_as("SELECT status, last_error FROM outbox")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!((status.as_str(), err.as_str()), ("dead", "solapi 503"));
}

#[sqlx::test(migrator = "infra::db::MIGRATOR")]
async fn claim_skips_topics_without_handler(pool: PgPool) {
    outbox::enqueue(
        &pool,
        Topic::BookingCreate,
        Uuid::now_v7(),
        serde_json::json!({}),
    )
    .await
    .unwrap();
    assert!(outbox::claim(&pool, &["coupon.issue"], 10)
        .await
        .unwrap()
        .is_empty());
    assert_eq!(
        outbox::claim(&pool, &["booking.create"], 10)
            .await
            .unwrap()
            .len(),
        1
    );
}
