//! 주문 모양 검증 — BR-01(선물 받는 분 1~50명, 번호 중복 금지), BR-02(나에게 1~10장), BR-09(비회원 한도).
use crate::phone::Phone;
use std::collections::HashSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Purpose {
    SelfUse,
    Gift,
}

impl Purpose {
    pub fn as_str(self) -> &'static str {
        match self {
            Purpose::SelfUse => "self",
            Purpose::Gift => "gift",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum OrderShapeError {
    #[error("받는 분은 1~50명이에요")]
    RecipientCount,
    #[error("같은 번호를 두 번 넣었어요")]
    DuplicateRecipient,
    #[error("나에게 구매는 1~10장이에요")]
    SelfQuantity,
    #[error("상품당 최대 {0}장까지 살 수 있어요")]
    MaxPerOrder(i32),
    #[error("비회원은 1회 {0}원까지 결제할 수 있어요")]
    GuestPerOrderLimit(i64),
    #[error("비회원은 하루 {0}원까지 결제할 수 있어요")]
    GuestDailyLimit(i64),
}

pub const MAX_RECIPIENTS: usize = 50;
pub const MAX_SELF_QUANTITY: i32 = 10;

/// 쿠폰 장수를 돌려준다. 선물은 받는 분 1명당 1장이라 `quantity`를 무시한다(05-api §2.3).
pub fn coupon_count(
    purpose: Purpose,
    quantity: i32,
    recipients: &[Phone],
    max_per_order: Option<i32>,
) -> Result<i32, OrderShapeError> {
    let n = match purpose {
        Purpose::Gift => {
            if recipients.is_empty() || recipients.len() > MAX_RECIPIENTS {
                return Err(OrderShapeError::RecipientCount);
            }
            let unique: HashSet<&Phone> = recipients.iter().collect();
            if unique.len() != recipients.len() {
                return Err(OrderShapeError::DuplicateRecipient);
            }
            recipients.len() as i32
        }
        Purpose::SelfUse => {
            if !(1..=MAX_SELF_QUANTITY).contains(&quantity) {
                return Err(OrderShapeError::SelfQuantity);
            }
            quantity
        }
    };
    match max_per_order {
        Some(max) if n > max => Err(OrderShapeError::MaxPerOrder(max)),
        _ => Ok(n),
    }
}

/// BR-09 초안 값 (flag로 조정 예정)
#[derive(Debug, Clone, Copy)]
pub struct GuestLimits {
    pub per_order: i64,
    pub per_day: i64,
}

impl Default for GuestLimits {
    fn default() -> Self {
        GuestLimits {
            per_order: 300_000,
            per_day: 500_000,
        }
    }
}

pub fn check_guest_limit(
    limits: GuestLimits,
    total: i64,
    paid_today: i64,
) -> Result<(), OrderShapeError> {
    if total > limits.per_order {
        return Err(OrderShapeError::GuestPerOrderLimit(limits.per_order));
    }
    if paid_today + total > limits.per_day {
        return Err(OrderShapeError::GuestDailyLimit(limits.per_day));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> Phone {
        Phone::parse(s).unwrap()
    }

    #[test]
    fn gift_counts_recipients_and_ignores_quantity() {
        let r = [p("01011112222"), p("01033334444")];
        assert_eq!(coupon_count(Purpose::Gift, 99, &r, None), Ok(2));
    }

    #[test]
    fn gift_rejects_duplicates_and_bounds() {
        let dup = [p("010-1111-2222"), p("01011112222")];
        assert_eq!(
            coupon_count(Purpose::Gift, 1, &dup, None),
            Err(OrderShapeError::DuplicateRecipient)
        );
        assert_eq!(
            coupon_count(Purpose::Gift, 1, &[], None),
            Err(OrderShapeError::RecipientCount)
        );
        let many: Vec<Phone> = (0..51).map(|i| p(&format!("0101000{i:04}"))).collect();
        assert_eq!(
            coupon_count(Purpose::Gift, 1, &many, None),
            Err(OrderShapeError::RecipientCount)
        );
    }

    #[test]
    fn self_quantity_and_max_per_order() {
        assert_eq!(coupon_count(Purpose::SelfUse, 10, &[], None), Ok(10));
        assert_eq!(
            coupon_count(Purpose::SelfUse, 0, &[], None),
            Err(OrderShapeError::SelfQuantity)
        );
        assert_eq!(
            coupon_count(Purpose::SelfUse, 11, &[], None),
            Err(OrderShapeError::SelfQuantity)
        );
        assert_eq!(
            coupon_count(Purpose::SelfUse, 3, &[], Some(2)),
            Err(OrderShapeError::MaxPerOrder(2))
        );
    }

    #[test]
    fn guest_limits() {
        let l = GuestLimits::default();
        assert!(check_guest_limit(l, 300_000, 0).is_ok());
        assert_eq!(
            check_guest_limit(l, 300_001, 0),
            Err(OrderShapeError::GuestPerOrderLimit(300_000))
        );
        assert_eq!(
            check_guest_limit(l, 200_001, 300_000),
            Err(OrderShapeError::GuestDailyLimit(500_000))
        );
    }
}
