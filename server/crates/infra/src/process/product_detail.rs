//! 상품 사진·상세 블록 편집 (F-813, BR-75·78): 추가 이미지 순서 바꾸기·빼기, 상세 블록(이미지·글·안내 상자) 저장.
//! 새 이미지는 먼저 올리고(`media` 추가·상세 칸) 여기서 순서·구성을 저장한다. 빠진 파일은 저장 뒤 저장소에서 지운다.
use super::admin_auth::{audit, AdminUser, Role};
use super::admin_products::{self, AdminProduct};
use super::media::is_detail_key;
use super::{Ctx, PResult, ProcessError};
use integrations::storage;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashSet;
use uuid::Uuid;

pub const MAX_GALLERY: usize = 10;
pub const MAX_BLOCKS: usize = 30;
pub const MAX_ALT: usize = 100;
pub const MAX_TEXT: usize = 2000;
pub const MAX_NOTICE_TITLE: usize = 40;
pub const MAX_NOTICE_TEXT: usize = 500;

/// 상세 블록 (`products.detail_blocks` 한 칸)
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum DetailBlock {
    /// 이미지: 저장소 키 + 대체 텍스트(필수)
    Image { key: String, alt: String },
    /// 글: 굵게(`**…**`)·목록(`- `)만, 링크 금지
    Text { text: String },
    /// 안내 상자
    Notice {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        text: String,
    },
}

/// 화면에 내보내는 상세 블록 (저장 모양 + 이미지 공개 주소 `url`). 문서(OpenAPI)용 모양
#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
pub struct DetailBlockView {
    /// image · text · notice
    #[serde(rename = "type")]
    pub kind: String,
    pub key: Option<String>,
    /// 이미지 대체 텍스트
    pub alt: Option<String>,
    /// 이미지 공개 주소
    pub url: Option<String>,
    pub text: Option<String>,
    pub title: Option<String>,
}

fn bad(code: &'static str, msg: impl Into<String>) -> ProcessError {
    ProcessError::rule(422, code, msg)
}

fn len(s: &str) -> usize {
    s.chars().count()
}

/// 외부 링크 금지 (BR-78): 주소·마크다운 링크·HTML 태그
fn has_link(s: &str) -> bool {
    let l = s.to_lowercase();
    l.contains("http://")
        || l.contains("https://")
        || l.contains("www.")
        || l.contains("](")
        || l.contains('<')
}

/// 블록 내용 검사 (저장소 확인 전)
pub fn check_blocks(blocks: &[DetailBlock]) -> PResult<()> {
    if blocks.len() > MAX_BLOCKS {
        return Err(bad(
            "TOO_MANY_BLOCKS",
            format!("상세 블록은 {MAX_BLOCKS}개까지예요"),
        ));
    }
    for (i, b) in blocks.iter().enumerate() {
        let n = i + 1;
        match b {
            DetailBlock::Image { alt, .. } => {
                if alt.trim().is_empty() {
                    return Err(bad(
                        "ALT_REQUIRED",
                        format!("{n}번째 이미지에 대체 텍스트(이미지 설명)를 적어 주세요"),
                    ));
                }
                if len(alt) > MAX_ALT {
                    return Err(bad(
                        "ALT_TOO_LONG",
                        format!("대체 텍스트는 {MAX_ALT}자까지예요"),
                    ));
                }
                if has_link(alt) {
                    return Err(bad(
                        "LINK_NOT_ALLOWED",
                        format!("{n}번째 블록: 외부 링크는 넣을 수 없어요"),
                    ));
                }
            }
            DetailBlock::Text { text } => {
                if text.trim().is_empty() {
                    return Err(bad("EMPTY_BLOCK", format!("{n}번째 글 블록이 비어 있어요")));
                }
                if len(text) > MAX_TEXT {
                    return Err(bad(
                        "TEXT_TOO_LONG",
                        format!("글 블록은 {MAX_TEXT}자까지예요"),
                    ));
                }
                if has_link(text) {
                    return Err(bad(
                        "LINK_NOT_ALLOWED",
                        format!("{n}번째 블록: 외부 링크·HTML은 넣을 수 없어요 (굵게·목록만)"),
                    ));
                }
            }
            DetailBlock::Notice { title, text } => {
                if text.trim().is_empty() {
                    return Err(bad(
                        "EMPTY_BLOCK",
                        format!("{n}번째 안내 상자가 비어 있어요"),
                    ));
                }
                if len(text) > MAX_NOTICE_TEXT
                    || title.as_deref().is_some_and(|t| len(t) > MAX_NOTICE_TITLE)
                {
                    return Err(bad(
                        "TEXT_TOO_LONG",
                        format!("안내 상자는 제목 {MAX_NOTICE_TITLE}자, 내용 {MAX_NOTICE_TEXT}자까지예요"),
                    ));
                }
                if has_link(text) || title.as_deref().is_some_and(has_link) {
                    return Err(bad(
                        "LINK_NOT_ALLOWED",
                        format!("{n}번째 블록: 외부 링크·HTML은 넣을 수 없어요"),
                    ));
                }
            }
        }
    }
    Ok(())
}

fn tidy(blocks: Vec<DetailBlock>) -> Vec<DetailBlock> {
    blocks
        .into_iter()
        .map(|b| match b {
            DetailBlock::Image { key, alt } => DetailBlock::Image {
                key: key.trim().to_string(),
                alt: alt.trim().to_string(),
            },
            DetailBlock::Text { text } => DetailBlock::Text {
                text: text.trim().to_string(),
            },
            DetailBlock::Notice { title, text } => DetailBlock::Notice {
                title: title
                    .map(|t| t.trim().to_string())
                    .filter(|t| !t.is_empty()),
                text: text.trim().to_string(),
            },
        })
        .collect()
}

fn image_keys(blocks: &Value) -> HashSet<String> {
    blocks
        .as_array()
        .into_iter()
        .flatten()
        .filter(|b| b["type"] == "image")
        .filter_map(|b| b["key"].as_str().map(str::to_string))
        .collect()
}

fn str_list(v: &Value) -> Vec<String> {
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|x| x.as_str().map(str::to_string))
        .collect()
}

fn block_texts(blocks: &[DetailBlock]) -> Vec<&str> {
    blocks
        .iter()
        .flat_map(|b| match b {
            DetailBlock::Image { alt, .. } => vec![alt.as_str()],
            DetailBlock::Text { text } => vec![text.as_str()],
            DetailBlock::Notice { title, text } => {
                vec![title.as_deref().unwrap_or(""), text.as_str()]
            }
        })
        .collect()
}

/// 상세 한 벌의 저장소 파일 키 (추가 이미지 + 상세 이미지)
fn files_of(gallery: &[String], blocks: &Value) -> HashSet<String> {
    gallery.iter().cloned().chain(image_keys(blocks)).collect()
}

/// 이 상품의 추가 이미지 칸에 올린 파일 키인지 (`products/{id}/gallery/…`)
fn is_gallery_key(product_id: Uuid, key: &str) -> bool {
    key.strip_prefix(&format!("products/{product_id}/gallery/"))
        .is_some_and(|rest| !rest.is_empty() && !rest.contains('/'))
        && storage::is_stored_key(key)
}

/// 지운 파일 목록을 저장소에서 지운다 (저장소 키만; 샘플·외부 주소는 그대로)
async fn delete_files(ctx: &Ctx, keys: impl IntoIterator<Item = String>) -> usize {
    let mut n = 0;
    for k in keys.into_iter().filter(|k| storage::is_stored_key(k)) {
        n += 1;
        if let Err(e) = ctx.ext.storage.delete(&k).await {
            tracing::warn!(key = %k, error = %e, "뺀 상품 이미지 삭제 실패 (남아도 동작에는 영향 없음)");
        }
    }
    n
}

#[derive(sqlx::FromRow)]
struct DetailRow {
    status: String,
    gallery: Value,
    detail_blocks: Value,
    detail_edited_by: Option<Uuid>,
    detail_reviewed_at: Option<chrono::DateTime<chrono::Utc>>,
    detail_draft: Option<Value>,
    detail_draft_by: Option<Uuid>,
    detail_draft_at: Option<chrono::DateTime<chrono::Utc>>,
}

impl DetailRow {
    fn live_gallery(&self) -> Vec<String> {
        str_list(&self.gallery)
    }
    fn draft_gallery(&self) -> Vec<String> {
        self.detail_draft
            .as_ref()
            .map(|d| str_list(&d["gallery"]))
            .unwrap_or_default()
    }
    fn draft_blocks(&self) -> Value {
        self.detail_draft
            .as_ref()
            .map(|d| d["blocks"].clone())
            .unwrap_or_else(|| json!([]))
    }
    fn live_files(&self) -> HashSet<String> {
        files_of(&self.live_gallery(), &self.detail_blocks)
    }
    fn draft_files(&self) -> HashSet<String> {
        files_of(&self.draft_gallery(), &self.draft_blocks())
    }
}

async fn lock_row(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    product_id: Uuid,
) -> PResult<DetailRow> {
    sqlx::query_as(
        "SELECT status, gallery, detail_blocks, detail_edited_by, detail_reviewed_at,
                detail_draft, detail_draft_by, detail_draft_at
         FROM products WHERE id = $1 FOR UPDATE",
    )
    .bind(product_id)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or_else(|| ProcessError::rule(404, "NOT_FOUND", "상품을 찾을 수 없어요"))
}

fn conflict(code: &'static str, msg: &str) -> ProcessError {
    ProcessError::rule(409, code, msg)
}

/// 추가 이미지(키 순서)와 상세 블록 저장 (BR-77·78).
/// - 판매 중 상품: 고객 화면은 그대로 두고 초안으로 저장한다 → 고친 사람이 아닌 운영자가 확인(`review`)해야 반영된다.
///   고객 화면과 같아지면 초안을 지운다.
/// - 그 밖의 상품: 바로 반영하고 검수 표시를 지운다 → 판매 시작 전에 다시 확인해야 한다.
///
/// 이미지는 이 상품(고객 화면·초안)에 이미 있는 것이거나, 이 상품 칸에 새로 올린 파일만 쓸 수 있다.
pub async fn save(
    ctx: &Ctx,
    admin: &AdminUser,
    product_id: Uuid,
    gallery: Vec<String>,
    blocks: Vec<DetailBlock>,
) -> PResult<AdminProduct> {
    admin.require(&[Role::Ops])?;
    let blocks = tidy(blocks);
    check_blocks(&blocks)?;
    super::banned_words::check_admin(ctx, &block_texts(&blocks)).await?;
    if gallery.len() > MAX_GALLERY {
        return Err(bad(
            "GALLERY_FULL",
            format!("추가 이미지는 {MAX_GALLERY}장까지예요"),
        ));
    }
    let mut seen = HashSet::new();
    if !gallery.iter().all(|k| seen.insert(k.as_str())) {
        return Err(bad("DUPLICATE_IMAGE", "같은 이미지가 두 번 들어 있어요"));
    }

    let mut tx = ctx.pool.begin().await?;
    let row = lock_row(&mut tx, product_id).await?;
    let known: HashSet<String> = row
        .live_files()
        .union(&row.draft_files())
        .cloned()
        .collect();
    for k in &gallery {
        if !known.contains(k)
            && !(is_gallery_key(product_id, k) && ctx.ext.storage.get(k).await?.is_some())
        {
            return Err(bad(
                "UNKNOWN_IMAGE",
                format!("이 상품에 올린 추가 이미지가 아니에요: {k}"),
            ));
        }
    }
    for b in &blocks {
        if let DetailBlock::Image { key, .. } = b {
            // 새로 붙이는 이미지: 이 상품 상세 칸에 올린 파일이어야 한다
            if !known.contains(key)
                && !(is_detail_key(product_id, key) && ctx.ext.storage.get(key).await?.is_some())
            {
                return Err(bad(
                    "UNKNOWN_IMAGE",
                    "상세 이미지는 이 상품에 올린 이미지만 쓸 수 있어요",
                ));
            }
        }
    }
    let blocks_json = serde_json::to_value(&blocks).map_err(|e| ProcessError::Other(e.into()))?;
    let new_files = files_of(&gallery, &blocks_json);
    let live_files = row.live_files();
    let on_sale = row.status == "on_sale";
    let same_as_live = gallery == row.live_gallery() && blocks_json == row.detail_blocks;

    // 이번 저장으로 아무도 쓰지 않게 되는 파일
    let removed: Vec<String> = if on_sale {
        // 고객 화면은 그대로 → 지난 초안에만 있던 파일 중 새 초안에서 빠진 것
        row.draft_files()
            .into_iter()
            .filter(|k| !new_files.contains(k) && !live_files.contains(k))
            .collect()
    } else {
        live_files
            .union(&row.draft_files())
            .filter(|k| !new_files.contains(*k))
            .cloned()
            .collect()
    };
    let as_draft = on_sale && !same_as_live;
    if on_sale && same_as_live {
        sqlx::query(
            "UPDATE products SET detail_draft = NULL, detail_draft_by = NULL, detail_draft_at = NULL,
                    detail_rejected_reason = NULL, detail_rejected_by = NULL
             WHERE id = $1",
        )
        .bind(product_id)
        .execute(&mut *tx)
        .await?;
    } else if on_sale {
        sqlx::query(
            "UPDATE products SET detail_draft = $2, detail_draft_by = $3, detail_draft_at = now(),
                    detail_rejected_reason = NULL, detail_rejected_by = NULL
             WHERE id = $1",
        )
        .bind(product_id)
        .bind(json!({ "gallery": gallery, "blocks": blocks_json }))
        .bind(admin.id)
        .execute(&mut *tx)
        .await?;
    } else {
        sqlx::query(
            "UPDATE products SET gallery = $2, detail_blocks = $3, detail_edited_by = CASE WHEN $5 THEN detail_edited_by ELSE $4 END,
                    detail_reviewed_at = CASE WHEN $5 THEN detail_reviewed_at END,
                    detail_reviewed_by = CASE WHEN $5 THEN detail_reviewed_by END,
                    detail_draft = NULL, detail_draft_by = NULL, detail_draft_at = NULL,
                    detail_rejected_reason = NULL, detail_rejected_by = NULL, updated_at = now()
             WHERE id = $1",
        )
        .bind(product_id)
        .bind(json!(gallery))
        .bind(&blocks_json)
        .bind(admin.id)
        .bind(same_as_live)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;

    let removed_files = delete_files(ctx, removed).await;
    audit(
        ctx,
        admin.id,
        "product.detail_update",
        "product",
        &product_id.to_string(),
        json!({ "gallery": gallery.len(), "blocks": blocks.len(), "removedFiles": removed_files, "draft": as_draft }),
    )
    .await?;
    admin_products::get(ctx, product_id).await
}

/// 모바일 미리보기 확인 (BR-76). 초안이 있으면 고객 화면에 반영하고, 없으면 지금 상세를 확인한 것으로 남긴다.
/// 마지막으로 고친 사람은 확인할 수 없다. `draft_at`은 확인한 초안의 저장 시각 — 그 사이 초안이 바뀌면 409
pub async fn review(
    ctx: &Ctx,
    admin: &AdminUser,
    product_id: Uuid,
    draft_at: Option<chrono::DateTime<chrono::Utc>>,
) -> PResult<AdminProduct> {
    admin.require(&[Role::Ops])?;
    let mut tx = ctx.pool.begin().await?;
    let row = lock_row(&mut tx, product_id).await?;
    let mut removed = Vec::new();
    let published = row.detail_draft.is_some();
    if published {
        if draft_at != row.detail_draft_at {
            return Err(conflict(
                "DRAFT_CHANGED",
                "확인하는 사이 초안이 바뀌었어요. 새로 불러와 다시 확인해 주세요",
            ));
        }
        if row.detail_draft_by == Some(admin.id) {
            return Err(conflict(
                "SAME_ADMIN",
                "고친 사람과 다른 운영자가 확인해야 해요",
            ));
        }
        let blocks: Vec<DetailBlock> = serde_json::from_value(row.draft_blocks())
            .map_err(|e| ProcessError::Other(e.into()))?;
        // 초안을 저장한 뒤 금칙어가 늘었을 수 있다
        super::banned_words::check_admin(ctx, &block_texts(&blocks)).await?;
        let new_files = row.draft_files();
        removed = row
            .live_files()
            .into_iter()
            .filter(|k| !new_files.contains(k))
            .collect();
        sqlx::query(
            "UPDATE products SET gallery = detail_draft->'gallery', detail_blocks = detail_draft->'blocks',
                    detail_edited_by = detail_draft_by, detail_reviewed_at = now(), detail_reviewed_by = $2,
                    detail_draft = NULL, detail_draft_by = NULL, detail_draft_at = NULL,
                    detail_rejected_reason = NULL, detail_rejected_by = NULL, updated_at = now()
             WHERE id = $1",
        )
        .bind(product_id)
        .bind(admin.id)
        .execute(&mut *tx)
        .await?;
    } else {
        if row.detail_reviewed_at.is_some() {
            return Err(conflict("NOTHING_TO_REVIEW", "확인할 변경이 없어요"));
        }
        if row.detail_edited_by == Some(admin.id) {
            return Err(conflict(
                "SAME_ADMIN",
                "고친 사람과 다른 운영자가 확인해야 해요",
            ));
        }
        sqlx::query(
            "UPDATE products SET detail_reviewed_at = now(), detail_reviewed_by = $2 WHERE id = $1",
        )
        .bind(product_id)
        .bind(admin.id)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    let removed_files = delete_files(ctx, removed).await;
    audit(
        ctx,
        admin.id,
        "product.detail_review",
        "product",
        &product_id.to_string(),
        json!({ "published": published, "editedBy": row.detail_draft_by.or(row.detail_edited_by), "removedFiles": removed_files }),
    )
    .await?;
    admin_products::get(ctx, product_id).await
}

/// 초안 반려: 초안은 남기고 사유를 붙인다 → 고친 사람이 고쳐 다시 저장한다
pub async fn reject(
    ctx: &Ctx,
    admin: &AdminUser,
    product_id: Uuid,
    draft_at: Option<chrono::DateTime<chrono::Utc>>,
    reason: &str,
) -> PResult<AdminProduct> {
    admin.require(&[Role::Ops])?;
    let reason = reason.trim();
    if reason.is_empty() || len(reason) > 200 {
        return Err(bad(
            "REASON_REQUIRED",
            "반려 사유를 200자 안으로 적어 주세요",
        ));
    }
    let mut tx = ctx.pool.begin().await?;
    let row = lock_row(&mut tx, product_id).await?;
    if row.detail_draft.is_none() {
        return Err(conflict("NO_DRAFT", "확인을 기다리는 초안이 없어요"));
    }
    if draft_at != row.detail_draft_at {
        return Err(conflict(
            "DRAFT_CHANGED",
            "확인하는 사이 초안이 바뀌었어요. 새로 불러와 다시 확인해 주세요",
        ));
    }
    if row.detail_draft_by == Some(admin.id) {
        return Err(conflict(
            "SAME_ADMIN",
            "고친 사람과 다른 운영자가 반려해야 해요. 직접 고친 초안은 버리기를 눌러 주세요",
        ));
    }
    sqlx::query(
        "UPDATE products SET detail_rejected_reason = $2, detail_rejected_by = $3 WHERE id = $1",
    )
    .bind(product_id)
    .bind(reason)
    .bind(admin.id)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    audit(
        ctx,
        admin.id,
        "product.detail_reject",
        "product",
        &product_id.to_string(),
        json!({ "reason": reason, "editedBy": row.detail_draft_by }),
    )
    .await?;
    admin_products::get(ctx, product_id).await
}

/// 초안 버리기: 고객 화면 상세는 그대로, 초안에만 있던 파일은 지운다
pub async fn discard(ctx: &Ctx, admin: &AdminUser, product_id: Uuid) -> PResult<AdminProduct> {
    admin.require(&[Role::Ops])?;
    let mut tx = ctx.pool.begin().await?;
    let row = lock_row(&mut tx, product_id).await?;
    if row.detail_draft.is_none() {
        return Err(conflict("NO_DRAFT", "버릴 초안이 없어요"));
    }
    let live = row.live_files();
    let removed: Vec<String> = row
        .draft_files()
        .into_iter()
        .filter(|k| !live.contains(k))
        .collect();
    sqlx::query(
        "UPDATE products SET detail_draft = NULL, detail_draft_by = NULL, detail_draft_at = NULL,
                detail_rejected_reason = NULL, detail_rejected_by = NULL
         WHERE id = $1",
    )
    .bind(product_id)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    let removed_files = delete_files(ctx, removed).await;
    audit(
        ctx,
        admin.id,
        "product.detail_discard",
        "product",
        &product_id.to_string(),
        json!({ "editedBy": row.detail_draft_by, "removedFiles": removed_files }),
    )
    .await?;
    admin_products::get(ctx, product_id).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_reject_links_and_missing_alt() {
        let ok = vec![
            DetailBlock::Text {
                text: "**굵게**\n- 목록".into(),
            },
            DetailBlock::Notice {
                title: Some("안내".into()),
                text: "주차 불가".into(),
            },
        ];
        assert!(check_blocks(&ok).is_ok());
        for b in [
            DetailBlock::Text {
                text: "자세히 https://example.com".into(),
            },
            DetailBlock::Text {
                text: "[여기](x)".into(),
            },
            DetailBlock::Text {
                text: "<b>x</b>".into(),
            },
            DetailBlock::Notice {
                title: None,
                text: "www.example.com".into(),
            },
        ] {
            assert!(check_blocks(&[b]).is_err());
        }
        let no_alt = DetailBlock::Image {
            key: "k".into(),
            alt: " ".into(),
        };
        assert!(matches!(
            check_blocks(&[no_alt]),
            Err(ProcessError::Rule(422, "ALT_REQUIRED", _))
        ));
    }

    #[test]
    fn block_json_shape() {
        let v = serde_json::to_value(vec![
            DetailBlock::Image {
                key: "products/x/detail/a.jpg".into(),
                alt: "매장".into(),
            },
            DetailBlock::Notice {
                title: None,
                text: "t".into(),
            },
        ])
        .unwrap();
        assert_eq!(
            v,
            json!([{"type":"image","key":"products/x/detail/a.jpg","alt":"매장"},{"type":"notice","text":"t"}])
        );
    }
}
