//! 테스트용 저장소 (메모리)
use super::*;
use std::collections::HashMap;
use std::sync::Mutex;

const PROVIDER: &str = "memory";

pub struct MemoryStore {
    base: String,
    objects: Mutex<HashMap<String, (Vec<u8>, String)>>,
}

impl MemoryStore {
    pub fn new(public_base: &str) -> Self {
        MemoryStore {
            base: public_base.to_string(),
            objects: Mutex::default(),
        }
    }

    /// 저장된 Content-Type (테스트 확인용)
    pub fn content_type(&self, key: &str) -> Option<String> {
        self.objects
            .lock()
            .unwrap()
            .get(key)
            .map(|(_, t)| t.clone())
    }

    pub fn keys(&self) -> Vec<String> {
        let mut k: Vec<String> = self.objects.lock().unwrap().keys().cloned().collect();
        k.sort();
        k
    }
}

impl Default for MemoryStore {
    fn default() -> Self {
        Self::new("http://localhost:8080/files")
    }
}

#[async_trait]
impl ObjectStore for MemoryStore {
    fn info(&self) -> AdapterInfo {
        AdapterInfo {
            provider: PROVIDER,
            api_version: "1",
        }
    }
    async fn put(&self, key: &str, bytes: Vec<u8>, content_type: &str) -> Result<()> {
        validate_key(PROVIDER, key)?;
        self.objects
            .lock()
            .unwrap()
            .insert(key.into(), (bytes, content_type.into()));
        Ok(())
    }
    async fn get(&self, key: &str) -> Result<Option<Vec<u8>>> {
        validate_key(PROVIDER, key)?;
        Ok(self
            .objects
            .lock()
            .unwrap()
            .get(key)
            .map(|(b, _)| b.clone()))
    }
    async fn delete(&self, key: &str) -> Result<()> {
        validate_key(PROVIDER, key)?;
        self.objects.lock().unwrap().remove(key);
        Ok(())
    }
    fn public_url(&self, key: &str) -> String {
        join_url(&self.base, key)
    }
}
