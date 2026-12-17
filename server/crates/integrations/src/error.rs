use std::fmt;

/// 호출한 쪽이 다음 행동을 정하는 기준
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorKind {
    /// 요청이 처리되지 않은 것이 확실함 (연결 실패, 429 등) → 그대로 재시도해도 된다
    Retryable,
    /// 다시 해도 같은 결과 (잘못된 번호, 잔액 부족, 거절 등) → 재시도하지 않는다
    Permanent,
    /// 처리됐는지 모름 (응답 타임아웃, 5xx) → 조회 API로 확인한 뒤 결정한다
    Unknown,
}

#[derive(Debug, Clone, thiserror::Error)]
pub struct IntegrationError {
    pub kind: ErrorKind,
    pub provider: &'static str,
    /// 업체 오류 코드 (없으면 HTTP 상태 등)
    pub code: String,
    pub message: String,
}

impl fmt::Display for IntegrationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "[{} {:?}] {}: {}",
            self.provider, self.kind, self.code, self.message
        )
    }
}

impl IntegrationError {
    pub fn new(
        kind: ErrorKind,
        provider: &'static str,
        code: impl Into<String>,
        message: impl Into<String>,
    ) -> Self {
        IntegrationError {
            kind,
            provider,
            code: code.into(),
            message: message.into(),
        }
    }
    pub fn permanent(
        provider: &'static str,
        code: impl Into<String>,
        message: impl Into<String>,
    ) -> Self {
        Self::new(ErrorKind::Permanent, provider, code, message)
    }
    pub fn retryable(
        provider: &'static str,
        code: impl Into<String>,
        message: impl Into<String>,
    ) -> Self {
        Self::new(ErrorKind::Retryable, provider, code, message)
    }
    pub fn unknown(
        provider: &'static str,
        code: impl Into<String>,
        message: impl Into<String>,
    ) -> Self {
        Self::new(ErrorKind::Unknown, provider, code, message)
    }
    pub fn is_permanent(&self) -> bool {
        self.kind == ErrorKind::Permanent
    }
}

pub type Result<T> = std::result::Result<T, IntegrationError>;
