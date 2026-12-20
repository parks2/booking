//! 가맹점 어드민 계정 (08-partner-admin, 05-api §3): 아이디 + 비밀번호(Argon2id) 로그인, 서버 세션.
//! 운영자(운영·관리자)가 계정을 만들거나 비밀번호를 초기화하면 임시 비밀번호를 한 번만 보여 주고,
//! 가맹점은 첫 로그인에서 비밀번호를 바꿔야 다른 화면을 쓸 수 있다. 정산은 대표(owner) 계정만 본다.
//! 로그인 잠금은 운영자와 같다: 15분 안에 계정+IP 5번, 계정 전체 20번, IP 전체 20번.
use super::admin_auth::{self, audit, hash_password, verify_password, AdminUser, Role};
use super::{Ctx, PResult, ProcessError};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

pub const MAX_FAILS_PER_IP: i64 = 5;
pub const MAX_FAILS_PER_ACCOUNT: i64 = 20;
pub const MAX_FAILS_FROM_IP: i64 = 20;
/// 세션 절대 수명: 매장 영업일 하루
pub const SESSION_TTL_SECS: i64 = 12 * 3600;
/// 이 시간 동안 요청이 없으면 세션을 끊는다
pub const SESSION_IDLE_SECS: i64 = 2 * 3600;
pub const MIN_PASSWORD_LEN: usize = 10;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum PartnerRole {
    /// 대표: 정산·직원 계정
    Owner,
    /// 직원: 쿠폰 확인·예약
    Staff,
}

impl PartnerRole {
    fn as_str(self) -> &'static str {
        match self {
            PartnerRole::Owner => "owner",
            PartnerRole::Staff => "staff",
        }
    }
}

/// 로그인한 가맹점 계정
#[derive(Debug, Clone, Serialize, sqlx::FromRow, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MerchantUser {
    pub id: Uuid,
    pub merchant_id: Uuid,
    pub merchant_name: String,
    pub login_id: String,
    pub name: String,
    /// owner(대표) · staff(직원)
    pub role: String,
    /// true면 비밀번호를 바꾸기 전까지 다른 화면을 쓸 수 없다
    pub must_change_password: bool,
}

impl MerchantUser {
    pub fn is_owner(&self) -> bool {
        self.role == PartnerRole::Owner.as_str()
    }
    /// 대표 계정만
    pub fn require_owner(&self) -> PResult<()> {
        if self.is_owner() {
            Ok(())
        } else {
            Err(ProcessError::rule(
                403,
                "FORBIDDEN",
                "대표 계정만 볼 수 있어요",
            ))
        }
    }
    /// 임시 비밀번호를 바꿨는지
    pub fn require_ready(&self) -> PResult<()> {
        if self.must_change_password {
            Err(ProcessError::rule(
                403,
                "PASSWORD_CHANGE_REQUIRED",
                "임시 비밀번호를 먼저 바꿔 주세요",
            ))
        } else {
            Ok(())
        }
    }
}

const USER_SELECT: &str =
    "SELECT u.id, u.merchant_id, m.name AS merchant_name, u.login_id::text AS login_id, u.name,
        u.role, u.must_change_password
   FROM merchant_users u JOIN merchants m ON m.id = u.merchant_id";

fn bad_login() -> ProcessError {
    ProcessError::rule(401, "LOGIN_FAILED", "아이디·비밀번호를 확인해 주세요")
}

fn locked() -> ProcessError {
    ProcessError::rule(
        429,
        "LOGIN_LOCKED",
        "로그인을 여러 번 실패했어요. 15분 뒤 다시 시도해 주세요",
    )
}

/// 아이디·비밀번호 확인. 어떤 것이 틀렸는지는 알려 주지 않는다. 판단과 기록은 잠금 안에서 해 동시 시도도 한도를 넘지 않는다
pub async fn login(
    ctx: &Ctx,
    login_id: &str,
    password: &str,
    ip: Option<std::net::IpAddr>,
) -> PResult<MerchantUser> {
    let ip_hash = ip.map(|ip| {
        ctx.crypto
            .hash(&format!("partner-ip:{}", super::auth::ip_key(ip)))
    });
    let row: Option<(Uuid, String, bool)> = sqlx::query_as(
        "SELECT u.id, u.password_hash, u.active AND m.status <> 'terminated'
           FROM merchant_users u JOIN merchants m ON m.id = u.merchant_id WHERE u.login_id = $1::citext",
    )
    .bind(login_id.trim())
    .fetch_optional(&ctx.pool)
    .await?;
    let mut tx = ctx.pool.begin().await?;
    if let Some(h) = &ip_hash {
        sqlx::query(
            "SELECT pg_advisory_xact_lock(hashtext('partner-login-ip:' || encode($1, 'hex')))",
        )
        .bind(h)
        .execute(&mut *tx)
        .await?;
        let (from_ip,): (i64,) = sqlx::query_as(
            "SELECT count(*) FROM merchant_login_attempts WHERE ip_hash = $1 AND NOT ok AND created_at > now() - interval '15 minutes'",
        )
        .bind(h)
        .fetch_one(&mut *tx)
        .await?;
        if from_ip >= MAX_FAILS_FROM_IP {
            tracing::warn!(ip = %hex::encode(&h[..4]), "가맹점 로그인 IP 잠금");
            return Err(locked());
        }
    }
    let Some((id, hash, active)) = row else {
        let _ = verify_password(password, "$argon2id$v=19$m=19456,t=2,p=1$c2FsdHNhbHRzYWx0$AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA");
        sqlx::query("INSERT INTO merchant_login_attempts (merchant_user_id, ip_hash, ok) VALUES (NULL, $1, false)")
            .bind(ip_hash.as_deref())
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        return Err(bad_login());
    };
    sqlx::query("SELECT pg_advisory_xact_lock(hashtext('partner-login:' || $1::text))")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    let (same_ip, account): (i64, i64) = sqlx::query_as(
        "WITH last_ok AS (SELECT COALESCE(max(created_at), '-infinity') AS t FROM merchant_login_attempts WHERE merchant_user_id = $1 AND ok)
         SELECT count(*) FILTER (WHERE ip_hash IS NOT DISTINCT FROM $2), count(*)
         FROM merchant_login_attempts, last_ok
         WHERE merchant_user_id = $1 AND NOT ok AND created_at > now() - interval '15 minutes' AND created_at > last_ok.t",
    )
    .bind(id)
    .bind(ip_hash.as_deref())
    .fetch_one(&mut *tx)
    .await?;
    if same_ip >= MAX_FAILS_PER_IP || account >= MAX_FAILS_PER_ACCOUNT {
        return Err(locked());
    }
    let ok = active && verify_password(password, &hash);
    sqlx::query(
        "INSERT INTO merchant_login_attempts (merchant_user_id, ip_hash, ok) VALUES ($1, $2, $3)",
    )
    .bind(id)
    .bind(ip_hash.as_deref())
    .bind(ok)
    .execute(&mut *tx)
    .await?;
    if ok {
        sqlx::query("UPDATE merchant_users SET last_login_at = now() WHERE id = $1")
            .bind(id)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    if !ok {
        return Err(bad_login());
    }
    user(ctx, id).await
}

async fn user(ctx: &Ctx, id: Uuid) -> PResult<MerchantUser> {
    Ok(sqlx::query_as(&format!("{USER_SELECT} WHERE u.id = $1"))
        .bind(id)
        .fetch_one(&ctx.pool)
        .await?)
}

/// 로그인 성공 뒤 세션 → 토큰의 `sid`
pub async fn create_session(ctx: &Ctx, user_id: Uuid) -> PResult<Uuid> {
    let sid = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO merchant_sessions (id, merchant_user_id, expires_at) VALUES ($1, $2, now() + make_interval(secs => $3))",
    )
    .bind(sid)
    .bind(user_id)
    .bind(SESSION_TTL_SECS as f64)
    .execute(&ctx.pool)
    .await?;
    Ok(sid)
}

/// 토큰의 세션이 살아 있고 계정·가맹점이 쓸 수 있는지. 마지막 사용 시각은 1분에 한 번만 갱신
pub async fn session_user(ctx: &Ctx, user_id: Uuid, sid: Uuid) -> PResult<Option<MerchantUser>> {
    let alive: Option<(Uuid,)> = sqlx::query_as(
        "UPDATE merchant_sessions s
            SET last_seen_at = CASE WHEN s.last_seen_at < now() - interval '1 minute' THEN now() ELSE s.last_seen_at END
           FROM merchant_users u JOIN merchants m ON m.id = u.merchant_id
          WHERE s.id = $1 AND s.merchant_user_id = $2 AND u.id = s.merchant_user_id AND u.active AND m.status <> 'terminated'
            AND s.revoked_at IS NULL AND s.expires_at > now()
            AND s.last_seen_at > now() - make_interval(secs => $3)
         RETURNING u.id",
    )
    .bind(sid)
    .bind(user_id)
    .bind(SESSION_IDLE_SECS as f64)
    .fetch_optional(&ctx.pool)
    .await?;
    match alive {
        Some(_) => Ok(Some(user(ctx, user_id).await?)),
        None => Ok(None),
    }
}

async fn revoke(
    ex: impl sqlx::PgExecutor<'_>,
    user_id: Uuid,
    keep: Option<Uuid>,
    reason: &str,
) -> PResult<i64> {
    Ok(sqlx::query(
        "UPDATE merchant_sessions SET revoked_at = now(), revoked_reason = $3
          WHERE merchant_user_id = $1 AND revoked_at IS NULL AND ($2::uuid IS NULL OR id <> $2)",
    )
    .bind(user_id)
    .bind(keep)
    .bind(reason)
    .execute(ex)
    .await?
    .rows_affected() as i64)
}

/// 로그아웃: 이 세션만, 또는 `all`이면 이 계정의 모든 세션
pub async fn logout(ctx: &Ctx, user: &MerchantUser, sid: Uuid, all: bool) -> PResult<i64> {
    if all {
        revoke(&ctx.pool, user.id, None, "logout_all").await
    } else {
        Ok(sqlx::query(
            "UPDATE merchant_sessions SET revoked_at = now(), revoked_reason = 'logout'
              WHERE id = $1 AND merchant_user_id = $2 AND revoked_at IS NULL",
        )
        .bind(sid)
        .bind(user.id)
        .execute(&ctx.pool)
        .await?
        .rows_affected() as i64)
    }
}

/// 새 비밀번호 규칙: 10자 이상, 아이디와 다르게, 문자와 숫자를 섞어서
pub fn check_password(login_id: &str, pw: &str) -> PResult<()> {
    let bad = |m: &str| Err(ProcessError::rule(422, "WEAK_PASSWORD", m));
    if pw.chars().count() < MIN_PASSWORD_LEN || pw.chars().count() > 128 {
        return bad("비밀번호는 10자 이상 128자 이하로 정해 주세요");
    }
    if pw.to_lowercase().contains(&login_id.to_lowercase()) {
        return bad("비밀번호에 아이디를 넣을 수 없어요");
    }
    let letters = pw.chars().any(|c| c.is_alphabetic());
    let digits = pw.chars().any(|c| c.is_ascii_digit());
    if !(letters && digits) {
        return bad("비밀번호에 문자와 숫자를 섞어 주세요");
    }
    Ok(())
}

/// 비밀번호 바꾸기 (임시 비밀번호 포함). 지금 세션만 남기고 나머지는 끊는다
pub async fn change_password(
    ctx: &Ctx,
    user: &MerchantUser,
    sid: Uuid,
    current: &str,
    new: &str,
) -> PResult<MerchantUser> {
    let (hash,): (String,) =
        sqlx::query_as("SELECT password_hash FROM merchant_users WHERE id = $1")
            .bind(user.id)
            .fetch_one(&ctx.pool)
            .await?;
    if !verify_password(current, &hash) {
        return Err(ProcessError::rule(
            422,
            "WRONG_PASSWORD",
            "지금 비밀번호가 맞지 않아요",
        ));
    }
    if current == new {
        return Err(ProcessError::rule(
            422,
            "WEAK_PASSWORD",
            "지금과 다른 비밀번호로 정해 주세요",
        ));
    }
    check_password(&user.login_id, new)?;
    let mut tx = ctx.pool.begin().await?;
    sqlx::query(
        "UPDATE merchant_users SET password_hash = $2, must_change_password = false, password_changed_at = now() WHERE id = $1",
    )
    .bind(user.id)
    .bind(hash_password(new))
    .execute(&mut *tx)
    .await?;
    revoke(&mut *tx, user.id, Some(sid), "password_changed").await?;
    tx.commit().await?;
    self::user(ctx, user.id).await
}

// ── 운영자가 관리하는 가맹점 계정 ──

const MANAGERS: &[Role] = &[Role::Ops];

/// 가맹점 계정 목록 행 (운영 어드민)
#[derive(Debug, Clone, Serialize, sqlx::FromRow, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MerchantAccount {
    pub id: Uuid,
    pub login_id: String,
    pub name: String,
    /// owner · staff
    pub role: String,
    pub active: bool,
    pub must_change_password: bool,
    pub last_login_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct NewMerchantAccount {
    /// 영문 소문자·숫자·`.`·`_`·`-` 4~40자
    pub login_id: String,
    pub name: String,
    pub role: PartnerRole,
}

/// 만든 계정과 임시 비밀번호 (이때 한 번만 보여 준다)
#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct IssuedPassword {
    pub account: MerchantAccount,
    pub temporary_password: String,
}

const ACCOUNT_SELECT: &str = "SELECT id, login_id::text AS login_id, name, role, active, must_change_password, last_login_at, created_at
   FROM merchant_users";

fn temp_password() -> String {
    use rand::RngCore;
    let mut b = [0u8; 10];
    rand::thread_rng().fill_bytes(&mut b);
    // 문자·숫자가 반드시 섞이도록 앞에 고정 패턴을 두지 않고 base32(대문자+2~7) 그대로 쓴다
    let s = admin_auth::base32(&b).to_lowercase();
    if s.chars().any(|c| c.is_ascii_digit()) && s.chars().any(|c| c.is_alphabetic()) {
        s
    } else {
        format!("{s}7a")
    }
}

fn not_found() -> ProcessError {
    ProcessError::rule(404, "NOT_FOUND", "가맹점 계정을 찾을 수 없어요")
}

pub async fn list_accounts(
    ctx: &Ctx,
    admin: &AdminUser,
    merchant_id: Uuid,
) -> PResult<Vec<MerchantAccount>> {
    admin.require(&[Role::Ops, Role::Cs, Role::Finance, Role::Viewer])?;
    Ok(sqlx::query_as(&format!(
        "{ACCOUNT_SELECT} WHERE merchant_id = $1 ORDER BY role, created_at"
    ))
    .bind(merchant_id)
    .fetch_all(&ctx.pool)
    .await?)
}

/// 가맹점 계정 만들기 (운영·관리자). 임시 비밀번호는 응답에만 있고 저장하지 않는다
pub async fn create_account(
    ctx: &Ctx,
    admin: &AdminUser,
    merchant_id: Uuid,
    input: &NewMerchantAccount,
) -> PResult<IssuedPassword> {
    admin.require(MANAGERS)?;
    let (id, login_id, pw) = insert_account(ctx, merchant_id, input, Some(admin.id), None).await?;
    audit(
        ctx,
        admin.id,
        "merchant_user.create",
        "merchant_user",
        &id.to_string(),
        serde_json::json!({ "merchant_id": merchant_id, "login_id": login_id, "role": input.role.as_str() }),
    )
    .await?;
    Ok(IssuedPassword {
        account: account(ctx, merchant_id, id).await?,
        temporary_password: pw,
    })
}

async fn insert_account(
    ctx: &Ctx,
    merchant_id: Uuid,
    input: &NewMerchantAccount,
    by_admin: Option<Uuid>,
    by_member: Option<Uuid>,
) -> PResult<(Uuid, String, String)> {
    let login_id = input.login_id.trim().to_lowercase();
    let ok_id = (4..=40).contains(&login_id.len())
        && login_id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "._-".contains(c));
    if !ok_id {
        return Err(ProcessError::rule(
            422,
            "INVALID_LOGIN_ID",
            "아이디는 영문 소문자·숫자·. _ - 로 4~40자예요",
        ));
    }
    let name = input.name.trim();
    if name.is_empty() || name.chars().count() > 40 {
        return Err(ProcessError::rule(
            422,
            "INVALID_NAME",
            "이름은 1~40자로 적어 주세요",
        ));
    }
    let (exists,): (bool,) =
        sqlx::query_as("SELECT EXISTS (SELECT 1 FROM merchants WHERE id = $1)")
            .bind(merchant_id)
            .fetch_one(&ctx.pool)
            .await?;
    if !exists {
        return Err(ProcessError::rule(
            404,
            "NOT_FOUND",
            "가맹점을 찾을 수 없어요",
        ));
    }
    let pw = temp_password();
    let id = Uuid::now_v7();
    let r = sqlx::query(
        "INSERT INTO merchant_users (id, merchant_id, login_id, password_hash, name, role, created_by, created_by_member)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
    )
    .bind(id)
    .bind(merchant_id)
    .bind(&login_id)
    .bind(hash_password(&pw))
    .bind(name)
    .bind(input.role.as_str())
    .bind(by_admin)
    .bind(by_member)
    .execute(&ctx.pool)
    .await;
    if let Err(sqlx::Error::Database(e)) = &r {
        if e.is_unique_violation() {
            return Err(ProcessError::rule(
                409,
                "LOGIN_ID_TAKEN",
                "이미 쓰는 아이디예요",
            ));
        }
    }
    r?;
    Ok((id, login_id, pw))
}

async fn account(ctx: &Ctx, merchant_id: Uuid, id: Uuid) -> PResult<MerchantAccount> {
    sqlx::query_as(&format!(
        "{ACCOUNT_SELECT} WHERE id = $1 AND merchant_id = $2"
    ))
    .bind(id)
    .bind(merchant_id)
    .fetch_optional(&ctx.pool)
    .await?
    .ok_or_else(not_found)
}

/// 비밀번호 초기화 (운영·관리자): 새 임시 비밀번호, 모든 세션 끊김, 다음 로그인에서 바꿔야 한다
pub async fn reset_password(
    ctx: &Ctx,
    admin: &AdminUser,
    merchant_id: Uuid,
    id: Uuid,
) -> PResult<IssuedPassword> {
    admin.require(MANAGERS)?;
    account(ctx, merchant_id, id).await?;
    let (pw, n) = do_reset(ctx, id).await?;
    audit(
        ctx,
        admin.id,
        "merchant_user.reset_password",
        "merchant_user",
        &id.to_string(),
        serde_json::json!({ "merchant_id": merchant_id, "sessions": n }),
    )
    .await?;
    Ok(IssuedPassword {
        account: account(ctx, merchant_id, id).await?,
        temporary_password: pw,
    })
}

/// 계정 정지·다시 쓰기 (운영·관리자). 정지하면 모든 세션이 바로 끊긴다
pub async fn set_active(
    ctx: &Ctx,
    admin: &AdminUser,
    merchant_id: Uuid,
    id: Uuid,
    active: bool,
) -> PResult<MerchantAccount> {
    admin.require(MANAGERS)?;
    account(ctx, merchant_id, id).await?;
    do_set_active(ctx, id, active).await?;
    audit(
        ctx,
        admin.id,
        if active {
            "merchant_user.activate"
        } else {
            "merchant_user.deactivate"
        },
        "merchant_user",
        &id.to_string(),
        serde_json::json!({ "merchant_id": merchant_id }),
    )
    .await?;
    account(ctx, merchant_id, id).await
}

async fn do_reset(ctx: &Ctx, id: Uuid) -> PResult<(String, i64)> {
    let pw = temp_password();
    let mut tx = ctx.pool.begin().await?;
    sqlx::query(
        "UPDATE merchant_users SET password_hash = $2, must_change_password = true WHERE id = $1",
    )
    .bind(id)
    .bind(hash_password(&pw))
    .execute(&mut *tx)
    .await?;
    let n = revoke(&mut *tx, id, None, "password_reset").await?;
    tx.commit().await?;
    Ok((pw, n))
}

async fn do_set_active(ctx: &Ctx, id: Uuid, active: bool) -> PResult<()> {
    let mut tx = ctx.pool.begin().await?;
    sqlx::query("UPDATE merchant_users SET active = $2 WHERE id = $1")
        .bind(id)
        .bind(active)
        .execute(&mut *tx)
        .await?;
    if !active {
        revoke(&mut *tx, id, None, "deactivated").await?;
    }
    tx.commit().await?;
    Ok(())
}

// ---------------------------------------------------------------- 대표의 직원 계정 관리 (BR-107)
// 대표는 자기 가맹점의 **직원** 계정만 만들고·초기화하고·정지한다(대표 계정·자기 자신은 운영팀이).
// 한 일은 `merchant_account_events`에 남아 운영 어드민 계정 목록에서도 보인다.

fn owner_target_err() -> ProcessError {
    ProcessError::rule(403, "FORBIDDEN", "대표 계정은 운영팀에 요청해 주세요")
}

async fn staff_target(ctx: &Ctx, owner: &MerchantUser, id: Uuid) -> PResult<MerchantAccount> {
    owner.require_owner()?;
    let a = account(ctx, owner.merchant_id, id).await?;
    if a.role != "staff" || a.id == owner.id {
        return Err(owner_target_err());
    }
    Ok(a)
}

async fn member_event(ctx: &Ctx, owner: &MerchantUser, target: Uuid, action: &str) -> PResult<()> {
    sqlx::query(
        "INSERT INTO merchant_account_events (merchant_id, actor_user_id, target_user_id, action) VALUES ($1, $2, $3, $4)",
    )
    .bind(owner.merchant_id)
    .bind(owner.id)
    .bind(target)
    .bind(action)
    .execute(&ctx.pool)
    .await?;
    Ok(())
}

/// 내 가맹점 계정 목록 (대표만)
pub async fn owner_list_accounts(ctx: &Ctx, owner: &MerchantUser) -> PResult<Vec<MerchantAccount>> {
    owner.require_ready()?;
    owner.require_owner()?;
    Ok(sqlx::query_as(&format!(
        "{ACCOUNT_SELECT} WHERE merchant_id = $1 ORDER BY role, created_at"
    ))
    .bind(owner.merchant_id)
    .fetch_all(&ctx.pool)
    .await?)
}

#[derive(Debug, Clone, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct NewStaffAccount {
    /// 영문 소문자·숫자·`.`·`_`·`-` 4~40자
    pub login_id: String,
    pub name: String,
}

/// 직원 계정 만들기 (대표). 임시 비밀번호는 이때 한 번만
pub async fn owner_create_staff(
    ctx: &Ctx,
    owner: &MerchantUser,
    input: &NewStaffAccount,
) -> PResult<IssuedPassword> {
    owner.require_ready()?;
    owner.require_owner()?;
    let (id, _, pw) = insert_account(
        ctx,
        owner.merchant_id,
        &NewMerchantAccount {
            login_id: input.login_id.clone(),
            name: input.name.clone(),
            role: PartnerRole::Staff,
        },
        None,
        Some(owner.id),
    )
    .await?;
    member_event(ctx, owner, id, "create").await?;
    Ok(IssuedPassword {
        account: account(ctx, owner.merchant_id, id).await?,
        temporary_password: pw,
    })
}

pub async fn owner_reset_staff(
    ctx: &Ctx,
    owner: &MerchantUser,
    id: Uuid,
) -> PResult<IssuedPassword> {
    owner.require_ready()?;
    staff_target(ctx, owner, id).await?;
    let (pw, _) = do_reset(ctx, id).await?;
    member_event(ctx, owner, id, "reset_password").await?;
    Ok(IssuedPassword {
        account: account(ctx, owner.merchant_id, id).await?,
        temporary_password: pw,
    })
}

pub async fn owner_set_staff_active(
    ctx: &Ctx,
    owner: &MerchantUser,
    id: Uuid,
    active: bool,
) -> PResult<MerchantAccount> {
    owner.require_ready()?;
    staff_target(ctx, owner, id).await?;
    do_set_active(ctx, id, active).await?;
    member_event(
        ctx,
        owner,
        id,
        if active { "activate" } else { "deactivate" },
    )
    .await?;
    account(ctx, owner.merchant_id, id).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn password_rules() {
        assert!(check_password("surf01", "short1").is_err());
        assert!(
            check_password("surf01", "abc-surf01-xyz9").is_err(),
            "아이디 포함"
        );
        assert!(check_password("surf01", "onlyletterslong").is_err());
        assert!(check_password("surf01", "1234567890123").is_err());
        assert!(check_password("surf01", "wave-2026-ride").is_ok());
        let t = temp_password();
        assert!(check_password("someone", &t).is_ok(), "{t}");
    }
}
