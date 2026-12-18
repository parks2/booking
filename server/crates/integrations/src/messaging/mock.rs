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
    /// 도달 결과 (request_id → 결과). 없으면 접수 상태
    results: Mutex<HashMap<String, LookupResult>>,
    /// 업로드된 MMS 이미지 (이미지 ID, JPG)
    images: Mutex<Vec<(String, Vec<u8>)>>,
    /// 다음 `upload_mms_image`에 장애
    upload_faults: Mutex<VecDeque<(ErrorKind, &'static str)>>,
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

    /// 보낸 메시지 모두 도달 처리 (통신사 도달 결과 흉내)
    pub fn deliver_all(&self) {
        let ids: Vec<String> = self
            .sent
            .lock()
            .unwrap()
            .iter()
            .map(|m| m.request_id.clone())
            .collect();
        let mut r = self.results.lock().unwrap();
        for id in ids {
            r.entry(id).or_insert(LookupResult::Delivered);
        }
    }

    /// 특정 번호로 보낸 마지막 메시지의 도달 결과를 정한다
    pub fn set_result_for(&self, to: &str, result: LookupResult) {
        if let Some(m) = self.last_to(to) {
            self.results.lock().unwrap().insert(m.request_id, result);
        }
    }

    /// 다음 MMS 이미지 업로드에 장애
    pub fn push_upload_fault(&self, kind: ErrorKind, code: &'static str) {
        self.upload_faults.lock().unwrap().push_back((kind, code));
    }

    /// 업로드된 MMS 이미지 JPG
    pub fn image(&self, image_id: &str) -> Option<Vec<u8>> {
        self.images
            .lock()
            .unwrap()
            .iter()
            .find(|(id, _)| id == image_id)
            .map(|(_, jpg)| jpg.clone())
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
        // mock은 실제로 보내지 않는다. 로컬에서 인증번호를 볼 수 있게 짧은 문자만 본문을 남긴다
        let preview = match &msg.body {
            Body::Sms { text } => text.as_str(),
            _ => "",
        };
        tracing::info!(to = %mask(&msg.to), channel = msg.body.channel(), text = preview, "[mock] message accepted");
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
        if let Some(r) = self.results.lock().unwrap().get(request_id) {
            return Ok(r.clone());
        }
        Ok(match self.prepared.lock().unwrap().get(request_id) {
            Some(Some(_)) => LookupResult::Accepted {
                provider_msg_id: Some(format!("{request_id}-0")),
            },
            _ => LookupResult::NotSent,
        })
    }

    async fn upload_mms_image(&self, jpg: &[u8]) -> Result<String> {
        if let Some((kind, code)) = self.upload_faults.lock().unwrap().pop_front() {
            return Err(IntegrationError::new(
                kind,
                PROVIDER,
                code,
                "모의 업로드 장애",
            ));
        }
        let id = {
            let mut images = self.images.lock().unwrap();
            let id = format!("mockimg_{}_{}", images.len() + 1, jpg.len());
            images.push((id.clone(), jpg.to_vec()));
            id
        };
        // 로컬에서 합성 결과를 눈으로 보려면 MOCK_MMS_DIR 에 저장한다 (운영 발송기는 저장하지 않는다, BR-25e)
        if let Ok(dir) = std::env::var("MOCK_MMS_DIR") {
            let path = std::path::Path::new(&dir).join(format!("{id}.jpg"));
            match std::fs::create_dir_all(&dir).and_then(|_| std::fs::write(&path, jpg)) {
                Ok(()) => tracing::info!(path = %path.display(), "[mock] MMS 이미지 저장"),
                Err(e) => tracing::warn!(error = %e, "[mock] MMS 이미지 저장 실패"),
            }
        }
        Ok(id)
    }
}
