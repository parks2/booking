//! 예약 규칙 (07-booking.md BR-82·85·86·90). I/O 없음
use chrono::{DateTime, Duration, NaiveDate, NaiveTime, TimeZone, Utc};
use rand::Rng;
use serde::{Deserialize, Serialize};

/// 취소 규정 한 구간: `until`까지 취소하면 `refund_bps` 환불 (`bookings.cancel_policy` JSON 원소)
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PolicyRule {
    pub until: DateTime<Utc>,
    pub refund_bps: i32,
}

/// 견적 유효시간 (BR-82)
pub const QUOTE_TTL_MINUTES: i64 = 15;
/// 결제 후 이 시간 안에 확정되지 않으면 운영자 큐 (BR-84)
pub const NEEDS_REVIEW_AFTER_MINUTES: i64 = 30;

/// 취소 요청 시각의 환불 비율 (BR-85). 구간은 순서와 상관없이 가장 이른 `until`부터 본다. 다 지났으면 0
pub fn refund_bps_at(policy: &[PolicyRule], now: DateTime<Utc>) -> i32 {
    let mut rules: Vec<&PolicyRule> = policy.iter().collect();
    rules.sort_by_key(|r| r.until);
    rules
        .into_iter()
        .find(|r| now <= r.until)
        .map(|r| r.refund_bps.clamp(0, 10_000))
        .unwrap_or(0)
}

/// 환불 금액: 원 단위 내림 (고객에게 불리하지 않게 하려면 비율 구간에서 조정한다)
pub fn refund_amount(amount: i64, bps: i32) -> i64 {
    amount * bps as i64 / 10_000
}

/// 무료 취소 기한: 100% 환불 구간의 가장 늦은 시각
pub fn free_cancel_until(policy: &[PolicyRule]) -> Option<DateTime<Utc>> {
    policy
        .iter()
        .filter(|r| r.refund_bps >= 10_000)
        .map(|r| r.until)
        .max()
}

/// 직접 계약 숙소 규정 `[{"until_days_before":3,"refund_bps":10000}]` → 체크인 시각 기준 절대 시각
pub fn policy_from_days_before(
    check_in: DateTime<Utc>,
    days_bps: &[(i64, i32)],
) -> Vec<PolicyRule> {
    let mut v: Vec<PolicyRule> = days_bps
        .iter()
        .map(|(d, bps)| PolicyRule {
            until: check_in - Duration::days(*d),
            refund_bps: *bps,
        })
        .collect();
    v.sort_by_key(|r| r.until);
    v
}

/// 고객에게 보이는 예약번호: B + KST yymmdd + 6자리
pub fn booking_no(now: DateTime<Utc>, rng: &mut impl Rng) -> String {
    format!(
        "B{}{:06}",
        crate::time::to_kst(now).format("%y%m%d"),
        rng.gen_range(0..1_000_000)
    )
}

/// KST 날짜·시각 → UTC
pub fn kst_at(date: NaiveDate, time: NaiveTime) -> DateTime<Utc> {
    crate::time::kst()
        .from_local_datetime(&date.and_time(time))
        .unwrap()
        .with_timezone(&Utc)
}

/// 숙박 날짜들 (체크인 날부터 체크아웃 전날까지)
pub fn stay_dates(check_in: NaiveDate, check_out: NaiveDate) -> Vec<NaiveDate> {
    check_in
        .iter_days()
        .take_while(|d| *d < check_out)
        .collect()
}

/// 이용 완료 시각: 체크아웃(반납) 다음 날 0시 KST (BR-90)
pub fn completion_at(end_at: DateTime<Utc>) -> DateTime<Utc> {
    crate::time::kst_day_start(end_at) + Duration::days(1)
}

/// 앱에서 취소할 수 있는가 (BR-86: 체크인·대여 시작 이후에는 고객센터)
pub fn cancellable(
    status: &str,
    start_at: DateTime<Utc>,
    now: DateTime<Utc>,
) -> Result<(), &'static str> {
    if status != "confirmed" {
        return Err("취소할 수 있는 상태가 아니에요");
    }
    if now >= start_at {
        return Err("이용 시작 후에는 고객센터로 문의해 주세요");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(s: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc)
    }

    #[test]
    fn br85_refund_rate_by_request_time() {
        let policy = vec![
            PolicyRule {
                until: t("2027-01-09T06:00:00Z"),
                refund_bps: 5_000,
            },
            PolicyRule {
                until: t("2027-01-07T06:00:00Z"),
                refund_bps: 10_000,
            },
        ];
        assert_eq!(refund_bps_at(&policy, t("2027-01-01T00:00:00Z")), 10_000);
        assert_eq!(refund_bps_at(&policy, t("2027-01-07T06:00:00Z")), 10_000);
        assert_eq!(refund_bps_at(&policy, t("2027-01-08T00:00:00Z")), 5_000);
        assert_eq!(refund_bps_at(&policy, t("2027-01-10T00:00:00Z")), 0);
        assert_eq!(refund_amount(128_000, 5_000), 64_000);
        assert_eq!(refund_amount(99_999, 3_333), 33_329);
        assert_eq!(free_cancel_until(&policy), Some(t("2027-01-07T06:00:00Z")));
        assert_eq!(refund_bps_at(&[], t("2027-01-01T00:00:00Z")), 0);
    }

    #[test]
    fn dates_and_completion() {
        let ci = NaiveDate::from_ymd_opt(2027, 1, 10).unwrap();
        let co = NaiveDate::from_ymd_opt(2027, 1, 12).unwrap();
        assert_eq!(stay_dates(ci, co).len(), 2);
        let check_out = kst_at(co, NaiveTime::from_hms_opt(11, 0, 0).unwrap());
        assert_eq!(check_out, t("2027-01-12T02:00:00Z"));
        // 1/12 11시 체크아웃 → 1/13 0시 KST = 1/12 15:00Z
        assert_eq!(completion_at(check_out), t("2027-01-12T15:00:00Z"));
        let policy = policy_from_days_before(
            kst_at(ci, NaiveTime::from_hms_opt(15, 0, 0).unwrap()),
            &[(1, 5_000), (3, 10_000)],
        );
        assert_eq!(policy[0].refund_bps, 10_000);
        assert_eq!(policy[0].until, t("2027-01-07T06:00:00Z"));
    }

    #[test]
    fn cancel_window_and_number() {
        let start = t("2027-01-10T06:00:00Z");
        assert!(cancellable("confirmed", start, t("2027-01-09T00:00:00Z")).is_ok());
        assert!(cancellable("confirmed", start, start).is_err());
        assert!(cancellable("booking", start, t("2027-01-09T00:00:00Z")).is_err());
        let no = booking_no(t("2026-12-18T00:00:00Z"), &mut rand::thread_rng());
        assert!(no.starts_with("B261218") && no.len() == 13);
    }
}
