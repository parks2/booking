//! 금칙어 (BR-30·78, F-203): 운영 어드민에서 등록·삭제하고, 글이 들어가는 곳마다 검사한다.
//! 비교는 정규화(소문자, 공백·구분 기호 제거)한 글에 정규화한 금칙어가 들어 있는지로 한다 → "바 보", "바.보"도 걸린다.
//! 적용: 메시지 카드(보내는 사람·메시지), 상품 상세 블록(글·안내 상자·대체 텍스트), 발송 문구(제휴 상품명·사용처),
//! 바코드 이미지 템플릿의 고정 문구.
use super::admin_auth::{audit, AdminUser, Role};
use super::{Ctx, PResult, ProcessError};
use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::json;
use uuid::Uuid;

/// 소문자로, 공백·문장부호·구분 기호를 뺀다 (글자·숫자만 남김)
pub fn normalize(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// 글들 중 처음 걸린 금칙어 (등록한 모양 그대로)
pub fn find_in<'a>(words: &'a [(String, String)], texts: &[&str]) -> Option<&'a str> {
    let hay: Vec<String> = texts.iter().map(|t| normalize(t)).collect();
    words
        .iter()
        .find(|(_, n)| !n.is_empty() && hay.iter().any(|h| h.contains(n.as_str())))
        .map(|(w, _)| w.as_str())
}

/// (등록한 말, 정규화) 목록
pub async fn load(ctx: &Ctx) -> PResult<Vec<(String, String)>> {
    Ok(sqlx::query_as(
        "SELECT word, normalized FROM banned_words ORDER BY char_length(normalized) DESC",
    )
    .fetch_all(&ctx.pool)
    .await?)
}

/// 운영 화면용: 걸린 말을 알려 준다
pub async fn check_admin(ctx: &Ctx, texts: &[&str]) -> PResult<()> {
    let words = load(ctx).await?;
    match find_in(&words, texts) {
        Some(w) => Err(ProcessError::rule(
            422,
            "BANNED_WORD",
            format!("금칙어가 들어 있어요: {w}. 고쳐 주세요"),
        )),
        None => Ok(()),
    }
}

/// 고객 화면용: 어떤 말인지는 알려 주지 않는다 (목록을 알아내 피해 가지 못하게)
pub async fn check_customer(ctx: &Ctx, texts: &[&str]) -> PResult<()> {
    let words = load(ctx).await?;
    match find_in(&words, texts) {
        Some(_) => Err(ProcessError::rule(
            422,
            "BANNED_WORD",
            "쓸 수 없는 표현이 들어 있어요. 문구를 바꿔 주세요",
        )),
        None => Ok(()),
    }
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct BannedWord {
    pub id: Uuid,
    pub word: String,
    pub note: Option<String>,
    /// 등록한 운영자 이메일
    pub created_by: String,
    pub created_at: DateTime<Utc>,
}

pub async fn list(ctx: &Ctx, admin: &AdminUser) -> PResult<Vec<BannedWord>> {
    admin.require(&[Role::Ops, Role::Cs, Role::Viewer])?;
    Ok(sqlx::query_as(
        "SELECT b.id, b.word, b.note, a.email AS created_by, b.created_at
         FROM banned_words b JOIN admin_users a ON a.id = b.created_by ORDER BY b.created_at DESC",
    )
    .fetch_all(&ctx.pool)
    .await?)
}

pub async fn add(
    ctx: &Ctx,
    admin: &AdminUser,
    word: &str,
    note: Option<&str>,
) -> PResult<BannedWord> {
    admin.require(&[Role::Ops])?;
    let word = word.trim();
    let note = note.map(str::trim).filter(|s| !s.is_empty());
    let n = normalize(word);
    if word.chars().count() > 30 || n.chars().count() < 2 {
        return Err(ProcessError::rule(
            422,
            "BANNED_WORD_LENGTH",
            "금칙어는 글자·숫자 2자 이상, 30자 이하로 적어 주세요",
        ));
    }
    if note.is_some_and(|s| s.chars().count() > 100) {
        return Err(ProcessError::rule(
            422,
            "NOTE_TOO_LONG",
            "메모는 100자까지예요",
        ));
    }
    let id = Uuid::now_v7();
    let r = sqlx::query(
        "INSERT INTO banned_words (id, word, normalized, note, created_by) VALUES ($1, $2, $3, $4, $5)",
    )
    .bind(id)
    .bind(word)
    .bind(&n)
    .bind(note)
    .bind(admin.id)
    .execute(&ctx.pool)
    .await;
    if let Err(sqlx::Error::Database(e)) = &r {
        if e.is_unique_violation() {
            return Err(ProcessError::rule(
                409,
                "BANNED_WORD_EXISTS",
                "이미 등록된 금칙어예요 (띄어쓰기·기호는 무시해요)",
            ));
        }
    }
    r?;
    audit(
        ctx,
        admin.id,
        "banned_word.add",
        "banned_word",
        &id.to_string(),
        json!({ "word": word, "note": note }),
    )
    .await?;
    Ok(BannedWord {
        id,
        word: word.to_string(),
        note: note.map(str::to_string),
        created_by: admin.email.clone(),
        created_at: Utc::now(),
    })
}

pub async fn remove(ctx: &Ctx, admin: &AdminUser, id: Uuid) -> PResult<()> {
    admin.require(&[Role::Ops])?;
    let row: Option<(String,)> =
        sqlx::query_as("DELETE FROM banned_words WHERE id = $1 RETURNING word")
            .bind(id)
            .fetch_optional(&ctx.pool)
            .await?;
    let Some((word,)) = row else {
        return Err(ProcessError::rule(
            404,
            "NOT_FOUND",
            "금칙어를 찾을 수 없어요",
        ));
    };
    audit(
        ctx,
        admin.id,
        "banned_word.remove",
        "banned_word",
        &id.to_string(),
        json!({ "word": word }),
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_and_matches_through_spaces_and_symbols() {
        assert_eq!(normalize(" 바 보.Hello-World! "), "바보helloworld");
        let words = vec![
            ("바보".to_string(), normalize("바보")),
            ("Free Gift".to_string(), normalize("Free Gift")),
        ];
        assert_eq!(find_in(&words, &["정말 바.보 같아"]), Some("바보"));
        assert_eq!(
            find_in(&words, &["", "**FREE** gift 드려요"]),
            Some("Free Gift")
        );
        assert_eq!(find_in(&words, &["바다 보러 가요"]), None);
    }
}
