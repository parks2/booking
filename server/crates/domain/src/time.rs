//! 업무 날짜는 KST 기준 (한국은 서머타임 없음)
use chrono::{DateTime, Duration, FixedOffset, NaiveDate, TimeZone, Utc};

pub fn kst() -> FixedOffset {
    FixedOffset::east_opt(9 * 3600).unwrap()
}

pub fn to_kst(t: DateTime<Utc>) -> DateTime<FixedOffset> {
    t.with_timezone(&kst())
}

pub fn kst_date(t: DateTime<Utc>) -> NaiveDate {
    to_kst(t).date_naive()
}

/// KST 오늘 0시의 UTC 시각
pub fn kst_day_start(t: DateTime<Utc>) -> DateTime<Utc> {
    let d = kst_date(t);
    kst()
        .from_local_datetime(&d.and_hms_opt(0, 0, 0).unwrap())
        .unwrap()
        .with_timezone(&Utc)
}

/// 구매일 포함 유효기간 마지막 날 (valid_days=90 → 오늘 + 89일까지가 아니라 오늘 + 90일. 상세 화면 "구매일부터 90일")
pub fn valid_until(issued_at: DateTime<Utc>, valid_days: i32) -> NaiveDate {
    kst_date(issued_at) + Duration::days(valid_days as i64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kst_boundaries() {
        let t = DateTime::parse_from_rfc3339("2026-12-15T15:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        assert_eq!(kst_date(t).to_string(), "2026-12-16");
        assert_eq!(kst_day_start(t).to_rfc3339(), "2026-12-15T15:00:00+00:00");
        assert_eq!(valid_until(t, 90).to_string(), "2027-03-16");
    }
}
