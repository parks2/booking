//! 금액은 원 단위 i64(ADR-06). 배분 규칙은 BR-08.

/// 할인율(%) — 목록 카드의 "n%" 표시용. 정가가 0이거나 할인이 없으면 0.
pub fn discount_percent(list_price: i64, sale_price: i64) -> i32 {
    if list_price <= 0 || sale_price >= list_price {
        return 0;
    }
    (((list_price - sale_price) * 100) / list_price) as i32
}

/// BR-08: 주문 총액을 품목(쿠폰)별 정가 비율로 배분한다. 끝전은 마지막 품목에 붙인다.
/// `weights`는 각 품목의 판매가, `total`은 할인 후 주문 총액. 합계는 항상 `total`과 같다.
pub fn allocate(total: i64, weights: &[i64]) -> Vec<i64> {
    let sum: i64 = weights.iter().sum();
    if weights.is_empty() {
        return vec![];
    }
    if sum == 0 {
        let mut v = vec![0; weights.len()];
        *v.last_mut().unwrap() = total;
        return v;
    }
    let mut out: Vec<i64> = weights
        .iter()
        .map(|w| ((*w as i128 * total as i128) / sum as i128) as i64)
        .collect();
    let allocated: i64 = out.iter().sum();
    *out.last_mut().unwrap() += total - allocated;
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percent() {
        assert_eq!(discount_percent(50_000, 45_000), 10);
        assert_eq!(discount_percent(0, 0), 0);
        assert_eq!(discount_percent(10_000, 10_000), 0);
        assert_eq!(discount_percent(30_000, 19_900), 33);
    }

    #[test]
    fn allocate_sums_to_total_and_remainder_goes_last() {
        let v = allocate(10_000, &[3_333, 3_333, 3_334]);
        assert_eq!(v.iter().sum::<i64>(), 10_000);
        let v = allocate(9_000, &[5_000, 5_000, 5_000]);
        assert_eq!(v, vec![3_000, 3_000, 3_000]);
        let v = allocate(10_000, &[1, 1, 1]);
        assert_eq!(v, vec![3_333, 3_333, 3_334]);
        assert_eq!(allocate(0, &[]), Vec::<i64>::new());
        assert_eq!(allocate(500, &[0, 0]), vec![0, 500]);
    }
}
