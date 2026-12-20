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

/// 08~21시(KST) 발송 창 (BR-31). 창 안이면 None, 밖이면 다음 08:00 KST
pub fn quiet_hours_resume(t: DateTime<Utc>) -> Option<DateTime<Utc>> {
    use chrono::Timelike;
    let local = to_kst(t);
    let h = local.hour();
    if (8..21).contains(&h) {
        return None;
    }
    let day = if h >= 21 {
        local.date_naive().succ_opt()?
    } else {
        local.date_naive()
    };
    Some(
        kst()
            .from_local_datetime(&day.and_hms_opt(8, 0, 0)?)
            .single()?
            .with_timezone(&Utc),
    )
}

/// 가맹점이 정한 방해 금지 시간(KST, `from`~`to`, 자정을 넘겨도 됨). 그 안이면 끝나는 시각, 밖이면 None
pub fn quiet_window_resume(
    t: DateTime<Utc>,
    from: chrono::NaiveTime,
    to: chrono::NaiveTime,
) -> Option<DateTime<Utc>> {
    if from == to {
        return None;
    }
    let local = to_kst(t);
    let now = local.time();
    let today = local.date_naive();
    let end_day = if from < to {
        if now < from || now >= to {
            return None;
        }
        today
    } else if now >= from {
        today.succ_opt()?
    } else if now < to {
        today
    } else {
        return None;
    };
    Some(
        kst()
            .from_local_datetime(&end_day.and_time(to))
            .single()?
            .with_timezone(&Utc),
    )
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

    #[test]
    fn quiet_hours() {
        let utc = |s: &str| DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc);
        assert_eq!(quiet_hours_resume(utc("2026-12-18T10:00:00+09:00")), None);
        assert_eq!(quiet_hours_resume(utc("2026-12-18T20:59:00+09:00")), None);
        assert_eq!(
            quiet_hours_resume(utc("2026-12-18T21:00:00+09:00")),
            Some(utc("2026-12-19T08:00:00+09:00"))
        );
        assert_eq!(
            quiet_hours_resume(utc("2026-12-18T03:00:00+09:00")),
            Some(utc("2026-12-18T08:00:00+09:00"))
        );
    }

    #[test]
    fn partner_quiet_window() {
        let utc = |s: &str| DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc);
        let hm = |h, m| chrono::NaiveTime::from_hms_opt(h, m, 0).unwrap();
        // 22:00 ~ 07:00 (자정 넘김)
        let (f, t) = (hm(22, 0), hm(7, 0));
        assert_eq!(
            quiet_window_resume(utc("2026-12-18T21:59:00+09:00"), f, t),
            None
        );
        assert_eq!(
            quiet_window_resume(utc("2026-12-18T23:10:00+09:00"), f, t),
            Some(utc("2026-12-19T07:00:00+09:00"))
        );
        assert_eq!(
            quiet_window_resume(utc("2026-12-19T06:59:00+09:00"), f, t),
            Some(utc("2026-12-19T07:00:00+09:00"))
        );
        assert_eq!(
            quiet_window_resume(utc("2026-12-19T07:00:00+09:00"), f, t),
            None
        );
        // 13:00 ~ 14:00 (같은 날)
        let (f, t) = (hm(13, 0), hm(14, 0));
        assert_eq!(
            quiet_window_resume(utc("2026-12-18T13:30:00+09:00"), f, t),
            Some(utc("2026-12-18T14:00:00+09:00"))
        );
        assert_eq!(
            quiet_window_resume(utc("2026-12-18T14:00:00+09:00"), f, t),
            None
        );
    }
}
