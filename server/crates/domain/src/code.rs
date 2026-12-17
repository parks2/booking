//! 번호 생성: 직접 계약 쿠폰번호(BR-23), 인증번호(BR-10), 주문번호
use chrono::{DateTime, Utc};
use rand::{Rng, RngCore};

/// Luhn 체크디지트 (오른쪽부터 짝수 자리를 두 배)
pub fn luhn_digit(digits: &str) -> u8 {
    let sum: u32 = digits
        .bytes()
        .rev()
        .enumerate()
        .map(|(i, b)| {
            let d = (b - b'0') as u32;
            if i % 2 == 0 {
                let x = d * 2;
                if x > 9 {
                    x - 9
                } else {
                    x
                }
            } else {
                d
            }
        })
        .sum();
    ((10 - (sum % 10)) % 10) as u8
}

pub fn luhn_valid(code: &str) -> bool {
    code.len() >= 2
        && code.bytes().all(|b| b.is_ascii_digit())
        && luhn_digit(&code[..code.len() - 1]) == code.as_bytes()[code.len() - 1] - b'0'
}

/// BR-23: 11자리 난수 + Luhn 1자리 = 12자리. 첫 자리는 0이 아니다(앞자리 0이 잘리는 시스템 대비)
pub fn direct_coupon_code(rng: &mut impl RngCore) -> String {
    let mut s = String::with_capacity(12);
    s.push(char::from(b'1' + rng.gen_range(0..9u8)));
    for _ in 0..10 {
        s.push(char::from(b'0' + rng.gen_range(0..10u8)));
    }
    let check = luhn_digit(&s);
    s.push(char::from(b'0' + check));
    s
}

/// BR-10: 6자리 숫자
pub fn otp_code(rng: &mut impl RngCore) -> String {
    format!("{:06}", rng.gen_range(0..1_000_000u32))
}

/// 주문번호 O + KST yymmdd + 4자리 숫자 + 2글자 (예: O2612151234AB). 혼동되는 I·O는 쓰지 않는다
pub fn order_no(now: DateTime<Utc>, rng: &mut impl RngCore) -> String {
    const LETTERS: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ";
    let day = crate::time::to_kst(now).format("%y%m%d");
    let n: u32 = rng.gen_range(0..10_000);
    let a = LETTERS[rng.gen_range(0..LETTERS.len())] as char;
    let b = LETTERS[rng.gen_range(0..LETTERS.len())] as char;
    format!("O{day}{n:04}{a}{b}")
}

/// 화면 표시: 1234-5678-9012
pub fn format_coupon_code(code: &str) -> String {
    code.as_bytes()
        .chunks(4)
        .map(|c| std::str::from_utf8(c).unwrap())
        .collect::<Vec<_>>()
        .join("-")
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::{rngs::StdRng, SeedableRng};

    #[test]
    fn luhn_known_values() {
        assert_eq!(luhn_digit("7992739871"), 3); // 위키 예제 79927398713
        assert!(luhn_valid("79927398713"));
        assert!(!luhn_valid("79927398710"));
    }

    #[test]
    fn direct_codes_are_12_digits_and_valid() {
        let mut rng = StdRng::seed_from_u64(7);
        for _ in 0..1000 {
            let c = direct_coupon_code(&mut rng);
            assert_eq!(c.len(), 12);
            assert!(luhn_valid(&c), "{c}");
            assert_ne!(c.as_bytes()[0], b'0');
        }
    }

    #[test]
    fn otp_and_order_no() {
        let mut rng = StdRng::seed_from_u64(1);
        let o = otp_code(&mut rng);
        assert_eq!(o.len(), 6);
        let now = chrono::DateTime::parse_from_rfc3339("2026-12-15T16:30:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let no = order_no(now, &mut rng);
        assert!(no.starts_with("O261216"), "KST 날짜를 쓴다: {no}");
        assert_eq!(no.len(), 13);
        assert_eq!(format_coupon_code("123456789012"), "1234-5678-9012");
    }
}
