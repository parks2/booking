//! outbox 토픽별 정책 (03-architecture §2, R-09). 가맹점 문자도 `notification.send`를 쓴다(08 §5).
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Topic {
    CouponIssue,
    NotificationSend,
    VendorCancel,
    PaymentCancel,
    VendorExtend,
    BookingCreate,
    SupplierCancel,
}

impl Topic {
    pub const ALL: [Topic; 7] = [
        Topic::CouponIssue,
        Topic::NotificationSend,
        Topic::VendorCancel,
        Topic::PaymentCancel,
        Topic::VendorExtend,
        Topic::BookingCreate,
        Topic::SupplierCancel,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Topic::CouponIssue => "coupon.issue",
            Topic::NotificationSend => "notification.send",
            Topic::VendorCancel => "vendor.cancel",
            Topic::PaymentCancel => "payment.cancel",
            Topic::VendorExtend => "vendor.extend",
            Topic::BookingCreate => "booking.create",
            Topic::SupplierCancel => "supplier.cancel",
        }
    }

    pub fn parse(s: &str) -> Option<Topic> {
        Topic::ALL.into_iter().find(|t| t.as_str() == s)
    }

    /// DB 기본값 없이 적재할 때 반드시 넣는 값
    pub fn max_attempts(self) -> i32 {
        match self {
            Topic::CouponIssue | Topic::PaymentCancel => 8,
            Topic::NotificationSend => 3,
            Topic::VendorCancel
            | Topic::VendorExtend
            | Topic::BookingCreate
            | Topic::SupplierCancel => 6,
        }
    }
}

/// 실패 후 다음 실행까지: 2^attempts × 30초, 최대 1시간
pub fn backoff(attempts: i32) -> Duration {
    let exp = attempts.clamp(0, 16) as u32;
    let secs = 30u64.saturating_mul(1u64 << exp);
    Duration::from_secs(secs.min(3600))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backoff_grows_and_caps() {
        assert_eq!(backoff(0), Duration::from_secs(30));
        assert_eq!(backoff(1), Duration::from_secs(60));
        assert_eq!(backoff(3), Duration::from_secs(240));
        assert_eq!(backoff(7), Duration::from_secs(3600));
        assert_eq!(backoff(100), Duration::from_secs(3600));
    }

    #[test]
    fn topics_roundtrip() {
        for t in Topic::ALL {
            assert_eq!(Topic::parse(t.as_str()), Some(t));
            assert!(t.max_attempts() > 0);
        }
    }
}
