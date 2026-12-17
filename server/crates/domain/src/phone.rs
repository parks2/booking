//! 휴대폰 번호 — 저장은 암호문·해시·마스킹 세 가지로 나눈다(ADR-05). 이 모듈은 정규화와 마스킹만 한다.
use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("휴대폰 번호 형식이 아니에요")]
pub struct InvalidPhone;

/// 숫자만 남긴 국내 휴대폰 번호 (010으로 시작하는 11자리, 또는 011·016~019의 10~11자리)
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct Phone(String);

impl Phone {
    pub fn parse(input: &str) -> Result<Self, InvalidPhone> {
        let mut digits: String = input.chars().filter(|c| c.is_ascii_digit()).collect();
        if let Some(rest) = digits.strip_prefix("82") {
            if input.trim_start().starts_with('+') || digits.len() >= 12 {
                digits = format!("0{rest}");
            }
        }
        let ok = match digits.get(0..3) {
            Some("010") => digits.len() == 11,
            Some("011" | "016" | "017" | "018" | "019") => digits.len() == 10 || digits.len() == 11,
            _ => false,
        };
        if ok {
            Ok(Phone(digits))
        } else {
            Err(InvalidPhone)
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// 화면·로그 표시용: 010-****-5678
    pub fn masked(&self) -> String {
        let d = &self.0;
        format!("{}-****-{}", &d[..3], &d[d.len() - 4..])
    }
}

// 실수로 로그에 원문이 남지 않도록 Debug/Display 모두 마스킹한다.
impl fmt::Debug for Phone {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Phone({})", self.masked())
    }
}
impl fmt::Display for Phone {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.masked())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_common_forms() {
        for s in [
            "010-1234-5678",
            "01012345678",
            "010 1234 5678",
            "+82 10-1234-5678",
            "82-10-1234-5678",
        ] {
            assert_eq!(Phone::parse(s).unwrap().as_str(), "01012345678", "{s}");
        }
        assert_eq!(Phone::parse("011-123-4567").unwrap().as_str(), "0111234567");
    }

    #[test]
    fn rejects_non_mobile() {
        for s in ["02-123-4567", "010-123-456", "", "abc", "010123456789"] {
            assert!(Phone::parse(s).is_err(), "{s}");
        }
    }

    #[test]
    fn never_prints_raw() {
        let p = Phone::parse("01012345678").unwrap();
        assert_eq!(p.masked(), "010-****-5678");
        assert_eq!(format!("{p}"), "010-****-5678");
        assert!(!format!("{p:?}").contains("1234"));
    }
}
