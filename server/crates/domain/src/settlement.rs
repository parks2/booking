//! 가맹점 정산 계산 (BR-60·61). 정산 기간은 KST 달력 월
use chrono::{Datelike, NaiveDate};

/// 수수료 = 금액 × 수수료율, 원 미만 버림 (BR-61)
pub fn commission(gross: i64, bps: i32) -> i64 {
    gross * i64::from(bps) / 10_000
}

/// 총 수수료를 쿠폰별로 나눈다 (금액 비례, 끝전 처리는 money::allocate와 같음). 합은 항상 총 수수료
pub fn split_commission(amounts: &[i64], bps: i32) -> (i64, Vec<i64>) {
    let total = commission(amounts.iter().sum(), bps);
    (total, crate::money::allocate(total, amounts))
}

/// "YYYY-MM" → (첫날, 마지막 날)
pub fn month_bounds(month: &str) -> Option<(NaiveDate, NaiveDate)> {
    let (y, m) = month.split_once('-')?;
    if y.len() != 4 || m.len() != 2 {
        return None;
    }
    let start = NaiveDate::from_ymd_opt(y.parse().ok()?, m.parse().ok()?, 1)?;
    let next = if start.month() == 12 {
        NaiveDate::from_ymd_opt(start.year() + 1, 1, 1)?
    } else {
        NaiveDate::from_ymd_opt(start.year(), start.month() + 1, 1)?
    };
    Some((start, next.pred_opt()?))
}

/// 달이 끝났는지 (그 달의 마지막 날 < 오늘). 진행 중인 달은 정산하지 않는다
pub fn month_closed(end: NaiveDate, today: NaiveDate) -> bool {
    end < today
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commission_floors_and_splits() {
        assert_eq!(commission(45_000, 1000), 4_500);
        assert_eq!(commission(14_999, 1250), 1_874); // 1874.875 → 버림
        let (total, parts) = split_commission(&[45_000, 45_000, 14_999], 1250);
        assert_eq!(total, commission(104_999, 1250));
        assert_eq!(parts.iter().sum::<i64>(), total);
        assert!(parts
            .iter()
            .zip([45_000, 45_000, 14_999])
            .all(|(c, a)| *c <= a));
        assert_eq!(split_commission(&[], 1000), (0, vec![]));
    }

    #[test]
    fn months() {
        let d = |y, m, dd| NaiveDate::from_ymd_opt(y, m, dd).unwrap();
        assert_eq!(
            month_bounds("2026-11"),
            Some((d(2026, 11, 1), d(2026, 11, 30)))
        );
        assert_eq!(
            month_bounds("2026-12"),
            Some((d(2026, 12, 1), d(2026, 12, 31)))
        );
        assert_eq!(
            month_bounds("2028-02"),
            Some((d(2028, 2, 1), d(2028, 2, 29)))
        );
        assert_eq!(month_bounds("2026-13"), None);
        assert_eq!(month_bounds("2026-1"), None);
        assert!(month_closed(d(2026, 11, 30), d(2026, 12, 1)));
        assert!(!month_closed(d(2026, 12, 31), d(2026, 12, 19)));
    }
}
