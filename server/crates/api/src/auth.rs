//! 토큰 (ADR-11, BR-12): guest = OTP로 인증한 번호 한정 30분, order = 주문 열람 24시간
use crate::error::ApiError;
use axum::{extract::FromRequestParts, http::request::Parts};
use jsonwebtoken::{decode, encode, Algorithm, DecodingKey, EncodingKey, Header, Validation};
use serde::{Deserialize, Serialize};

pub const GUEST_TTL_SECS: i64 = 30 * 60;
pub const ORDER_TTL_SECS: i64 = 24 * 3600;
/// 운영자 토큰: 근무 시간 하루 (03-architecture 보안)
pub const ADMIN_TTL_SECS: i64 = 8 * 3600;
/// 가맹점 토큰: 매장 영업일 하루 (세션 수명과 같음)
pub const PARTNER_TTL_SECS: i64 = infra::process::partner_auth::SESSION_TTL_SECS;

#[derive(Clone)]
pub struct Jwt {
    enc: EncodingKey,
    dec: DecodingKey,
}

impl Jwt {
    pub fn new(secret: &[u8]) -> Self {
        Jwt {
            enc: EncodingKey::from_secret(secret),
            dec: DecodingKey::from_secret(secret),
        }
    }

    /// `JWT_SECRET` (32바이트 이상). `APP_ENV=local`이면 개발용 값
    pub fn from_env() -> anyhow::Result<Self> {
        match std::env::var("JWT_SECRET") {
            Ok(s) if s.len() >= 32 => Ok(Jwt::new(s.as_bytes())),
            Ok(_) => anyhow::bail!("JWT_SECRET은 32바이트 이상이어야 해요"),
            Err(_) if std::env::var("APP_ENV").as_deref() == Ok("local") => {
                Ok(Jwt::new(b"local-dev-only-jwt-secret-000000000"))
            }
            Err(_) => anyhow::bail!("JWT_SECRET 환경 변수가 필요해요"),
        }
    }

    fn issue(&self, claims: &Claims) -> String {
        encode(&Header::new(Algorithm::HS256), claims, &self.enc).expect("jwt encode")
    }

    pub fn guest(&self, phone_hash: &[u8]) -> String {
        self.issue(&Claims {
            kind: Kind::Guest,
            ph: Some(hex::encode(phone_hash)),
            ord: None,
            sub: None,
            sid: None,
            exp: chrono::Utc::now().timestamp() + GUEST_TTL_SECS,
        })
    }

    pub fn order(&self, order_no: &str) -> String {
        self.issue(&Claims {
            kind: Kind::Order,
            ph: None,
            ord: Some(order_no.into()),
            sub: None,
            sid: None,
            exp: chrono::Utc::now().timestamp() + ORDER_TTL_SECS,
        })
    }

    /// 운영자 토큰: 서버 세션(`sid`)과 묶인다 — 로그아웃하면 남은 만료 시간과 관계없이 막힌다
    pub fn admin(&self, admin_id: uuid::Uuid, sid: uuid::Uuid) -> String {
        self.issue(&Claims {
            kind: Kind::Admin,
            ph: None,
            ord: None,
            sub: Some(admin_id.to_string()),
            sid: Some(sid.to_string()),
            exp: chrono::Utc::now().timestamp() + ADMIN_TTL_SECS,
        })
    }

    /// 가맹점 토큰: 서버 세션(`merchant_sessions`)과 묶인다
    pub fn partner(&self, user_id: uuid::Uuid, sid: uuid::Uuid) -> String {
        self.issue(&Claims {
            kind: Kind::Partner,
            ph: None,
            ord: None,
            sub: Some(user_id.to_string()),
            sid: Some(sid.to_string()),
            exp: chrono::Utc::now().timestamp() + PARTNER_TTL_SECS,
        })
    }

    /// 세션을 만들고 운영자 토큰 발급 (로그인 뒤, 테스트)
    pub async fn admin_token(
        &self,
        ctx: &infra::Ctx,
        admin_id: uuid::Uuid,
    ) -> Result<String, infra::process::ProcessError> {
        let sid = infra::process::admin_auth::create_session(ctx, admin_id).await?;
        Ok(self.admin(admin_id, sid))
    }

    pub fn verify(&self, token: &str) -> Option<Claims> {
        decode::<Claims>(token, &self.dec, &Validation::new(Algorithm::HS256))
            .ok()
            .map(|d| d.claims)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Guest,
    Order,
    /// 운영 어드민 (`/api/admin/v1`만)
    Admin,
    /// 가맹점 어드민 (`/api/partner/v1`만)
    Partner,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Claims {
    pub kind: Kind,
    /// guest: 번호 해시(hex). 원문 번호는 토큰에 넣지 않는다
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ph: Option<String>,
    /// order: 주문번호
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ord: Option<String>,
    /// admin: 운영자 ID
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sub: Option<String>,
    /// admin: 세션 ID (`admin_sessions`)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sid: Option<String>,
    pub exp: i64,
}

/// 요청한 사람
#[derive(Debug, Clone)]
pub enum Principal {
    Guest { phone_hash: Vec<u8> },
    Order { order_no: String },
}

impl Principal {
    /// 멱등키 범위 (R-12)
    pub fn key(&self) -> String {
        match self {
            Principal::Guest { phone_hash } => format!("phone:{}", hex::encode(phone_hash)),
            Principal::Order { order_no } => format!("order:{order_no}"),
        }
    }
    pub fn phone_hash(&self) -> Result<&[u8], ApiError> {
        match self {
            Principal::Guest { phone_hash } => Ok(phone_hash),
            _ => Err(ApiError::Unauthorized),
        }
    }
}

impl<S> FromRequestParts<S> for Principal
where
    S: Send + Sync,
    crate::AppState: axum::extract::FromRef<S>,
{
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let app = <crate::AppState as axum::extract::FromRef<S>>::from_ref(state);
        let token = parts
            .headers
            .get(axum::http::header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("Bearer "))
            .ok_or(ApiError::Unauthorized)?;
        let c = app.jwt.verify(token).ok_or(ApiError::Unauthorized)?;
        match (c.kind, c.ph, c.ord) {
            (Kind::Guest, Some(ph), _) => Ok(Principal::Guest {
                phone_hash: hex::decode(ph).map_err(|_| ApiError::Unauthorized)?,
            }),
            (Kind::Order, _, Some(ord)) => Ok(Principal::Order { order_no: ord }),
            _ => Err(ApiError::Unauthorized),
        }
    }
}
