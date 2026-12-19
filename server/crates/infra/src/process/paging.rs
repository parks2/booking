//! 어드민 목록 페이지 나누기: `?page=1&size=50` (크기 100까지). 응답은 `{items, page, size, total}`.
//! 전체 건수는 같은 쿼리의 `count(*) OVER ()`로 함께 읽는다 (`Counted`)
use serde::{Deserialize, Serialize};

pub const DEFAULT_SIZE: u32 = 50;
pub const MAX_SIZE: u32 = 100;

#[derive(Debug, Default, Clone, Copy, Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub struct PageParams {
    /// 1부터 (기본 1)
    pub page: Option<u32>,
    /// 한 쪽 건수 (기본 50, 100까지)
    pub size: Option<u32>,
}

impl PageParams {
    pub fn page(&self) -> i64 {
        self.page.unwrap_or(1).max(1) as i64
    }
    pub fn size(&self) -> i64 {
        self.size.unwrap_or(DEFAULT_SIZE).clamp(1, MAX_SIZE) as i64
    }
    pub fn offset(&self) -> i64 {
        (self.page() - 1) * self.size()
    }
    /// 행 목록(`Counted`) → 한 쪽
    pub fn wrap<R, T>(&self, rows: Vec<Counted<R>>, f: impl FnMut(R) -> T) -> Page<T> {
        let total = rows.first().map(|r| r.total).unwrap_or(0);
        Page {
            items: rows.into_iter().map(|r| r.row).map(f).collect(),
            page: self.page(),
            size: self.size(),
            total,
        }
    }
}

/// 한 쪽. `total`은 조건에 맞는 전체 건수 (마지막 쪽을 넘으면 0)
#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
pub struct Page<T> {
    pub items: Vec<T>,
    pub page: i64,
    pub size: i64,
    pub total: i64,
}

/// 행 + `count(*) OVER () AS total`
#[derive(Debug, sqlx::FromRow)]
pub struct Counted<T> {
    #[sqlx(flatten)]
    pub row: T,
    pub total: i64,
}

/// SELECT 문의 주 테이블 앞(`from`, 예: "FROM orders o")에 `count(*) OVER () AS total`을 넣는다
pub fn counted(select: &str, from: &str) -> String {
    debug_assert!(select.contains(from), "{from}");
    select.replacen(from, &format!(", count(*) OVER () AS total {from}"), 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_params_clamp() {
        let p = PageParams {
            page: Some(0),
            size: Some(500),
        };
        assert_eq!((p.page(), p.size(), p.offset()), (1, 100, 0));
        let p = PageParams {
            page: Some(3),
            size: None,
        };
        assert_eq!((p.page(), p.size(), p.offset()), (3, 50, 100));
    }
}
