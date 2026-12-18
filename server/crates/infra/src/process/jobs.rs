//! outbox 토픽 → 처리 함수 연결과 실행 (worker와 테스트가 같이 쓴다)
use super::{bookings, coupon_page, coupons, notifications, refunds, Ctx, ProcessError};
use crate::outbox::{self, FailOutcome, Job};
use domain::outbox::Topic;
use uuid::Uuid;

/// 처리기가 있는 토픽 (03-architecture §2의 7개 모두)
pub const HANDLED: &[Topic] = &Topic::ALL;

pub fn handled_topic_names() -> Vec<&'static str> {
    HANDLED.iter().map(|t| t.as_str()).collect()
}

fn id_of(job: &Job, key: &str) -> Result<Uuid, ProcessError> {
    job.payload
        .get(key)
        .and_then(|v| v.as_str())
        .and_then(|s| Uuid::parse_str(s).ok())
        .ok_or_else(|| ProcessError::Other(anyhow::anyhow!("payload에 {key} 없음")))
}

async fn handle(ctx: &Ctx, job: &Job) -> Result<(), ProcessError> {
    match Topic::parse(&job.topic) {
        Some(Topic::CouponIssue) => coupons::issue(ctx, id_of(job, "couponId")?).await,
        Some(Topic::NotificationSend) => {
            notifications::send(ctx, id_of(job, "notificationId")?).await
        }
        Some(Topic::PaymentCancel) => refunds::pg_cancel(ctx, id_of(job, "refundId")?).await,
        Some(Topic::BookingCreate) => bookings::create(ctx, id_of(job, "bookingId")?).await,
        Some(Topic::VendorCancel) => refunds::vendor_cancel(ctx, id_of(job, "refundId")?).await,
        Some(Topic::VendorExtend) => {
            coupon_page::vendor_extend(ctx, id_of(job, "extensionId")?).await
        }
        Some(Topic::SupplierCancel) => {
            bookings::supplier_cancel(ctx, id_of(job, "refundId")?).await
        }
        _ => Err(ProcessError::Other(anyhow::anyhow!(
            "처리기 없음: {}",
            job.topic
        ))),
    }
}

/// 토픽별 on_dead (03-architecture §2 표)
async fn on_dead(ctx: &Ctx, job: &Job, error: &str) -> Result<(), ProcessError> {
    match Topic::parse(&job.topic) {
        Some(Topic::CouponIssue) => {
            coupons::on_issue_dead(ctx, id_of(job, "couponId")?, error).await
        }
        Some(Topic::NotificationSend) => {
            notifications::on_send_dead(ctx, id_of(job, "notificationId")?, error).await
        }
        Some(Topic::PaymentCancel) => {
            refunds::on_cancel_dead(ctx, id_of(job, "refundId")?, error).await
        }
        Some(Topic::VendorCancel) => {
            refunds::on_vendor_cancel_dead(ctx, id_of(job, "refundId")?, error).await
        }
        Some(Topic::VendorExtend) => {
            coupon_page::on_extend_dead(ctx, id_of(job, "extensionId")?, error).await
        }
        Some(Topic::BookingCreate) => {
            bookings::on_create_dead(ctx, id_of(job, "bookingId")?, error).await
        }
        Some(Topic::SupplierCancel) => {
            bookings::on_supplier_cancel_dead(ctx, id_of(job, "refundId")?, error).await
        }
        _ => Ok(()),
    }
}

/// 영구 오류는 재시도하지 않고 바로 dead (BR-28: 번호 오류 등)
fn is_permanent(e: &ProcessError) -> bool {
    match e {
        ProcessError::External(x) => x.is_permanent(),
        ProcessError::Rule(..) | ProcessError::LinkGone(..) => true,
        _ => false,
    }
}

pub async fn run_job(ctx: &Ctx, job: &Job) -> anyhow::Result<()> {
    match handle(ctx, job).await {
        Ok(()) => {
            if !outbox::complete(&ctx.pool, job).await? {
                tracing::warn!(job = job.id, "fenced: result discarded");
            }
        }
        Err(e) => {
            let msg = e.to_string();
            match outbox::fail(&ctx.pool, job, &msg, is_permanent(&e)).await? {
                FailOutcome::Dead => {
                    tracing::error!(job = job.id, topic = %job.topic, error = %msg, "job dead");
                    on_dead(ctx, job, &msg).await?;
                }
                FailOutcome::Retry => {
                    tracing::warn!(job = job.id, topic = %job.topic, error = %msg, "retry scheduled")
                }
                FailOutcome::Lost => tracing::warn!(job = job.id, "fenced on failure"),
            }
        }
    }
    Ok(())
}

/// 지금 실행할 수 있는 작업을 한 번 가져와 처리. 처리한 개수
pub async fn run_ready(ctx: &Ctx, batch: i64) -> anyhow::Result<usize> {
    let jobs = outbox::claim(&ctx.pool, &handled_topic_names(), batch).await?;
    for job in &jobs {
        run_job(ctx, job).await?;
    }
    Ok(jobs.len())
}

/// 테스트·로컬용: 더 할 일이 없을 때까지 (재시도 대기 중인 작업은 기다리지 않는다)
pub async fn drain(ctx: &Ctx) -> anyhow::Result<usize> {
    let mut total = 0;
    loop {
        let n = run_ready(ctx, 50).await?;
        if n == 0 {
            return Ok(total);
        }
        total += n;
    }
}
