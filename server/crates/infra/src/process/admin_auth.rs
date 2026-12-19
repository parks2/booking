//! 운영자 계정: 비밀번호(Argon2id) + TOTP(RFC 6238) 로그인, 역할(RBAC), 감사 로그(BR-54).
//! 로그인 실패는 감사 로그에 남기고, 15분 안에 5번 틀리면 잠근다.
use super::{Ctx, PResult, ProcessError};
use argon2::password_hash::{
    rand_core::OsRng, PasswordHash, PasswordHasher, PasswordVerifier, SaltString,
};
use argon2::Argon2;
use hmac::{Hmac, Mac};
use serde::Serialize;
use uuid::Uuid;

pub const TOTP_STEP: i64 = 30;
pub const MAX_FAILS: i64 = 5;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    Super,
    Ops,
    Cs,
    Finance,
    Viewer,
}

impl Role {
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "super" => Role::Super,
            "ops" => Role::Ops,
            "cs" => Role::Cs,
            "finance" => Role::Finance,
            "viewer" => Role::Viewer,
            _ => return None,
        })
    }
    pub fn as_str(self) -> &'static str {
        match self {
            Role::Super => "super",
            Role::Ops => "ops",
            Role::Cs => "cs",
            Role::Finance => "finance",
            Role::Viewer => "viewer",
        }
    }
}

/// 로그인한 운영자
#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AdminUser {
    pub id: Uuid,
    pub email: String,
    pub role: Role,
}

impl AdminUser {
    /// 역할 검사. 허용 목록에 없으면 403
    pub fn require(&self, allowed: &[Role]) -> PResult<()> {
        if self.role == Role::Super || allowed.contains(&self.role) {
            Ok(())
        } else {
            Err(ProcessError::rule(
                403,
                "FORBIDDEN",
                "이 작업을 할 권한이 없어요",
            ))
        }
    }
}

pub fn hash_password(pw: &str) -> String {
    Argon2::default()
        .hash_password(pw.as_bytes(), &SaltString::generate(&mut OsRng))
        .expect("argon2")
        .to_string()
}

fn verify_password(pw: &str, hash: &str) -> bool {
    PasswordHash::new(hash)
        .map(|h| Argon2::default().verify_password(pw.as_bytes(), &h).is_ok())
        .unwrap_or(false)
}

const B32: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";

pub fn base32(bytes: &[u8]) -> String {
    let mut out = String::new();
    let (mut buf, mut bits) = (0u32, 0);
    for &b in bytes {
        buf = (buf << 8) | b as u32;
        bits += 8;
        while bits >= 5 {
            out.push(B32[((buf >> (bits - 5)) & 31) as usize] as char);
            bits -= 5;
        }
    }
    if bits > 0 {
        out.push(B32[((buf << (5 - bits)) & 31) as usize] as char);
    }
    out
}

pub fn base32_decode(s: &str) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let (mut buf, mut bits) = (0u32, 0);
    for c in s.trim_end_matches('=').bytes() {
        let v = B32.iter().position(|&b| b == c.to_ascii_uppercase())? as u32;
        buf = (buf << 5) | v;
        bits += 5;
        if bits >= 8 {
            out.push((buf >> (bits - 8)) as u8);
            bits -= 8;
        }
    }
    Some(out)
}

/// RFC 6238 TOTP (HMAC-SHA1, 6자리, 30초)
pub fn totp(secret: &[u8], unix: i64) -> String {
    let counter = (unix / TOTP_STEP) as u64;
    let mut m = Hmac::<sha1::Sha1>::new_from_slice(secret).expect("hmac");
    m.update(&counter.to_be_bytes());
    let h = m.finalize().into_bytes();
    let off = (h[19] & 0xf) as usize;
    let bin = u32::from_be_bytes([h[off] & 0x7f, h[off + 1], h[off + 2], h[off + 3]]);
    format!("{:06}", bin % 1_000_000)
}

/// 앞뒤 한 칸(±30초)까지 허용. 맞으면 그 코드의 시간 칸(30초 단위 번호)
fn totp_step(secret: &[u8], code: &str, now: i64) -> Option<i64> {
    let code = code.trim();
    if code.len() != 6 {
        return None;
    }
    (-1..=1)
        .map(|d| now + d * TOTP_STEP)
        .find(|t| totp(secret, *t) == code)
        .map(|t| t / TOTP_STEP)
}

#[cfg(test)]
fn totp_matches(secret: &[u8], code: &str, now: i64) -> bool {
    totp_step(secret, code, now).is_some()
}

pub struct NewAdmin {
    pub user: AdminUser,
    pub password: String,
    /// 인증 앱에 넣는 비밀값 (base32)
    pub totp_secret: String,
    pub otpauth_uri: String,
}

/// 운영자 만들기 (첫 관리자는 `api admin create`). 비밀번호·TOTP 비밀값은 이때 한 번만 보여 준다
pub async fn create_admin(ctx: &Ctx, email: &str, role: Role) -> PResult<NewAdmin> {
    use rand::RngCore;
    let mut secret = [0u8; 20];
    rand::thread_rng().fill_bytes(&mut secret);
    let mut pw = [0u8; 12];
    rand::thread_rng().fill_bytes(&mut pw);
    let password = base32(&pw).to_lowercase();
    let id = Uuid::now_v7();
    let email = email.trim().to_lowercase();
    let r = sqlx::query(
        "INSERT INTO admin_users (id, email, password_hash, totp_secret_enc, role) VALUES ($1, $2, $3, $4, $5)",
    )
    .bind(id)
    .bind(&email)
    .bind(hash_password(&password))
    .bind(ctx.crypto.encrypt(&secret))
    .bind(role.as_str())
    .execute(&ctx.pool)
    .await;
    if let Err(sqlx::Error::Database(e)) = &r {
        if e.is_unique_violation() {
            return Err(ProcessError::rule(
                409,
                "EMAIL_TAKEN",
                "이미 있는 이메일이에요",
            ));
        }
    }
    r?;
    let totp_secret = base32(&secret);
    Ok(NewAdmin {
        otpauth_uri: format!(
            "otpauth://totp/{svc}:{email}?secret={totp_secret}&issuer={svc}&digits=6&period=30",
            svc = "yeogi-admin"
        ),
        user: AdminUser { id, email, role },
        password,
        totp_secret,
    })
}

/// 감사 로그 (append-only)
pub async fn audit(
    ctx: &Ctx,
    admin: Uuid,
    action: &str,
    target_type: &str,
    target_id: &str,
    detail: serde_json::Value,
) -> PResult<()> {
    sqlx::query(
        "INSERT INTO admin_audit_logs (admin_user_id, action, target_type, target_id, detail) VALUES ($1, $2, $3, $4, $5)",
    )
    .bind(admin)
    .bind(action)
    .bind(target_type)
    .bind(target_id)
    .bind(detail)
    .execute(&ctx.pool)
    .await?;
    Ok(())
}

fn bad_login() -> ProcessError {
    ProcessError::rule(
        401,
        "LOGIN_FAILED",
        "이메일·비밀번호·인증 코드를 확인해 주세요",
    )
}

/// 비밀번호 + TOTP 확인. 어떤 것이 틀렸는지는 알려 주지 않는다
pub async fn login(ctx: &Ctx, email: &str, password: &str, otp: &str) -> PResult<AdminUser> {
    let row: Option<(Uuid, String, String, Vec<u8>, String, bool)> = sqlx::query_as(
        "SELECT id, email::text, password_hash, totp_secret_enc, role, active FROM admin_users WHERE email = $1",
    )
    .bind(email.trim().to_lowercase())
    .fetch_optional(&ctx.pool)
    .await?;
    let Some((id, email, hash, secret_enc, role, active)) = row else {
        // 없는 이메일도 같은 시간이 걸리게 해시 한 번
        let _ = verify_password(password, "$argon2id$v=19$m=19456,t=2,p=1$c2FsdHNhbHRzYWx0$AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA");
        return Err(bad_login());
    };
    let (fails,): (i64,) = sqlx::query_as(
        "SELECT count(*) FROM admin_audit_logs WHERE admin_user_id = $1 AND action = 'login_failed'
           AND created_at > now() - interval '15 minutes'
           AND created_at > COALESCE((SELECT max(created_at) FROM admin_audit_logs WHERE admin_user_id = $1 AND action = 'login'), '-infinity')",
    )
    .bind(id)
    .fetch_one(&ctx.pool)
    .await?;
    if fails >= MAX_FAILS {
        return Err(ProcessError::rule(
            429,
            "LOGIN_LOCKED",
            "로그인을 여러 번 실패했어요. 15분 뒤 다시 시도해 주세요",
        ));
    }
    let secret = ctx
        .crypto
        .decrypt(&secret_enc)
        .map_err(|e| ProcessError::Other(e.into()))?;
    let step = (active && verify_password(password, &hash))
        .then(|| totp_step(&secret, otp, chrono::Utc::now().timestamp()))
        .flatten();
    // 이미 쓴 코드(같거나 이전 시간 칸)는 다시 받지 않는다. 조건부 UPDATE라 동시에 보내도 한 번만 통과
    let ok = match step {
        Some(step) => sqlx::query(
            "UPDATE admin_users SET totp_last_step = $2 WHERE id = $1 AND (totp_last_step IS NULL OR totp_last_step < $2)",
        )
        .bind(id)
        .bind(step)
        .execute(&ctx.pool)
        .await?
        .rows_affected()
            == 1,
        None => false,
    };
    if !ok {
        audit(
            ctx,
            id,
            "login_failed",
            "admin_user",
            &id.to_string(),
            serde_json::json!({}),
        )
        .await?;
        return Err(bad_login());
    }
    audit(
        ctx,
        id,
        "login",
        "admin_user",
        &id.to_string(),
        serde_json::json!({}),
    )
    .await?;
    Ok(AdminUser {
        id,
        email,
        role: Role::parse(&role).unwrap_or(Role::Viewer),
    })
}

/// 세션 절대 수명 (토큰 만료와 같음): 근무 시간 하루
pub const SESSION_TTL_SECS: i64 = 8 * 3600;
/// 이 시간 동안 요청이 없으면 세션을 끊는다
pub const SESSION_IDLE_SECS: i64 = 60 * 60;

/// 로그인 성공 뒤 세션 만들기 → 토큰의 `sid`
pub async fn create_session(ctx: &Ctx, admin_id: Uuid) -> PResult<Uuid> {
    let sid = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO admin_sessions (id, admin_user_id, expires_at) VALUES ($1, $2, now() + make_interval(secs => $3))",
    )
    .bind(sid)
    .bind(admin_id)
    .bind(SESSION_TTL_SECS as f64)
    .execute(&ctx.pool)
    .await?;
    Ok(sid)
}

/// 토큰의 세션이 살아 있고 운영자가 활성인지. 살아 있으면 마지막 사용 시각을 (1분에 한 번만) 갱신
pub async fn session_admin(ctx: &Ctx, admin_id: Uuid, sid: Uuid) -> PResult<Option<AdminUser>> {
    let row: Option<(String, String)> = sqlx::query_as(
        "UPDATE admin_sessions s
            SET last_seen_at = CASE WHEN s.last_seen_at < now() - interval '1 minute' THEN now() ELSE s.last_seen_at END
           FROM admin_users u
          WHERE s.id = $1 AND s.admin_user_id = $2 AND u.id = s.admin_user_id AND u.active
            AND s.revoked_at IS NULL AND s.expires_at > now()
            AND s.last_seen_at > now() - make_interval(secs => $3)
         RETURNING u.email::text, u.role",
    )
    .bind(sid)
    .bind(admin_id)
    .bind(SESSION_IDLE_SECS as f64)
    .fetch_optional(&ctx.pool)
    .await?;
    Ok(row.map(|(email, role)| AdminUser {
        id: admin_id,
        email,
        role: Role::parse(&role).unwrap_or(Role::Viewer),
    }))
}

/// 로그아웃: 이 세션만, 또는 `all`이면 이 운영자의 모든 세션. 끊은 세션 수
pub async fn logout(ctx: &Ctx, admin: &AdminUser, sid: Uuid, all: bool) -> PResult<i64> {
    let n = sqlx::query(
        "UPDATE admin_sessions SET revoked_at = now(), revoked_reason = $3
          WHERE admin_user_id = $1 AND revoked_at IS NULL AND ($4 OR id = $2)",
    )
    .bind(admin.id)
    .bind(sid)
    .bind(if all { "logout_all" } else { "logout" })
    .bind(all)
    .execute(&ctx.pool)
    .await?
    .rows_affected() as i64;
    audit(
        ctx,
        admin.id,
        if all { "logout_all" } else { "logout" },
        "admin_user",
        &admin.id.to_string(),
        serde_json::json!({ "sessions": n }),
    )
    .await?;
    Ok(n)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// RFC 6238 부록 B (SHA1, 비밀값 "12345678901234567890") — 8자리 값의 뒤 6자리
    #[test]
    fn totp_rfc6238_vectors() {
        let s = b"12345678901234567890";
        assert_eq!(totp(s, 59), "287082");
        assert_eq!(totp(s, 1111111109), "081804");
        assert_eq!(totp(s, 1234567890), "005924");
        assert_eq!(totp(s, 2000000000), "279037");
        assert!(totp_matches(s, "287082", 59 + 30));
        assert!(!totp_matches(s, "287082", 59 + 90));
    }

    #[test]
    fn base32_and_password() {
        assert_eq!(base32(b"foobar"), "MZXW6YTBOI");
        assert_eq!(base32_decode("MZXW6YTBOI").unwrap(), b"foobar");
        let h = hash_password("pw-1");
        assert!(verify_password("pw-1", &h));
        assert!(!verify_password("pw-2", &h));
    }
}
