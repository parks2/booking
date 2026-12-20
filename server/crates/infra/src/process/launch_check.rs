//! 운영 전환 점검: 운영을 시작하기 전에 빠진 것(가짜 연동, 로컬 저장소, 등록 안 된 문구·약관 등)을
//! 한 화면에서 본다. 값(키·비밀번호)은 보여 주지 않고, 어떤 방식으로 연결됐는지만 알려 준다.
use super::admin_auth::{AdminUser, Role};
use super::reference_data::{self, REQUIRED_TERM_KINDS};
use super::{Ctx, PResult};
use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum CheckLevel {
    /// 준비됨
    Ok,
    /// 운영은 가능하지만 확인이 필요함
    Warn,
    /// 이대로는 운영하면 안 됨
    Fail,
}

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct LaunchCheckItem {
    pub key: String,
    pub group: String,
    pub label: String,
    pub level: CheckLevel,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct LaunchCheck {
    /// local · staging · production
    pub app_env: String,
    pub items: Vec<LaunchCheckItem>,
    /// fail이 하나도 없으면 true
    pub ready: bool,
}

fn item(key: &str, group: &str, label: &str, level: CheckLevel, detail: String) -> LaunchCheckItem {
    LaunchCheckItem {
        key: key.into(),
        group: group.into(),
        label: label.into(),
        level,
        detail,
    }
}

/// 연동 방식별 판정 (순수 함수, 테스트 있음)
pub fn provider_level(kind: &str, provider: &str) -> (CheckLevel, String) {
    use CheckLevel::*;
    match (kind, provider) {
        (_, p) if p.starts_with("mock") => (
            Fail,
            format!("가짜 연동({p})이에요. 실제 업체와 연결되지 않아요"),
        ),
        ("accounts", "manual") => (
            Warn,
            "직접 확인 모드예요. 예금주는 통장 사본으로 운영자가 확인해요 (업체 계약 후 바꿔 주세요)".into(),
        ),
        ("storage", "local" | "memory") => (
            Fail,
            format!("{provider} 저장소예요. 운영은 s3 + CDN(https)만 쓸 수 있어요"),
        ),
        (_, p) => (Ok, format!("{p} 연결됨")),
    }
}

/// 공개 주소 판정: 운영 저장소는 https CDN 주소여야 한다
pub fn public_url_level(url: &str) -> (CheckLevel, String) {
    if url.starts_with("https://") {
        (CheckLevel::Ok, format!("공개 주소 {url}"))
    } else {
        (
            CheckLevel::Fail,
            format!("공개 주소가 https가 아니에요 ({url})"),
        )
    }
}

pub async fn run(ctx: &Ctx, admin: &AdminUser) -> PResult<LaunchCheck> {
    admin.require(&[Role::Ops, Role::Viewer])?;
    use CheckLevel::*;
    let app_env = std::env::var("APP_ENV").unwrap_or_else(|_| "local".into());
    let mut items = Vec::new();

    items.push(match app_env.as_str() {
        "production" => item("app_env", "환경", "실행 환경", Ok, "production".into()),
        other => item(
            "app_env",
            "환경",
            "실행 환경",
            Warn,
            format!("{other} 환경이에요. 운영 서버는 APP_ENV=production 으로 띄워요"),
        ),
    });

    let ext = &ctx.ext;
    for (key, label, provider) in [
        ("payments", "결제", ext.payments.info().provider),
        ("messaging", "문자·알림톡", ext.messenger.info().provider),
        ("accounts", "예금주 확인", ext.accounts.info().provider),
        ("storage", "사진·약관 저장소", ext.storage.info().provider),
    ] {
        let (level, detail) = provider_level(key, provider);
        items.push(item(key, "외부 연동", label, level, detail));
    }
    let probe = ext.storage.public_url("probe.txt");
    let base = probe.trim_end_matches("probe.txt").to_string();
    let (level, detail) = public_url_level(&base);
    items.push(item(
        "storage_url",
        "외부 연동",
        "저장소 공개 주소",
        level,
        detail,
    ));

    // 판매 중인 벤더·공급사의 연동
    let vendors: Vec<(String, String)> =
        sqlx::query_as("SELECT code, name FROM vendors WHERE active ORDER BY code")
            .fetch_all(&ctx.pool)
            .await?;
    for (code, name) in vendors {
        let (level, detail) = match ext.vendor(&code) {
            None => (
                Fail,
                "연동 모듈이 없어요. 쿠폰을 발급할 수 없어요".to_string(),
            ),
            Some(v) => provider_level("vendor", v.info().provider),
        };
        items.push(item(
            &format!("vendor:{code}"),
            "벤더·공급사",
            &name,
            level,
            detail,
        ));
    }
    let suppliers: Vec<(String, String)> = sqlx::query_as(
        "SELECT code, name FROM suppliers WHERE mode = 'api' AND NOT is_paused ORDER BY code",
    )
    .fetch_all(&ctx.pool)
    .await?;
    for (code, name) in suppliers {
        let (level, detail) = match ext.supplier(&code) {
            None => (
                Fail,
                "연동 모듈이 없어요. 예약을 받을 수 없어요".to_string(),
            ),
            Some(s) => provider_level("supplier", s.info().provider),
        };
        items.push(item(
            &format!("supplier:{code}"),
            "벤더·공급사",
            &name,
            level,
            detail,
        ));
    }

    // 메시지 템플릿
    let templates = reference_data::list_templates(ctx, admin).await?;
    let missing: Vec<&str> = templates
        .iter()
        .filter(|t| t.missing)
        .map(|t| t.code.as_str())
        .collect();
    let paused: Vec<&str> = templates
        .iter()
        .filter(|t| !t.missing && t.active == Some(false))
        .map(|t| t.code.as_str())
        .collect();
    items.push(if !missing.is_empty() {
        item(
            "templates",
            "운영 기준 데이터",
            "메시지 템플릿",
            Fail,
            format!("등록 안 됨 {}개: {}", missing.len(), missing.join(", ")),
        )
    } else if !paused.is_empty() {
        item(
            "templates",
            "운영 기준 데이터",
            "메시지 템플릿",
            Warn,
            format!("멈춘 템플릿: {}", paused.join(", ")),
        )
    } else {
        item(
            "templates",
            "운영 기준 데이터",
            "메시지 템플릿",
            Ok,
            format!("{}개 모두 등록됨", templates.len()),
        )
    });

    // 약관
    let terms = reference_data::list_terms(ctx, admin).await?;
    let lacking: Vec<&str> = REQUIRED_TERM_KINDS
        .iter()
        .copied()
        .filter(|k| !terms.iter().any(|t| t.current && t.kind == *k))
        .collect();
    items.push(if lacking.is_empty() {
        item(
            "terms",
            "운영 기준 데이터",
            "약관",
            Ok,
            "필수 약관 모두 시행 중".into(),
        )
    } else {
        item(
            "terms",
            "운영 기준 데이터",
            "약관",
            Fail,
            format!("시행 중인 판이 없음: {}", lacking.join(", ")),
        )
    });
    let foreign: i64 =
        sqlx::query_scalar("SELECT count(*) FROM terms WHERE body_url NOT LIKE $1 || '%'")
            .bind(&base)
            .fetch_one(&ctx.pool)
            .await?;
    if foreign > 0 {
        items.push(item(
            "terms_url",
            "운영 기준 데이터",
            "약관 원문 위치",
            Warn,
            format!("지금 저장소 밖에 있는 약관 원문 {foreign}개 (개발 시드 등). 고객이 열 수 있는지 확인해 주세요"),
        ));
    }

    // 관리자: 슈퍼 관리자가 혼자면 잠겼을 때 복구가 어렵다
    let supers: i64 =
        sqlx::query_scalar("SELECT count(*) FROM admin_users WHERE role = 'super' AND active")
            .fetch_one(&ctx.pool)
            .await?;
    items.push(if supers >= 2 {
        item("supers", "관리자", "슈퍼 관리자", Ok, format!("{supers}명"))
    } else {
        item(
            "supers",
            "관리자",
            "슈퍼 관리자",
            Warn,
            format!("{supers}명이에요. 잠기거나 퇴사하면 복구가 어려우니 2명 이상 두세요"),
        )
    });

    let ready = items.iter().all(|i| i.level != Fail);
    std::result::Result::Ok(LaunchCheck {
        app_env,
        items,
        ready,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn levels() {
        assert_eq!(provider_level("payments", "mock_pg").0, CheckLevel::Fail);
        assert_eq!(provider_level("payments", "tosspayments").0, CheckLevel::Ok);
        assert_eq!(provider_level("accounts", "manual").0, CheckLevel::Warn);
        assert_eq!(provider_level("storage", "local").0, CheckLevel::Fail);
        assert_eq!(provider_level("storage", "s3").0, CheckLevel::Ok);
        assert_eq!(public_url_level("/files/").0, CheckLevel::Fail);
        assert_eq!(
            public_url_level("https://cdn.example.com/").0,
            CheckLevel::Ok
        );
    }
}
