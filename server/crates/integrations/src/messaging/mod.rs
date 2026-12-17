//! 문자·알림톡 발송. 1단계 구현: 솔라피, mock.
//!
//! 중복 발송 방지 (BR-28, R-10): `prepare`로 요청 ID를 먼저 받아 DB에 커밋한 뒤 `send`한다.
//! 재시도할 때는 `lookup`으로 그 요청이 이미 나갔는지 확인한다.
mod mock;
mod solapi;

pub use mock::{MockMessenger, SentMessage};
pub use solapi::Solapi;

use crate::{AdapterInfo, Result};
use async_trait::async_trait;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Button {
    pub name: String,
    pub url: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fallback {
    /// LMS 제목 (없으면 SMS)
    pub subject: Option<String>,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Body {
    Sms {
        text: String,
    },
    Lms {
        subject: String,
        text: String,
    },
    /// `image_id`는 [`Messenger::upload_mms_image`] 결과
    Mms {
        subject: String,
        text: String,
        image_id: String,
    },
    /// 알림톡. 도달 실패 시 `fallback`으로 문자 대체 (BR-25)
    Alimtalk {
        template_id: String,
        text: String,
        buttons: Vec<Button>,
        fallback: Option<Fallback>,
    },
}

impl Body {
    pub fn channel(&self) -> &'static str {
        match self {
            Body::Sms { .. } => "sms",
            Body::Lms { .. } => "lms",
            Body::Mms { .. } => "mms",
            Body::Alimtalk { .. } => "alimtalk",
        }
    }
}

#[derive(Debug, Clone)]
pub struct OutboundMessage {
    /// 숫자만 (01012345678)
    pub to: String,
    pub body: Body,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SendReceipt {
    pub provider_msg_id: Option<String>,
    /// 실제로 접수된 채널 (`notifications.channel_used`)
    pub channel: &'static str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LookupResult {
    /// 이 요청 ID로는 아무것도 나가지 않았다 → 보내도 된다
    NotSent,
    /// 접수됨(도달 결과는 웹훅·조회로 따로 온다) → 다시 보내면 안 된다
    Accepted {
        provider_msg_id: Option<String>,
    },
    Delivered,
    Failed {
        code: String,
    },
}

#[async_trait]
pub trait Messenger: Send + Sync {
    fn info(&self) -> AdapterInfo;
    /// 발송 전에 요청 ID를 만든다. 이 ID를 커밋한 뒤 `send`한다
    async fn prepare(&self) -> Result<String>;
    async fn send(&self, request_id: &str, msg: &OutboundMessage) -> Result<SendReceipt>;
    async fn lookup(&self, request_id: &str) -> Result<LookupResult>;
    /// MMS 이미지(JPG) 업로드 → 이미지 ID
    async fn upload_mms_image(&self, jpg: &[u8]) -> Result<String>;
}
