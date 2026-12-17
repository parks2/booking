//! 멱등키 (BR-05, R-12). 키는 요청한 사람(principal) 단위로 구분한다.
use sha2::{Digest, Sha256};
use sqlx::PgPool;

#[derive(Debug, PartialEq)]
pub enum Begin {
    /// 처음 온 요청 → 처리하고 `complete`를 부른다
    Proceed,
    /// 이미 끝난 요청 → 처음 응답을 그대로 돌려준다
    Replay {
        status: u16,
        body: serde_json::Value,
    },
    /// 같은 키로 처리 중 → 409
    InProgress,
    /// 같은 키에 다른 요청 → 422 IDEMPOTENCY_CONFLICT
    Mismatch,
}

pub fn request_hash(body: &serde_json::Value) -> Vec<u8> {
    Sha256::digest(body.to_string().as_bytes()).to_vec()
}

pub async fn begin(
    pool: &PgPool,
    scope: &str,
    principal: &str,
    key: &str,
    req_hash: &[u8],
) -> sqlx::Result<Begin> {
    let inserted = sqlx::query(
        "INSERT INTO idempotency_keys (scope, principal, key, request_hash, expires_at)
         VALUES ($1, $2, $3, $4, now() + interval '24 hours') ON CONFLICT DO NOTHING",
    )
    .bind(scope)
    .bind(principal)
    .bind(key)
    .bind(req_hash)
    .execute(pool)
    .await?
    .rows_affected();
    if inserted == 1 {
        return Ok(Begin::Proceed);
    }
    let row: Option<(Vec<u8>, Option<i32>, Option<serde_json::Value>, bool, bool)> = sqlx::query_as(
        "SELECT request_hash, response_status, response_body, completed_at IS NOT NULL, expires_at < now()
         FROM idempotency_keys WHERE scope = $1 AND principal = $2 AND key = $3",
    )
    .bind(scope)
    .bind(principal)
    .bind(key)
    .fetch_optional(pool)
    .await?;
    let Some((hash, status, body, completed, expired)) = row else {
        return Box::pin(begin(pool, scope, principal, key, req_hash)).await;
    };
    if expired {
        sqlx::query("DELETE FROM idempotency_keys WHERE scope = $1 AND principal = $2 AND key = $3 AND expires_at < now()")
            .bind(scope)
            .bind(principal)
            .bind(key)
            .execute(pool)
            .await?;
        return Box::pin(begin(pool, scope, principal, key, req_hash)).await;
    }
    if hash != req_hash {
        return Ok(Begin::Mismatch);
    }
    if completed {
        return Ok(Begin::Replay {
            status: status.unwrap_or(200) as u16,
            body: body.unwrap_or_default(),
        });
    }
    // 60초 넘게 처리 중이면 잠금 회수
    let reclaimed = sqlx::query(
        "UPDATE idempotency_keys SET locked_at = now()
         WHERE scope = $1 AND principal = $2 AND key = $3 AND completed_at IS NULL AND locked_at < now() - interval '60 seconds'",
    )
    .bind(scope)
    .bind(principal)
    .bind(key)
    .execute(pool)
    .await?
    .rows_affected();
    Ok(if reclaimed == 1 {
        Begin::Proceed
    } else {
        Begin::InProgress
    })
}

/// 응답 저장. 서버 오류(5xx)는 저장하지 않고 키를 지워 다시 시도할 수 있게 한다
pub async fn complete(
    pool: &PgPool,
    scope: &str,
    principal: &str,
    key: &str,
    status: u16,
    body: &serde_json::Value,
) -> sqlx::Result<()> {
    if status >= 500 {
        sqlx::query(
            "DELETE FROM idempotency_keys WHERE scope = $1 AND principal = $2 AND key = $3",
        )
        .bind(scope)
        .bind(principal)
        .bind(key)
        .execute(pool)
        .await?;
        return Ok(());
    }
    sqlx::query(
        "UPDATE idempotency_keys SET response_status = $4, response_body = $5, completed_at = now()
         WHERE scope = $1 AND principal = $2 AND key = $3",
    )
    .bind(scope)
    .bind(principal)
    .bind(key)
    .bind(status as i32)
    .bind(body)
    .execute(pool)
    .await?;
    Ok(())
}
