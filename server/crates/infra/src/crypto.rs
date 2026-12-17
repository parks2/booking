//! 개인정보 암호화(ADR-05): AES-256-GCM 암호문 + HMAC-SHA256 검색 해시. 쿠폰 링크 토큰(BR-24)도 여기서 만든다.
//! 키는 환경 변수(운영은 시크릿 매니저)로 받는다. 저장소에 두지 않는다.
use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes256Gcm, Nonce};
use base64::{engine::general_purpose::STANDARD, engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use hmac::{Hmac, Mac};
use rand::RngCore;
use sha2::Sha256;
use uuid::Uuid;

type HmacSha256 = Hmac<Sha256>;

#[derive(Debug, thiserror::Error)]
pub enum CryptoError {
    #[error("키 설정 오류: {0}")]
    Config(String),
    #[error("복호화 실패")]
    Decrypt,
}

pub struct Crypto {
    /// 암호문 앞 1바이트 = 키 번호 (회전 시 새 번호로 쓰고, 읽을 때는 번호로 고른다)
    key_id: u8,
    enc: Aes256Gcm,
    old: Vec<(u8, Aes256Gcm)>,
    hash_key: Vec<u8>,
    link_key: Vec<u8>,
}

fn key32(name: &str, b64: &str) -> Result<[u8; 32], CryptoError> {
    let bytes = STANDARD
        .decode(b64.trim())
        .map_err(|_| CryptoError::Config(format!("{name}: base64가 아니에요")))?;
    bytes
        .try_into()
        .map_err(|_| CryptoError::Config(format!("{name}: 32바이트여야 해요")))
}

impl Crypto {
    pub fn new(key_id: u8, enc_key: [u8; 32], hash_key: [u8; 32], link_key: [u8; 32]) -> Self {
        Crypto {
            key_id,
            enc: Aes256Gcm::new_from_slice(&enc_key).unwrap(),
            old: vec![],
            hash_key: hash_key.to_vec(),
            link_key: link_key.to_vec(),
        }
    }

    /// `PII_ENC_KEY`, `PII_KEY_ID`, `PII_HASH_KEY`, `LINK_TOKEN_KEY` (base64 32바이트).
    /// `APP_ENV=local`이고 키가 없으면 개발용 고정 키를 쓴다(운영에서는 시작하지 않는다).
    pub fn from_env() -> Result<Self, CryptoError> {
        let local = std::env::var("APP_ENV").as_deref() == Ok("local");
        let get = |name: &str, dev: u8| -> Result<[u8; 32], CryptoError> {
            match std::env::var(name) {
                Ok(v) => key32(name, &v),
                Err(_) if local => Ok([dev; 32]),
                Err(_) => Err(CryptoError::Config(format!("{name} 환경 변수가 필요해요"))),
            }
        };
        let key_id = std::env::var("PII_KEY_ID")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(1);
        let c = Crypto::new(
            key_id,
            get("PII_ENC_KEY", 1)?,
            get("PII_HASH_KEY", 2)?,
            get("LINK_TOKEN_KEY", 3)?,
        );
        if local && std::env::var("PII_ENC_KEY").is_err() {
            tracing::warn!("개발용 고정 암호 키를 쓰고 있어요 (APP_ENV=local)");
        }
        Ok(c)
    }

    pub fn for_tests() -> Self {
        Crypto::new(1, [1; 32], [2; 32], [3; 32])
    }

    pub fn encrypt(&self, plain: &[u8]) -> Vec<u8> {
        let mut nonce = [0u8; 12];
        rand::thread_rng().fill_bytes(&mut nonce);
        let ct = self
            .enc
            .encrypt(Nonce::from_slice(&nonce), plain)
            .expect("aes-gcm encrypt");
        let mut out = Vec::with_capacity(1 + 12 + ct.len());
        out.push(self.key_id);
        out.extend_from_slice(&nonce);
        out.extend_from_slice(&ct);
        out
    }

    pub fn decrypt(&self, data: &[u8]) -> Result<Vec<u8>, CryptoError> {
        if data.len() < 13 {
            return Err(CryptoError::Decrypt);
        }
        let cipher = if data[0] == self.key_id {
            &self.enc
        } else {
            &self
                .old
                .iter()
                .find(|(id, _)| *id == data[0])
                .ok_or(CryptoError::Decrypt)?
                .1
        };
        cipher
            .decrypt(Nonce::from_slice(&data[1..13]), &data[13..])
            .map_err(|_| CryptoError::Decrypt)
    }

    pub fn encrypt_str(&self, s: &str) -> Vec<u8> {
        self.encrypt(s.as_bytes())
    }

    pub fn decrypt_str(&self, data: &[u8]) -> Result<String, CryptoError> {
        String::from_utf8(self.decrypt(data)?).map_err(|_| CryptoError::Decrypt)
    }

    /// 검색용 해시 (휴대폰 번호, 쿠폰번호, 인증번호)
    pub fn hash(&self, value: &str) -> Vec<u8> {
        let mut mac = <HmacSha256 as Mac>::new_from_slice(&self.hash_key).unwrap();
        mac.update(value.as_bytes());
        mac.finalize().into_bytes().to_vec()
    }

    /// 상수 시간 비교
    pub fn hash_matches(&self, value: &str, expected: &[u8]) -> bool {
        let mut mac = <HmacSha256 as Mac>::new_from_slice(&self.hash_key).unwrap();
        mac.update(value.as_bytes());
        mac.verify_slice(expected).is_ok()
    }

    /// BR-24: base64url(coupon_id(16) ‖ version(2) ‖ HMAC(coupon_id‖version)[0..16]). 저장하지 않고 매번 계산
    pub fn link_token(&self, coupon_id: Uuid, version: i16) -> String {
        let mut buf = Vec::with_capacity(34);
        buf.extend_from_slice(coupon_id.as_bytes());
        buf.extend_from_slice(&version.to_be_bytes());
        let mut mac = <HmacSha256 as Mac>::new_from_slice(&self.link_key).unwrap();
        mac.update(&buf);
        buf.extend_from_slice(&mac.finalize().into_bytes()[..16]);
        URL_SAFE_NO_PAD.encode(buf)
    }

    /// 토큰 검증 → (쿠폰 ID, 버전). 버전·상태 확인은 호출한 쪽에서
    pub fn parse_link_token(&self, token: &str) -> Option<(Uuid, i16)> {
        let buf = URL_SAFE_NO_PAD.decode(token).ok()?;
        if buf.len() != 34 {
            return None;
        }
        let mut mac = <HmacSha256 as Mac>::new_from_slice(&self.link_key).unwrap();
        mac.update(&buf[..18]);
        let full = mac.finalize().into_bytes();
        // 상수 시간 비교
        let diff = full[..16]
            .iter()
            .zip(&buf[18..])
            .fold(0u8, |acc, (a, b)| acc | (a ^ b));
        if diff != 0 {
            return None;
        }
        Some((
            Uuid::from_slice(&buf[..16]).ok()?,
            i16::from_be_bytes([buf[16], buf[17]]),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_and_tamper() {
        let c = Crypto::for_tests();
        let ct = c.encrypt_str("01012345678");
        assert_ne!(ct, c.encrypt_str("01012345678"), "nonce가 매번 달라야 한다");
        assert_eq!(c.decrypt_str(&ct).unwrap(), "01012345678");
        let mut bad = ct.clone();
        *bad.last_mut().unwrap() ^= 1;
        assert!(c.decrypt(&bad).is_err());
        assert_eq!(c.hash("a"), c.hash("a"));
        assert!(c.hash_matches("a", &c.hash("a")));
        assert!(!c.hash_matches("b", &c.hash("a")));
    }

    #[test]
    fn link_token() {
        let c = Crypto::for_tests();
        let id = Uuid::now_v7();
        let t = c.link_token(id, 1);
        assert_eq!(c.parse_link_token(&t), Some((id, 1)));
        assert_ne!(t, c.link_token(id, 2));
        let mut chars: Vec<char> = t.chars().collect();
        let last = chars.len() - 2;
        chars[last] = if chars[last] == 'A' { 'B' } else { 'A' };
        assert_eq!(
            c.parse_link_token(&chars.into_iter().collect::<String>()),
            None
        );
    }
}
