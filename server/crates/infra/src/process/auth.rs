//! 휴대폰 인증 (BR-10~12): 6자리, 3분, 5회 틀리면 무효, 재전송 60초, 번호당 하루 10회.
//! 남용 방지(SMS 펌핑): 요청 IP별 10분·하루 건수, 1시간 안 서로 다른 번호 수, 전체 분당 건수.
//! IP는 키 해시로만 남긴다(IPv6는 /64 단위). 막힌 요청은 `otp_send_blocks`에 남겨 어드민에서 본다
use super::{Ctx, PResult, ProcessError};
use domain::phone::Phone;
use integrations::messaging::{Body, OutboundMessage};
use serde::Serialize;
use std::net::IpAddr;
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
    /// 가맹점 알림 번호 등록 (BR-115)
    PartnerContact,
}

impl Purpose {
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "purchase" => Self::Purchase,
            "order_lookup" => Self::OrderLookup,
            "refund" => Self::Refund,
            "member_phone" => Self::MemberPhone,
            "partner_contact" => Self::PartnerContact,
            _ => return None,
        })
    }
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Purchase => "purchase",
            Self::OrderLookup => "order_lookup",
            Self::Refund => "refund",
            Self::MemberPhone => "member_phone",
            Self::PartnerContact => "partner_contact",
        }
    }
}

/// 인증 문자 한도 (환경 변수로 바꿀 수 있음). 통신사 NAT로 여러 사람이 한 IP를 쓰는 것을 감안해 넉넉히 잡는다
#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct OtpLimits {
    /// IP당 10분 (`OTP_IP_PER_10MIN`)
    pub ip_per_10min: i64,
    /// IP당 1시간 안 서로 다른 번호 (`OTP_IP_PHONES_PER_HOUR`)
    pub ip_phones_per_hour: i64,
    /// IP당 하루(KST) (`OTP_IP_PER_DAY`)
    pub ip_per_day: i64,
    /// 전체 1분 (`OTP_GLOBAL_PER_MINUTE`)
    pub global_per_minute: i64,
}

impl Default for OtpLimits {
    fn default() -> Self {
        OtpLimits {
            ip_per_10min: 10,
            ip_phones_per_hour: 5,
            ip_per_day: 30,
            global_per_minute: 200,
        }
    }
}

impl OtpLimits {
    pub fn from_env() -> Self {
        let d = Self::default();
        let get = |k: &str, v: i64| {
            std::env::var(k)
                .ok()
                .and_then(|s| s.parse().ok())
                .filter(|n: &i64| *n > 0)
                .unwrap_or(v)
        };
        OtpLimits {
            ip_per_10min: get("OTP_IP_PER_10MIN", d.ip_per_10min),
            ip_phones_per_hour: get("OTP_IP_PHONES_PER_HOUR", d.ip_phones_per_hour),
            ip_per_day: get("OTP_IP_PER_DAY", d.ip_per_day),
            global_per_minute: get("OTP_GLOBAL_PER_MINUTE", d.global_per_minute),
        }
    }
}

/// 한도용 IP 키: IPv4는 그대로, IPv6는 앞 64비트 (한 사용자가 받는 대역)
pub fn ip_key(ip: IpAddr) -> String {
    match ip {
        IpAddr::V4(v4) => v4.to_string(),
        IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => v4.to_string(),
            None => {
                let s = v6.segments();
                format!("{:x}:{:x}:{:x}:{:x}::/64", s[0], s[1], s[2], s[3])
            }
        },
    }
}

fn limited(code: &'static str) -> ProcessError {
    let msg = if code == "OTP_BUSY" {
        "지금 인증 요청이 많아요. 잠시 뒤 다시 시도해 주세요"
    } else {
        "인증 요청이 너무 많아요. 잠시 뒤 다시 시도해 주세요"
    };
    ProcessError::rule(429, code, msg)
}

pub struct OtpSent {
    pub verification_id: Uuid,
}

pub struct Verified {
    pub phone_hash: Vec<u8>,
    pub purpose: Purpose,
}

/// IP를 모를 때 (내부 호출·테스트). 번호별·전체 한도만 본다
pub async fn send_otp(ctx: &Ctx, phone: &Phone, purpose: Purpose) -> PResult<OtpSent> {
    send_otp_from(ctx, phone, purpose, None).await
}

/// 막힌 요청 기록 (한도 검사 트랜잭션과 따로 남긴다)
async fn record_block(ctx: &Ctx, ip_hash: Option<&[u8]>, reason: &str) -> PResult<()> {
    sqlx::query("INSERT INTO otp_send_blocks (ip_hash, reason) VALUES ($1, $2)")
        .bind(ip_hash)
        .bind(reason)
        .execute(&ctx.pool)
        .await?;
    Ok(())
}

pub async fn send_otp_from(
    ctx: &Ctx,
    phone: &Phone,
    purpose: Purpose,
    ip: Option<IpAddr>,
) -> PResult<OtpSent> {
    let phone_hash = ctx.crypto.hash(phone.as_str());
    let ip_hash = ip.map(|ip| ctx.crypto.hash(&format!("otp-ip:{}", ip_key(ip))));
    let lim = &ctx.settings.otp_limits;
    let day_start = domain::time::kst_day_start(chrono::Utc::now());
    // 같은 번호·같은 IP 요청을 차례로 처리해 동시에 보내도 한도를 넘지 않게 (번호 → IP 순서로 잠가 교착 없음)
    let mut tx = ctx.pool.begin().await?;
    sqlx::query("SELECT pg_advisory_xact_lock(hashtext('otp-phone:' || encode($1, 'hex')))")
        .bind(&phone_hash)
        .execute(&mut *tx)
        .await?;
    if let Some(h) = &ip_hash {
        sqlx::query("SELECT pg_advisory_xact_lock(hashtext('otp-ip:' || encode($1, 'hex')))")
            .bind(h)
            .execute(&mut *tx)
            .await?;
    }
    let (global,): (i64,) = sqlx::query_as(
        "SELECT count(*) FROM phone_verifications WHERE created_at > now() - interval '1 minute'",
    )
    .fetch_one(&mut *tx)
    .await?;
    if global >= lim.global_per_minute {
        drop(tx);
        tracing::error!(
            global,
            limit = lim.global_per_minute,
            "인증 문자 전체 한도 도달: 남용 공격 여부 확인 필요"
        );
        record_block(ctx, ip_hash.as_deref(), "global").await?;
        return Err(limited("OTP_BUSY"));
    }
    if let Some(h) = &ip_hash {
        let (burst, phones, day): (i64, i64, i64) = sqlx::query_as(
            "SELECT count(*) FILTER (WHERE created_at > now() - interval '10 minutes'),
                    count(DISTINCT phone_hash) FILTER (WHERE created_at > now() - interval '1 hour'),
                    count(*) FILTER (WHERE created_at >= $2)
             FROM phone_verifications WHERE ip_hash = $1 AND created_at >= LEAST($2, now() - interval '1 hour')",
        )
        .bind(h)
        .bind(day_start)
        .fetch_one(&mut *tx)
        .await?;
        let new_phone: bool = sqlx::query_as::<_, (bool,)>(
            "SELECT NOT EXISTS (SELECT 1 FROM phone_verifications
                WHERE ip_hash = $1 AND phone_hash = $2 AND created_at > now() - interval '1 hour')",
        )
        .bind(h)
        .bind(&phone_hash)
        .fetch_one(&mut *tx)
        .await?
        .0;
        let reason = if burst >= lim.ip_per_10min {
            Some("ip_burst")
        } else if new_phone && phones >= lim.ip_phones_per_hour {
            Some("ip_phones")
        } else if day >= lim.ip_per_day {
            Some("ip_daily")
        } else {
            None
        };
        if let Some(reason) = reason {
            drop(tx);
            tracing::warn!(reason, ip = %hex::encode(&h[..4]), "인증 문자 IP 한도");
            record_block(ctx, Some(h), reason).await?;
            return Err(limited("OTP_IP_LIMIT"));
        }
    }
    let (recent, today): (bool, i64) = sqlx::query_as(
        "SELECT COALESCE(bool_or(created_at > now() - make_interval(secs => $2)), false),
                count(*) FILTER (WHERE created_at >= $3)
         FROM phone_verifications WHERE phone_hash = $1 AND created_at >= $3 - interval '1 day'",
    )
    .bind(&phone_hash)
    .bind(RESEND_AFTER_SECS as f64)
    .bind(day_start)
    .fetch_one(&mut *tx)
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
        "INSERT INTO phone_verifications (id, phone_hash, purpose, code_hash, expires_at, ip_hash)
         VALUES ($1, $2, $3, $4, now() + make_interval(secs => $5), $6)",
    )
    .bind(id)
    .bind(&phone_hash)
    .bind(purpose.as_str())
    .bind(ctx.crypto.hash(&format!("{id}:{code}")))
    .bind(OTP_TTL_SECS as f64)
    .bind(ip_hash.as_deref())
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;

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

// ---------- 어드민: 인증 문자 현황 ----------

#[derive(Debug, Clone, Serialize, sqlx::FromRow, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct OtpIpStat {
    /// IP 해시 앞 8자리 (원문 IP는 저장하지 않음)
    pub ip: String,
    pub sent: i64,
    pub blocked: i64,
}

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct OtpOverview {
    pub limits: OtpLimits,
    /// 최근 1시간 발송
    pub sent_last_hour: i64,
    /// 최근 1시간 차단 (사유별: ip_burst · ip_phones · ip_daily · global)
    pub blocked_last_hour: i64,
    pub blocked_by_reason: std::collections::BTreeMap<String, i64>,
    /// 최근 24시간 차단이 많은 IP 상위 10
    pub top_ips: Vec<OtpIpStat>,
}

/// 인증 문자 현황 (운영·CS·재무·조회)
pub async fn otp_overview(ctx: &Ctx, admin: &super::admin_auth::AdminUser) -> PResult<OtpOverview> {
    use super::admin_auth::Role;
    admin.require(&[Role::Ops, Role::Cs, Role::Viewer, Role::Finance])?;
    let (sent,): (i64,) = sqlx::query_as(
        "SELECT count(*) FROM phone_verifications WHERE created_at > now() - interval '1 hour'",
    )
    .fetch_one(&ctx.pool)
    .await?;
    let reasons: Vec<(String, i64)> = sqlx::query_as(
        "SELECT reason, count(*) FROM otp_send_blocks WHERE created_at > now() - interval '1 hour' GROUP BY reason",
    )
    .fetch_all(&ctx.pool)
    .await?;
    let top_ips: Vec<OtpIpStat> = sqlx::query_as(
        "WITH b AS (SELECT ip_hash, count(*) AS n FROM otp_send_blocks
                     WHERE created_at > now() - interval '1 day' AND ip_hash IS NOT NULL GROUP BY ip_hash),
              s AS (SELECT ip_hash, count(*) AS n FROM phone_verifications
                     WHERE created_at > now() - interval '1 day' AND ip_hash IN (SELECT ip_hash FROM b) GROUP BY ip_hash)
         SELECT left(encode(b.ip_hash, 'hex'), 8) AS ip, COALESCE(s.n, 0) AS sent, b.n AS blocked
         FROM b LEFT JOIN s USING (ip_hash) ORDER BY b.n DESC, ip LIMIT 10",
    )
    .fetch_all(&ctx.pool)
    .await?;
    Ok(OtpOverview {
        limits: ctx.settings.otp_limits.clone(),
        sent_last_hour: sent,
        blocked_last_hour: reasons.iter().map(|r| r.1).sum(),
        blocked_by_reason: reasons.into_iter().collect(),
        top_ips,
    })
}

#[cfg(test)]
mod ip_tests {
    use super::ip_key;

    #[test]
    fn ipv6_grouped_by_64() {
        let a = ip_key("2001:db8:1:2:aaaa::1".parse().unwrap());
        let b = ip_key("2001:db8:1:2:bbbb::9".parse().unwrap());
        assert_eq!(a, b);
        assert_eq!(a, "2001:db8:1:2::/64");
        assert_eq!(ip_key("::ffff:1.2.3.4".parse().unwrap()), "1.2.3.4");
        assert_eq!(ip_key("1.2.3.4".parse().unwrap()), "1.2.3.4");
    }
}
