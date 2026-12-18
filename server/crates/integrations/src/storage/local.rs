//! 로컬 개발용 저장소: 폴더에 파일로 둔다. api가 `/files/{key}`로 내려보낸다
use super::*;
use std::path::PathBuf;

const PROVIDER: &str = "local";

pub struct LocalStore {
    root: PathBuf,
    base: String,
}

impl LocalStore {
    pub fn new(root: impl Into<PathBuf>, public_base: &str) -> Self {
        LocalStore {
            root: root.into(),
            base: public_base.to_string(),
        }
    }

    fn path(&self, key: &str) -> Result<PathBuf> {
        validate_key(PROVIDER, key)?;
        Ok(self.root.join(key))
    }
}

fn io_error(e: std::io::Error) -> IntegrationError {
    IntegrationError::retryable(PROVIDER, "IO", e.to_string())
}

#[async_trait]
impl ObjectStore for LocalStore {
    fn info(&self) -> AdapterInfo {
        AdapterInfo {
            provider: PROVIDER,
            api_version: "1",
        }
    }
    async fn put(&self, key: &str, bytes: Vec<u8>, _content_type: &str) -> Result<()> {
        let path = self.path(key)?;
        if let Some(dir) = path.parent() {
            tokio::fs::create_dir_all(dir).await.map_err(io_error)?;
        }
        // 다 쓴 뒤 이름을 바꿔 반쯤 쓴 파일이 보이지 않게
        let tmp = path.with_extension(format!("tmp{}", rand::random::<u32>()));
        tokio::fs::write(&tmp, bytes).await.map_err(io_error)?;
        tokio::fs::rename(&tmp, &path).await.map_err(io_error)
    }
    async fn get(&self, key: &str) -> Result<Option<Vec<u8>>> {
        match tokio::fs::read(self.path(key)?).await {
            Ok(b) => Ok(Some(b)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(io_error(e)),
        }
    }
    async fn delete(&self, key: &str) -> Result<()> {
        match tokio::fs::remove_file(self.path(key)?).await {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(io_error(e)),
            _ => Ok(()),
        }
    }
    fn public_url(&self, key: &str) -> String {
        join_url(&self.base, key)
    }
}
