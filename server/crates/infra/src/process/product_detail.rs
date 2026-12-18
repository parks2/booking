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

/// 추가 이미지(키 순서)와 상세 블록 저장. 추가 이미지는 이미 올린 것 중에서만 순서를 바꾸거나 뺄 수 있다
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
    let texts: Vec<&str> = blocks
        .iter()
        .flat_map(|b| match b {
            DetailBlock::Image { alt, .. } => vec![alt.as_str()],
            DetailBlock::Text { text } => vec![text.as_str()],
            DetailBlock::Notice { title, text } => {
                vec![title.as_deref().unwrap_or(""), text.as_str()]
            }
        })
        .collect();
    super::banned_words::check_admin(ctx, &texts).await?;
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
    let row: Option<(Value, Value)> =
        sqlx::query_as("SELECT gallery, detail_blocks FROM products WHERE id = $1 FOR UPDATE")
            .bind(product_id)
            .fetch_optional(&mut *tx)
            .await?;
    let Some((old_gallery, old_blocks)) = row else {
        return Err(ProcessError::rule(
            404,
            "NOT_FOUND",
            "상품을 찾을 수 없어요",
        ));
    };
    let old_gallery = str_list(&old_gallery);
    if let Some(k) = gallery.iter().find(|k| !old_gallery.contains(k)) {
        return Err(bad(
            "UNKNOWN_IMAGE",
            format!("이 상품에 올린 추가 이미지가 아니에요: {k}"),
        ));
    }
    let old_detail = image_keys(&old_blocks);
    let mut new_detail = HashSet::new();
    for b in &blocks {
        if let DetailBlock::Image { key, .. } = b {
            if !old_detail.contains(key) {
                // 새로 붙이는 이미지: 이 상품 상세 칸에 올린 파일이어야 한다
                let uploaded =
                    is_detail_key(product_id, key) && ctx.ext.storage.get(key).await?.is_some();
                if !uploaded {
                    return Err(bad(
                        "UNKNOWN_IMAGE",
                        "상세 이미지는 이 상품에 올린 이미지만 쓸 수 있어요",
                    ));
                }
            }
            new_detail.insert(key.clone());
        }
    }
    let blocks_json = serde_json::to_value(&blocks).map_err(|e| ProcessError::Other(e.into()))?;
    sqlx::query("UPDATE products SET gallery = $2, detail_blocks = $3 WHERE id = $1")
        .bind(product_id)
        .bind(json!(gallery))
        .bind(&blocks_json)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;

    // 빠진 파일 지우기 (저장소 키만; 샘플·외부 주소는 그대로)
    let removed: Vec<String> = old_gallery
        .iter()
        .filter(|k| !gallery.contains(k))
        .chain(old_detail.iter().filter(|k| !new_detail.contains(*k)))
        .filter(|k| storage::is_stored_key(k))
        .cloned()
        .collect();
    for k in &removed {
        if let Err(e) = ctx.ext.storage.delete(k).await {
            tracing::warn!(key = %k, error = %e, "뺀 상품 이미지 삭제 실패 (남아도 동작에는 영향 없음)");
        }
    }
    audit(
        ctx,
        admin.id,
        "product.detail_update",
        "product",
        &product_id.to_string(),
        json!({ "gallery": gallery.len(), "blocks": blocks.len(), "removedFiles": removed.len() }),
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
