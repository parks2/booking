//! 휴대폰 인증 (BR-10~12): 6자리, 3분, 5회 틀리면 무효, 재전송 60초, 번호당 하루 10회
use super::{Ctx, PResult, ProcessError};
use domain::phone::Phone;
use integrations::messaging::{Body, OutboundMessage};
use uuid::Uuid;

pub const OTP_TTL_SECS: i64 = 180;
pub const RESEND_AFTER_SECS: i64 = 60;
pub const DAILY_LIMIT: i64 = 10;
pub const MAX_ATTEMPTS: i32 = 5;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Purpose {
    Purchase,
    OrderLookup,
    Refund,
    MemberPhone,
}

impl Purpose {
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "purchase" => Self::Purchase,
            "order_lookup" => Self::OrderLookup,
            "refund" => Self::Refund,
            "member_phone" => Self::MemberPhone,
            _ => return None,
        })
    }
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Purchase => "purchase",
            Self::OrderLookup => "order_lookup",
            Self::Refund => "refund",
            Self::MemberPhone => "member_phone",
        }
    }
}

pub struct OtpSent {
    pub verification_id: Uuid,
}

pub struct Verified {
    pub phone_hash: Vec<u8>,
    pub purpose: Purpose,
}

pub async fn send_otp(ctx: &Ctx, phone: &Phone, purpose: Purpose) -> PResult<OtpSent> {
    let phone_hash = ctx.crypto.hash(phone.as_str());
    let (recent, today): (bool, i64) = sqlx::query_as(
        "SELECT COALESCE(bool_or(created_at > now() - make_interval(secs => $2)), false),
                count(*) FILTER (WHERE created_at >= $3)
         FROM phone_verifications WHERE phone_hash = $1 AND created_at >= $3 - interval '1 day'",
    )
    .bind(&phone_hash)
    .bind(RESEND_AFTER_SECS as f64)
    .bind(domain::time::kst_day_start(chrono::Utc::now()))
    .fetch_one(&ctx.pool)
    .await?;
    if recent {
        return Err(ProcessError::rule(
            429,
            "OTP_TOO_SOON",
            "인증번호는 1분 뒤에 다시 받을 수 있어요",
        ));
    }
    if today >= DAILY_LIMIT {
        return Err(ProcessError::rule(
            429,
            "OTP_DAILY_LIMIT",
            "오늘은 인증번호를 더 받을 수 없어요",
        ));
    }

    let id = Uuid::now_v7();
    let code = domain::code::otp_code(&mut rand::thread_rng());
    sqlx::query(
        "INSERT INTO phone_verifications (id, phone_hash, purpose, code_hash, expires_at)
         VALUES ($1, $2, $3, $4, now() + make_interval(secs => $5))",
    )
    .bind(id)
    .bind(&phone_hash)
    .bind(purpose.as_str())
    .bind(ctx.crypto.hash(&format!("{id}:{code}")))
    .bind(OTP_TTL_SECS as f64)
    .execute(&ctx.pool)
    .await?;

    // M-09: 사용자가 기다리는 메시지라 outbox를 거치지 않고 바로 보낸다
    let text = format!(
        "[{}] 인증번호 [{}]를 입력해 주세요.",
        ctx.settings.service_name, code
    );
    let m = &ctx.ext.messenger;
    let rid = m.prepare().await?;
    m.send(
        &rid,
        &OutboundMessage {
            to: phone.as_str().into(),
            body: Body::Sms { text },
        },
    )
    .await?;
    Ok(OtpSent {
        verification_id: id,
    })
}

pub async fn verify_otp(ctx: &Ctx, verification_id: Uuid, code: &str) -> PResult<Verified> {
    let mut tx = ctx.pool.begin().await?;
    let row: Option<(Vec<u8>, String, Vec<u8>, i32, bool, bool)> = sqlx::query_as(
        "SELECT phone_hash, purpose, code_hash, attempts, expires_at < now(), verified_at IS NOT NULL
         FROM phone_verifications WHERE id = $1 FOR UPDATE",
    )
    .bind(verification_id)
    .fetch_optional(&mut *tx)
    .await?;
    let invalid = || ProcessError::rule(400, "OTP_INVALID", "인증번호가 맞지 않아요");
    let Some((phone_hash, purpose, code_hash, attempts, expired, used)) = row else {
        return Err(invalid());
    };
    if used || attempts >= MAX_ATTEMPTS {
        return Err(invalid());
    }
    if expired {
        return Err(ProcessError::rule(
            400,
            "OTP_EXPIRED",
            "인증번호 유효시간이 지났어요. 다시 받아 주세요",
        ));
    }
    if !ctx
        .crypto
        .hash_matches(&format!("{verification_id}:{}", code.trim()), &code_hash)
    {
        sqlx::query("UPDATE phone_verifications SET attempts = attempts + 1 WHERE id = $1")
            .bind(verification_id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        return Err(invalid());
    }
    sqlx::query("UPDATE phone_verifications SET verified_at = now() WHERE id = $1")
        .bind(verification_id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(Verified {
        phone_hash,
        purpose: Purpose::parse(&purpose).unwrap_or(Purpose::Purchase),
    })
}
