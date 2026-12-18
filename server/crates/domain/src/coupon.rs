//! 쿠폰 상태 머신 (01-requirements 쿠폰 상태도). DB의 CHECK 값과 1:1.
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CouponStatus {
    Issuing,
    Active,
    Used,
    Expired,
    Cancelled,
    RefundPending,
    Refunded,
    IssueFailed,
}

impl CouponStatus {
    pub const ALL: [CouponStatus; 8] = [
        Self::Issuing,
        Self::Active,
        Self::Used,
        Self::Expired,
        Self::Cancelled,
        Self::RefundPending,
        Self::Refunded,
        Self::IssueFailed,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Issuing => "issuing",
            Self::Active => "active",
            Self::Used => "used",
            Self::Expired => "expired",
            Self::Cancelled => "cancelled",
            Self::RefundPending => "refund_pending",
            Self::Refunded => "refunded",
            Self::IssueFailed => "issue_failed",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|c| c.as_str() == s)
    }

    /// 허용된 전이만 true. 실제 갱신은 `WHERE status = 기대상태` 조건부 UPDATE로 한다(낙관적 전이).
    pub fn can_transition_to(self, to: CouponStatus) -> bool {
        use CouponStatus::*;
        matches!(
            (self, to),
            (Issuing, Active)
                | (Issuing, IssueFailed)
                | (Active, Used)
                | (Active, Expired)
                | (Active, Cancelled)        // 7일 청약철회(BR-40): 벤더 취소 성공
                | (Active, RefundPending)    // 받는 분 환불 신청(BR-42)
                | (Expired, RefundPending)   // 만료 후 잔액 환불
                | (Expired, Active)          // 연장 (BR-44)
                | (RefundPending, Refunded)
                | (RefundPending, Active)    // 환불 거절·벤더 조회 결과 미사용 복귀
                | (Used, Active) // 가맹점 사용 취소(당일)
        )
    }

    pub fn is_terminal(self) -> bool {
        matches!(self, Self::Cancelled | Self::Refunded | Self::IssueFailed)
    }
}

/// 7일 청약철회 가능 여부 (BR-40): 도달한 날(없으면 발급일, KST)부터 7일째 되는 날까지
pub fn withdrawal_open(
    base: chrono::DateTime<chrono::Utc>,
    now: chrono::DateTime<chrono::Utc>,
) -> bool {
    crate::time::kst_date(now) <= crate::time::kst_date(base) + chrono::Duration::days(7)
}

/// 연장 한 번에 늘리는 개월 수 (BR-41)
pub const EXTEND_MONTHS: u32 = 3;

/// 연장 후 유효기간. 발급일로부터 5년을 넘으면 None (BR-41)
pub fn extended_until(
    valid_until: chrono::NaiveDate,
    issued_at: chrono::DateTime<chrono::Utc>,
) -> Option<chrono::NaiveDate> {
    let next = valid_until.checked_add_months(chrono::Months::new(EXTEND_MONTHS))?;
    let cap = crate::time::kst_date(issued_at).checked_add_months(chrono::Months::new(60))?;
    (next <= cap).then_some(next)
}

/// 영업일 더하기 (토·일 제외). 공휴일 달력은 아직 없다 ⚖️ — 청약철회 환급 기한(BR-40 3영업일)에 쓴다
pub fn add_business_days(
    from: chrono::DateTime<chrono::Utc>,
    days: u32,
) -> chrono::DateTime<chrono::Utc> {
    use chrono::Datelike;
    let mut t = from;
    let mut left = days;
    while left > 0 {
        t += chrono::Duration::days(1);
        let wd = crate::time::to_kst(t).weekday();
        if wd != chrono::Weekday::Sat && wd != chrono::Weekday::Sun {
            left -= 1;
        }
    }
    t
}

/// 만료 통지 회차 (BR-50 ⚖️): (회차, 만료 며칠 전)
pub const EXPIRY_ROUNDS: [(i16, i64); 3] = [(1, 30), (2, 7), (3, 1)];

/// 오늘 보낼 회차: 켜진 회차 중 `만료일 - 일수 ≤ 오늘`인 가장 늦은 회차 (밀린 회차는 마지막 것만 따라잡는다).
/// 만료일이 지났으면 None. `enabled`는 EXPIRY_ROUNDS 순서
pub fn due_expiry_round(
    valid_until: chrono::NaiveDate,
    today: chrono::NaiveDate,
    enabled: [bool; 3],
) -> Option<i16> {
    if valid_until < today {
        return None;
    }
    EXPIRY_ROUNDS
        .iter()
        .zip(enabled)
        .filter(|((_, days), on)| *on && valid_until - chrono::Duration::days(*days) <= today)
        .map(|((seq, _), _)| *seq)
        .max()
}

#[cfg(test)]
mod rule_tests {
    use super::*;
    use chrono::{DateTime, NaiveDate, Utc};

    fn t(s: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc)
    }

    #[test]
    fn br40_withdrawal_window_counts_kst_days() {
        // 12/10 23:30 KST 도달 → 12/17 23:59 KST까지
        let base = t("2026-12-10T14:30:00Z");
        assert!(withdrawal_open(base, t("2026-12-17T14:59:00Z")));
        assert!(!withdrawal_open(base, t("2026-12-17T15:00:00Z")));
    }

    #[test]
    fn br41_extension_capped_at_five_years() {
        let issued = t("2026-01-10T01:00:00Z");
        let d = |s: &str| NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap();
        assert_eq!(
            extended_until(d("2026-04-10"), issued),
            Some(d("2026-07-10"))
        );
        assert_eq!(extended_until(d("2030-11-30"), issued), None);
        assert_eq!(
            extended_until(d("2030-10-10"), issued),
            Some(d("2031-01-10"))
        );
    }

    #[test]
    fn business_days_skip_weekends() {
        // 2026-12-18 금요일 → 3영업일 = 12-23 수요일
        let r = add_business_days(t("2026-12-18T01:00:00Z"), 3);
        assert_eq!(crate::time::kst_date(r).to_string(), "2026-12-23");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip() {
        for s in CouponStatus::ALL {
            assert_eq!(CouponStatus::parse(s.as_str()), Some(s));
        }
    }

    #[test]
    fn terminal_states_have_no_exit() {
        for from in CouponStatus::ALL.into_iter().filter(|s| s.is_terminal()) {
            for to in CouponStatus::ALL {
                assert!(!from.can_transition_to(to), "{from:?} -> {to:?}");
            }
        }
    }

    #[test]
    fn key_transitions() {
        use CouponStatus::*;
        assert!(Issuing.can_transition_to(Active));
        assert!(!Issuing.can_transition_to(Used));
        assert!(!Used.can_transition_to(Refunded));
        assert!(RefundPending.can_transition_to(Refunded));
    }
}

#[cfg(test)]
mod expiry_round_tests {
    use super::*;
    use chrono::NaiveDate;

    fn d(s: &str) -> NaiveDate {
        NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap()
    }

    #[test]
    fn picks_latest_due_round() {
        let all = [true; 3];
        let until = d("2027-01-31");
        assert_eq!(
            due_expiry_round(until, d("2026-12-31"), all),
            None,
            "31일 전"
        );
        assert_eq!(
            due_expiry_round(until, d("2027-01-01"), all),
            Some(1),
            "30일 전"
        );
        assert_eq!(due_expiry_round(until, d("2027-01-20"), all), Some(1));
        assert_eq!(
            due_expiry_round(until, d("2027-01-24"), all),
            Some(2),
            "7일 전"
        );
        assert_eq!(
            due_expiry_round(until, d("2027-01-30"), all),
            Some(3),
            "1일 전"
        );
        assert_eq!(
            due_expiry_round(until, d("2027-01-31"), all),
            Some(3),
            "당일도 1일 전 회차로 따라잡기"
        );
        assert_eq!(
            due_expiry_round(until, d("2027-02-01"), all),
            None,
            "지났으면 없음"
        );
    }

    #[test]
    fn respects_disabled_rounds() {
        let until = d("2027-01-31");
        assert_eq!(
            due_expiry_round(until, d("2027-01-05"), [false, true, true]),
            None
        );
        assert_eq!(
            due_expiry_round(until, d("2027-01-25"), [false, true, true]),
            Some(2)
        );
        assert_eq!(
            due_expiry_round(until, d("2027-01-30"), [true, true, false]),
            Some(2)
        );
        assert_eq!(due_expiry_round(until, d("2027-01-30"), [false; 3]), None);
    }
}
