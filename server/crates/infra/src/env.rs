//! 실행 환경 점검. `APP_ENV=local` 하나로 개발용 고정 키(JWT·암호화)와 mock 연동이 켜지므로,
//! 값을 반드시 정하게 하고, local인데 원격 DB에 붙으면(운영 DB에 개발 설정으로 붙는 사고) 시작하지 않는다.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppEnv {
    Local,
    Staging,
    Production,
}

#[derive(Debug, thiserror::Error)]
#[error("실행 환경 설정 오류: {0}")]
pub struct EnvError(String);

/// DATABASE_URL의 호스트 (소켓 경로·없으면 빈 문자열)
fn db_host(url: &str) -> String {
    let rest = url.split_once("://").map(|(_, r)| r).unwrap_or(url);
    let after_at = rest.rsplit_once('@').map(|(_, h)| h).unwrap_or(rest);
    let host_port = after_at.split(['/', '?']).next().unwrap_or("");
    let host = if let Some(v6) = host_port.strip_prefix('[') {
        v6.split(']').next().unwrap_or("")
    } else {
        host_port.split(':').next().unwrap_or("")
    };
    host.to_ascii_lowercase()
}

/// 로컬로 볼 수 있는 DB 호스트: 루프백, 유닉스 소켓, docker compose 서비스 이름
fn is_local_db(url: &str) -> bool {
    matches!(
        db_host(url).as_str(),
        "" | "localhost" | "127.0.0.1" | "::1" | "postgres" | "db"
    )
}

/// `get`은 환경 변수 읽기 (테스트에서 바꿔 끼운다)
pub fn check_with(get: impl Fn(&str) -> Option<String>) -> Result<AppEnv, EnvError> {
    let env = match get("APP_ENV").as_deref() {
        Some("local") => AppEnv::Local,
        Some("staging") => AppEnv::Staging,
        Some("production") => AppEnv::Production,
        Some(other) => {
            return Err(EnvError(format!(
                "APP_ENV={other} 는 쓸 수 없어요 (local · staging · production)"
            )))
        }
        None => {
            return Err(EnvError(
                "APP_ENV를 local · staging · production 중 하나로 정해 주세요".into(),
            ))
        }
    };
    if env == AppEnv::Local {
        let url = get("DATABASE_URL").unwrap_or_default();
        let allowed = get("ALLOW_LOCAL_REMOTE_DB").as_deref() == Some("true");
        if !is_local_db(&url) && !allowed {
            return Err(EnvError(format!(
                "APP_ENV=local인데 DB가 로컬이 아니에요({}). 개발용 키·mock으로 원격 DB에 붙지 않게 막았어요. 정말 필요하면 ALLOW_LOCAL_REMOTE_DB=true",
                db_host(&url)
            )));
        }
    }
    if env == AppEnv::Production && get("ALLOW_MOCK_INTEGRATIONS").as_deref() == Some("true") {
        return Err(EnvError(
            "운영(production)에서는 ALLOW_MOCK_INTEGRATIONS를 쓸 수 없어요".into(),
        ));
    }
    Ok(env)
}

pub fn check() -> Result<AppEnv, EnvError> {
    check_with(|k| std::env::var(k).ok())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn run(vars: &[(&str, &str)]) -> Result<AppEnv, EnvError> {
        let m: HashMap<String, String> = vars
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        check_with(|k| m.get(k).cloned())
    }

    #[test]
    fn app_env_must_be_explicit_and_local_needs_local_db() {
        assert!(run(&[]).is_err());
        assert!(run(&[("APP_ENV", "prod")]).is_err());
        let local = "postgres://postgres:postgres@localhost:5433/booking_dev";
        assert_eq!(
            run(&[("APP_ENV", "local"), ("DATABASE_URL", local)]).unwrap(),
            AppEnv::Local
        );
        for ok in [
            "postgres://u:p@127.0.0.1/db",
            "postgres://u:p@[::1]:5432/db",
            "postgres://u:p@postgres:5432/db",
            "postgresql:///db?host=/tmp",
        ] {
            assert!(
                run(&[("APP_ENV", "local"), ("DATABASE_URL", ok)]).is_ok(),
                "{ok}"
            );
        }
        let remote = "postgres://u:p@db.prod.example.com:5432/booking";
        let e = run(&[("APP_ENV", "local"), ("DATABASE_URL", remote)]).unwrap_err();
        assert!(e.to_string().contains("db.prod.example.com"));
        assert!(run(&[
            ("APP_ENV", "local"),
            ("DATABASE_URL", remote),
            ("ALLOW_LOCAL_REMOTE_DB", "true")
        ])
        .is_ok());
        // 비밀번호에 @가 있어도 호스트를 맞게 읽는다
        assert_eq!(
            db_host("postgres://u:p@ss@db.example.com/x"),
            "db.example.com"
        );
        assert_eq!(
            run(&[("APP_ENV", "production"), ("DATABASE_URL", remote)]).unwrap(),
            AppEnv::Production
        );
        assert!(run(&[
            ("APP_ENV", "production"),
            ("ALLOW_MOCK_INTEGRATIONS", "true")
        ])
        .is_err());
    }
}
