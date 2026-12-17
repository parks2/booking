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
