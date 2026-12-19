//! DB 접근과 업무 처리(프로세스). 도메인 규칙은 `domain`, 외부 업체 호출은 `integrations` trait로만 한다.
// sqlx 행 튜플·DB 헬퍼는 인자가 많아도 읽기 쉬워서 허용한다
#![allow(clippy::type_complexity, clippy::too_many_arguments)]
pub mod catalog;
pub mod crypto;
pub mod db;
pub mod env;
pub mod idempotency;
pub mod outbox;
pub mod process;

pub use process::Ctx;
