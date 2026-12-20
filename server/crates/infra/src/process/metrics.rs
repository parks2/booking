//! 운영 지표 (Prometheus 텍스트 형식). 모니터링 서버만 읽는다(`METRICS_TOKEN`).
//! 모든 쿼리는 부분 인덱스·BRIN·최근 1시간 범위로 큰 테이블을 훑지 않는다 (마이그레이션 0025).
use super::PResult;
use sqlx::PgPool;
use std::fmt::Write;

fn gauge(out: &mut String, name: &str, help: &str, rows: &[(Option<&str>, f64)]) {
    let _ = writeln!(out, "# HELP {name} {help}\n# TYPE {name} gauge");
    for (label, v) in rows {
        match label {
            Some(l) => {
                let _ = writeln!(out, "{name}{{{l}}} {v}");
            }
            None => {
                let _ = writeln!(out, "{name} {v}");
            }
        }
    }
}

pub async fn render(pool: &PgPool) -> PResult<String> {
    let mut out = String::new();

    let (pending, running, dead): (i64, i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM outbox WHERE status = 'pending'),
                (SELECT count(*) FROM outbox WHERE status = 'running'),
                (SELECT count(*) FROM outbox WHERE status = 'dead')",
    )
    .fetch_one(pool)
    .await?;
    gauge(
        &mut out,
        "booking_outbox_jobs",
        "outbox 작업 수 (pending: 대기·재시도 예약, dead: 사람이 봐야 함)",
        &[
            (Some("status=\"pending\""), pending as f64),
            (Some("status=\"running\""), running as f64),
            (Some("status=\"dead\""), dead as f64),
        ],
    );
    let lag: f64 = sqlx::query_scalar(
        "SELECT COALESCE(EXTRACT(EPOCH FROM now() - min(next_run_at)), 0)::float8
         FROM outbox WHERE status = 'pending' AND next_run_at <= now()",
    )
    .fetch_one(pool)
    .await?;
    gauge(
        &mut out,
        "booking_outbox_ready_lag_seconds",
        "실행할 때가 지났는데 아직 안 돈 가장 오래된 작업의 대기 시간 (worker 멈춤 감지)",
        &[(None, lag)],
    );

    let notif: Vec<(String, i64)> = sqlx::query_as(
        "SELECT status, count(*) FROM notifications WHERE created_at > now() - interval '1 hour' GROUP BY 1",
    )
    .fetch_all(pool)
    .await?;
    let rows: Vec<(String, f64)> = ["queued", "sending", "accepted", "delivered", "failed"]
        .iter()
        .map(|s| {
            let n = notif.iter().find(|(k, _)| k == s).map_or(0, |(_, n)| *n);
            (format!("status=\"{s}\""), n as f64)
        })
        .collect();
    let refs: Vec<(Option<&str>, f64)> = rows.iter().map(|(l, v)| (Some(l.as_str()), *v)).collect();
    gauge(
        &mut out,
        "booking_notifications_last_hour",
        "최근 1시간에 만든 발송 건수 (상태별)",
        &refs,
    );

    let orders: Vec<(String, i64)> = sqlx::query_as(
        "SELECT status, count(*) FROM orders WHERE created_at > now() - interval '1 hour' GROUP BY 1",
    )
    .fetch_all(pool)
    .await?;
    let rows: Vec<(String, f64)> = orders
        .iter()
        .map(|(s, n)| (format!("status=\"{s}\""), *n as f64))
        .collect();
    let refs: Vec<(Option<&str>, f64)> = rows.iter().map(|(l, v)| (Some(l.as_str()), *v)).collect();
    gauge(
        &mut out,
        "booking_orders_last_hour",
        "최근 1시간에 만든 주문 수 (상태별)",
        &refs,
    );

    let overdue: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM refunds WHERE status NOT IN ('completed','rejected') AND due_at < now()",
    )
    .fetch_one(pool)
    .await?;
    gauge(
        &mut out,
        "booking_refunds_overdue",
        "처리 기한이 지난 환불 수",
        &[(None, overdue as f64)],
    );
    let _ = writeln!(
        out,
        "# HELP booking_build_info 실행 중인 버전\n# TYPE booking_build_info gauge\nbooking_build_info{{version=\"{}\"}} 1",
        env!("CARGO_PKG_VERSION")
    );
    Ok(out)
}
