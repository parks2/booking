//! 로컬 저장소 → 운영 저장소(S3 호환) 옮기기. 개발·시범 운영 동안 로컬 폴더에 쌓인 사진·약관 원문을
//! 같은 키로 옮긴다. DB에는 키만 들어 있어서(상품 사진 등) 키를 바꿀 필요가 없고,
//! 공개 주소를 그대로 저장한 약관(`terms.body_url`)만 새 주소로 고친다.
//! 이미 있는 키는 내용이 같으면 건너뛰고, 다르면 덮어쓰지 않고 충돌로 알린다(키는 바뀌지 않는 이름이라 정상이면 생기지 않음).
use integrations::storage::{content_type_for, validate_key, ObjectStore};
use serde::Serialize;
use sqlx::PgPool;
use std::path::{Path, PathBuf};

#[derive(Debug, Default, Serialize, PartialEq, Eq)]
pub struct MigrateReport {
    pub copied: Vec<String>,
    pub already: Vec<String>,
    pub conflicts: Vec<String>,
    /// 키 규칙에 맞지 않아 옮기지 않은 파일 (예: `.DS_Store`)
    pub skipped: Vec<String>,
    /// 주소를 고친 약관 수
    pub terms_rewritten: u64,
}

fn walk(root: &Path, dir: &Path, out: &mut Vec<(String, PathBuf)>) -> std::io::Result<()> {
    let mut entries: Vec<_> = std::fs::read_dir(dir)?.collect::<Result<_, _>>()?;
    entries.sort_by_key(|e| e.path());
    for e in entries {
        let path = e.path();
        let ft = e.file_type()?;
        if ft.is_dir() {
            walk(root, &path, out)?;
        } else if ft.is_file() {
            let rel = path.strip_prefix(root).unwrap_or(&path);
            let key = rel
                .components()
                .map(|c| c.as_os_str().to_string_lossy())
                .collect::<Vec<_>>()
                .join("/");
            out.push((key, path));
        }
    }
    Ok(())
}

/// `dir` 아래 파일을 모두 `to`에 같은 키로 올린다. `dry_run`이면 무엇을 할지만 알려 준다
pub async fn copy_dir(
    dir: &Path,
    to: &dyn ObjectStore,
    dry_run: bool,
) -> anyhow::Result<MigrateReport> {
    let mut files = Vec::new();
    walk(dir, dir, &mut files)?;
    let mut r = MigrateReport::default();
    for (key, path) in files {
        if validate_key("migrate", &key).is_err() {
            r.skipped.push(key);
            continue;
        }
        let bytes = std::fs::read(&path)?;
        match to.get(&key).await? {
            Some(existing) if existing == bytes => r.already.push(key),
            Some(_) => r.conflicts.push(key),
            None => {
                if !dry_run {
                    to.put(&key, bytes, content_type_for(&key)).await?;
                }
                r.copied.push(key);
            }
        }
    }
    Ok(r)
}

/// 약관 원문 주소를 옛 공개 주소에서 새 공개 주소로 (`old_base` 예: `/files/`)
pub async fn rewrite_term_urls(
    pool: &PgPool,
    old_base: &str,
    to: &dyn ObjectStore,
    dry_run: bool,
) -> anyhow::Result<u64> {
    let old = if old_base.ends_with('/') {
        old_base.to_string()
    } else {
        format!("{old_base}/")
    };
    let rows: Vec<(uuid::Uuid, String)> =
        sqlx::query_as("SELECT id, body_url FROM terms WHERE starts_with(body_url, $1)")
            .bind(&old)
            .fetch_all(pool)
            .await?;
    if dry_run {
        return Ok(rows.len() as u64);
    }
    let mut tx = pool.begin().await?;
    for (id, url) in &rows {
        let key = &url[old.len()..];
        sqlx::query("UPDATE terms SET body_url = $2 WHERE id = $1")
            .bind(id)
            .bind(to.public_url(key))
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(rows.len() as u64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use integrations::storage::MemoryStore;

    #[tokio::test]
    async fn copies_once_and_reports_conflicts() {
        let dir = std::env::temp_dir().join(format!("migrate-{}", uuid::Uuid::now_v7()));
        std::fs::create_dir_all(dir.join("products/p1/main")).unwrap();
        std::fs::write(dir.join("products/p1/main/a.jpg"), b"aaa").unwrap();
        std::fs::write(dir.join("products/p1/main/b.png"), b"bbb").unwrap();
        std::fs::write(dir.join(".DS_Store"), b"x").unwrap();
        let to = MemoryStore::new("https://cdn.example.com");

        let dry = copy_dir(&dir, &to, true).await.unwrap();
        assert_eq!(dry.copied.len(), 2);
        assert!(to.get("products/p1/main/a.jpg").await.unwrap().is_none());

        let r = copy_dir(&dir, &to, false).await.unwrap();
        assert_eq!(
            r.copied,
            ["products/p1/main/a.jpg", "products/p1/main/b.png"]
        );
        assert_eq!(r.skipped, [".DS_Store"]);
        assert_eq!(
            to.get("products/p1/main/a.jpg").await.unwrap().as_deref(),
            Some(&b"aaa"[..])
        );

        to.put("products/p1/main/b.png", b"other".to_vec(), "image/png")
            .await
            .unwrap();
        let again = copy_dir(&dir, &to, false).await.unwrap();
        assert!(again.copied.is_empty());
        assert_eq!(again.already, ["products/p1/main/a.jpg"]);
        assert_eq!(again.conflicts, ["products/p1/main/b.png"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
