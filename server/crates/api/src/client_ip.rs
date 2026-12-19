//! 요청한 사람의 IP (인증 문자 한도용).
//! 앞에 프록시·로드밸런서가 있으면 `TRUSTED_PROXY_HOPS`(믿는 프록시 수)만큼 `X-Forwarded-For`를 오른쪽에서 센다.
//! 0(기본)이면 헤더를 믿지 않고 연결한 주소를 쓴다 — 아무나 헤더를 넣어 한도를 피하지 못하게
use axum::extract::{ConnectInfo, FromRequestParts};
use axum::http::request::Parts;
use std::convert::Infallible;
use std::net::{IpAddr, SocketAddr};

#[derive(Debug, Clone, Copy)]
pub struct ClientIp(pub Option<IpAddr>);

/// `X-Forwarded-For: client, proxy1, proxy2` 에서 믿는 프록시 `hops`개 바로 앞(오른쪽에서 hops번째) 주소
pub fn from_forwarded(header: Option<&str>, hops: usize, peer: Option<IpAddr>) -> Option<IpAddr> {
    if hops == 0 {
        return peer;
    }
    let list: Vec<&str> = header?.split(',').map(str::trim).collect();
    list.len()
        .checked_sub(hops)
        .and_then(|i| list.get(i))
        .and_then(|s| s.parse().ok())
}

impl<S> FromRequestParts<S> for ClientIp
where
    S: Send + Sync,
    crate::AppState: axum::extract::FromRef<S>,
{
    type Rejection = Infallible;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let app = <crate::AppState as axum::extract::FromRef<S>>::from_ref(state);
        let peer = parts
            .extensions
            .get::<ConnectInfo<SocketAddr>>()
            .map(|c| c.0.ip());
        let xff = parts
            .headers
            .get("x-forwarded-for")
            .and_then(|v| v.to_str().ok());
        Ok(ClientIp(from_forwarded(xff, app.trusted_proxy_hops, peer)))
    }
}

#[cfg(test)]
mod tests {
    use super::from_forwarded;
    use std::net::IpAddr;

    #[test]
    fn forwarded_for_counts_trusted_hops_from_right() {
        let peer: Option<IpAddr> = Some("10.0.0.9".parse().unwrap());
        // 헤더를 믿지 않으면 연결 주소 (위조한 헤더 무시)
        assert_eq!(from_forwarded(Some("6.6.6.6"), 0, peer), peer);
        // 프록시 1개: 맨 오른쪽이 실제 클라이언트. 클라이언트가 앞에 넣은 가짜 값은 무시
        assert_eq!(
            from_forwarded(Some("6.6.6.6, 1.2.3.4"), 1, peer),
            Some("1.2.3.4".parse().unwrap())
        );
        assert_eq!(
            from_forwarded(Some("6.6.6.6, 1.2.3.4, 10.0.0.1"), 2, peer),
            Some("1.2.3.4".parse().unwrap())
        );
        assert_eq!(from_forwarded(None, 1, peer), None);
        assert_eq!(from_forwarded(Some("1.2.3.4"), 2, peer), None);
    }
}
