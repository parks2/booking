//! 환불 계좌용 은행 목록과 만료 후 환불 금액 (BR-42)

/// (금융결제원 코드, 이름). 화면 순서 그대로
pub const BANKS: &[(&str, &str)] = &[
    ("004", "KB국민은행"),
    ("088", "신한은행"),
    ("020", "우리은행"),
    ("081", "하나은행"),
    ("011", "NH농협은행"),
    ("003", "IBK기업은행"),
    ("090", "카카오뱅크"),
    ("092", "토스뱅크"),
    ("089", "케이뱅크"),
    ("023", "SC제일은행"),
    ("027", "한국씨티은행"),
    ("031", "iM뱅크(대구)"),
    ("032", "부산은행"),
    ("034", "광주은행"),
    ("035", "제주은행"),
    ("037", "전북은행"),
    ("039", "경남은행"),
    ("045", "새마을금고"),
    ("048", "신협"),
    ("007", "수협은행"),
    ("071", "우체국"),
    ("002", "KDB산업은행"),
    ("050", "저축은행"),
];

pub fn bank_name(code: &str) -> Option<&'static str> {
    BANKS.iter().find(|(c, _)| *c == code).map(|(_, n)| *n)
}

/// 계좌번호: 하이픈·띄어쓰기를 빼고 숫자 10~16자리
pub fn normalize_account(raw: &str) -> Option<String> {
    let digits: String = raw.chars().filter(|c| !matches!(c, '-' | ' ')).collect();
    (digits.len() >= 10 && digits.len() <= 16 && digits.chars().all(|c| c.is_ascii_digit()))
        .then_some(digits)
}

/// 끝 4자리만 보이게 (`******1234`)
pub fn mask_account(digits: &str) -> String {
    let n = digits.chars().count();
    digits
        .chars()
        .enumerate()
        .map(|(i, c)| if i + 4 < n { '*' } else { c })
        .collect()
}

/// 만료 후 환불 (BR-42 ⚖️): 결제 금액 5만원 이하 90%, 초과 95%. 원 미만 버림 → (비율 bps, 금액)
pub fn after_expiry_refund(paid: i64) -> (i32, i64) {
    let bps: i32 = if paid <= 50_000 { 9_000 } else { 9_500 };
    (bps, paid.max(0) * i64::from(bps) / 10_000)
}

/// 계좌 환불 중 승인자와 지급자를 나눠야 하는 금액 (BR-42, DB CHECK와 같음)
pub const DUAL_CONTROL_AMOUNT: i64 = 100_000;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rates_and_rounding() {
        assert_eq!(after_expiry_refund(50_000), (9_000, 45_000));
        assert_eq!(after_expiry_refund(50_001), (9_500, 47_500));
        assert_eq!(after_expiry_refund(14_500), (9_000, 13_050));
        assert_eq!(after_expiry_refund(12_345), (9_000, 11_110), "원 미만 버림");
    }

    #[test]
    fn accounts() {
        assert_eq!(
            normalize_account("110-123-456789").as_deref(),
            Some("110123456789")
        );
        assert_eq!(normalize_account("12345"), None);
        assert_eq!(normalize_account("1234567890a"), None);
        assert_eq!(mask_account("110123456789"), "********6789");
        assert_eq!(bank_name("090"), Some("카카오뱅크"));
        let mut codes: Vec<_> = BANKS.iter().map(|b| b.0).collect();
        codes.sort();
        codes.dedup();
        assert_eq!(codes.len(), BANKS.len());
    }
}
