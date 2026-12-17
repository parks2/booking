//! 메시지 템플릿 `{변수}` 치환과 문자 길이 계산 (BR-25a)
use std::collections::HashMap;

/// `{name}`을 값으로 바꾼다. 없는 변수는 그대로 둔다(발송 전 검사에서 걸러짐)
pub fn render(body: &str, vars: &HashMap<&str, String>) -> String {
    let mut out = String::with_capacity(body.len());
    let mut rest = body;
    while let Some(start) = rest.find('{') {
        out.push_str(&rest[..start]);
        match rest[start..].find('}') {
            Some(end) => {
                let key = &rest[start + 1..start + end];
                match vars.get(key) {
                    Some(v) => out.push_str(v),
                    None => out.push_str(&rest[start..=start + end]),
                }
                rest = &rest[start + end + 1..];
            }
            None => {
                out.push_str(&rest[start..]);
                rest = "";
            }
        }
    }
    out.push_str(rest);
    out
}

/// 남은 `{변수}`가 있으면 그 이름
pub fn missing_var(rendered: &str) -> Option<String> {
    let s = rendered.find('{')?;
    let e = rendered[s..].find('}')?;
    let name = &rendered[s + 1..s + e];
    (!name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))
        .then(|| name.to_string())
}

/// 문자 바이트 수 (통신사 기준 EUC-KR: 한글 2바이트, ASCII 1바이트)
pub fn sms_bytes(s: &str) -> usize {
    s.chars().map(|c| if c.is_ascii() { 1 } else { 2 }).sum()
}

pub const SMS_MAX_BYTES: usize = 90;

/// BR-25a: 90바이트를 넘으면 `{short_name}`부터 줄인다
pub fn fit_sms(template: &str, vars: &HashMap<&str, String>, shrink_key: &str) -> String {
    let mut v = vars.clone();
    let mut text = render(template, &v);
    while sms_bytes(&text) > SMS_MAX_BYTES {
        let Some(name) = v.get(shrink_key).cloned() else {
            break;
        };
        let mut chars: Vec<char> = name.trim_end_matches('…').chars().collect();
        if chars.len() <= 2 {
            break;
        }
        chars.pop();
        v.insert(shrink_key, chars.into_iter().collect::<String>() + "…");
        text = render(template, &v);
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vars(p: &[(&'static str, &str)]) -> HashMap<&'static str, String> {
        p.iter().map(|(k, v)| (*k, v.to_string())).collect()
    }

    #[test]
    fn renders_and_reports_missing() {
        let v = vars(&[("name", "민지"), ("code", "1234")]);
        assert_eq!(render("{name}님 {code} {x}", &v), "민지님 1234 {x}");
        assert_eq!(missing_var("민지님 1234 {x}"), Some("x".into()));
        assert_eq!(missing_var("가격 {} 없음"), None);
        assert_eq!(render("끝{", &v), "끝{");
    }

    #[test]
    fn sms_fits_90_bytes_and_keeps_code() {
        let v = vars(&[
            (
                "short_name",
                "아주아주아주아주 긴 제휴 상품 이름이 들어간 서핑 입문 강습 이용권 2인",
            ),
            ("code", "123456789012"),
            ("until", "03.16"),
        ]);
        let t = fit_sms("[여기선물] {short_name} {code} ~{until}", &v, "short_name");
        assert!(sms_bytes(&t) <= 90, "{t} = {}", sms_bytes(&t));
        assert!(t.contains("123456789012"), "쿠폰번호는 항상 남는다");
        assert!(t.contains('…'));
    }
}
