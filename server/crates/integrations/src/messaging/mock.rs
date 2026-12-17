//! 개발·테스트용 발송기. 실제로 보내지 않고 기억만 한다. 로그에는 번호를 가린다.
use super::*;
use crate::{error::ErrorKind, IntegrationError};
use std::collections::{HashMap, VecDeque};
use std::sync::Mutex;

const PROVIDER: &str = "mock_sms";

#[derive(Debug, Clone)]
pub struct SentMessage {
    pub request_id: String,
    pub to: String,
    pub body: Body,
}

#[derive(Default)]
pub struct MockMessenger {
    prepared: Mutex<HashMap<String, Option<usize>>>,
    sent: Mutex<Vec<SentMessage>>,
    faults: Mutex<VecDeque<(ErrorKind, &'static str, bool)>>,
}

impl MockMessenger {
    pub fn new() -> Self {
        Self::default()
    }

    /// 다음 `send`에 장애. `processed`가 true면 보낸 뒤 응답만 잃는다
    pub fn push_fault(&self, kind: ErrorKind, code: &'static str, processed: bool) {
        self.faults
            .lock()
            .unwrap()
            .push_back((kind, code, processed));
    }

    pub fn sent(&self) -> Vec<SentMessage> {
        self.sent.lock().unwrap().clone()
    }

    pub fn last_to(&self, to: &str) -> Option<SentMessage> {
        self.sent
            .lock()
            .unwrap()
            .iter()
            .rev()
            .find(|m| m.to == to)
            .cloned()
    }
}

fn mask(to: &str) -> String {
    if to.len() >= 8 {
        format!("{}-****-{}", &to[..3], &to[to.len() - 4..])
    } else {
        "***".into()
    }
}

#[async_trait]
impl Messenger for MockMessenger {
    fn info(&self) -> AdapterInfo {
        AdapterInfo {
            provider: PROVIDER,
            api_version: "mock-1",
        }
    }

    async fn prepare(&self) -> Result<String> {
        let id = format!("mockreq_{}", uuid::Uuid::now_v7().simple());
        self.prepared.lock().unwrap().insert(id.clone(), None);
        Ok(id)
    }

    async fn send(&self, request_id: &str, msg: &OutboundMessage) -> Result<SendReceipt> {
        if let Some(Some(_)) = self.prepared.lock().unwrap().get(request_id) {
            // 같은 요청 ID는 한 번만 나간다
            return Ok(SendReceipt {
                provider_msg_id: Some(format!("{request_id}-0")),
                channel: msg.body.channel(),
            });
        }
        let fault = self.faults.lock().unwrap().pop_front();
        if let Some((kind, code, false)) = fault {
            return Err(IntegrationError::new(kind, PROVIDER, code, "mock fault"));
        }
        let idx = {
            let mut sent = self.sent.lock().unwrap();
            sent.push(SentMessage {
                request_id: request_id.into(),
                to: msg.to.clone(),
                body: msg.body.clone(),
            });
            sent.len() - 1
        };
        self.prepared
            .lock()
            .unwrap()
            .insert(request_id.into(), Some(idx));
        tracing::info!(to = %mask(&msg.to), channel = msg.body.channel(), "[mock] message accepted");
        if let Some((kind, code, true)) = fault {
            return Err(IntegrationError::new(
                kind,
                PROVIDER,
                code,
                "mock fault after send",
            ));
        }
        Ok(SendReceipt {
            provider_msg_id: Some(format!("{request_id}-0")),
            channel: msg.body.channel(),
        })
    }

    async fn lookup(&self, request_id: &str) -> Result<LookupResult> {
        Ok(match self.prepared.lock().unwrap().get(request_id) {
            Some(Some(_)) => LookupResult::Accepted {
                provider_msg_id: Some(format!("{request_id}-0")),
            },
            _ => LookupResult::NotSent,
        })
    }

    async fn upload_mms_image(&self, jpg: &[u8]) -> Result<String> {
        Ok(format!("mockimg_{}", jpg.len()))
    }
}
