# 조사 04. 기술 아키텍처 (Rust / React / PostgreSQL)

> 기준일 2026-12-15 · 버전은 이날 crates.io와 npm registry에서 조회한 값. 상세 설계는 ② 설계 단계에서 확정한다.

## 1. 서버(Rust) 추천 스택

| 영역 | 선택 | 버전 | 이유 / 대안 |
|---|---|---|---|
| 웹 | **axum** + tower-http | 0.8.9 / 0.7.1 | 사실상 표준, Tower 미들웨어 생태계 (대안: actix-web 4.23) |
| 런타임 | tokio | 1.54.2 | |
| DB | **sqlx** | 0.9.1 | 컴파일 타임 SQL 검사, Postgres 기능 그대로 사용 (대안: SeaORM 2.0, diesel 2.4) |
| 마이그레이션 | sqlx migrate | 0.9.1 | `#[sqlx::test]` 연동 |
| 인증 | jsonwebtoken, argon2 | 12.0 / 0.6 | 짧은 JWT + 회전형 리프레시 토큰 |
| 검증 | garde | 0.23 | |
| 설정 | config, secrecy | 0.15 / 0.10 | |
| 관측성 | tracing, opentelemetry-otlp | 0.1 / 0.33 | |
| OpenAPI | **utoipa** + utoipa-axum | 6.0 / 0.3 | 스펙에서 TS 클라이언트 생성 |
| 작업 큐 | **Postgres 테이블 큐 직접 구현** | — | outbox와 같은 트랜잭션에서 처리 (대안: apalis 1.4) |
| 기타 | reqwest, uuid(v7), time, thiserror | | |

## 2. 클라이언트(React) 추천 스택

| 영역 | 선택 | 버전 |
|---|---|---|
| 빌드 | Vite + TypeScript | 8.4 / 7.0 (호환 문제가 생기면 5.x로 고정) |
| UI | React | 19.3 |
| 라우팅 | **TanStack Router** (검색 파라미터 타입 안전, 예약 필터에 적합) | 1.171 |
| 서버 상태 | TanStack Query | 5.108 |
| 폼 | react-hook-form + zod | 7.93 / 4.6 |
| 스타일 | Tailwind CSS + Radix(shadcn/ui) | 4.3 |
| API 클라이언트 | orval (React Query 훅 자동 생성) | 8.53 |
| 결제 SDK | @tosspayments/tosspayments-sdk 또는 @portone/browser-sdk | 2.11 / 0.2 |
| 테스트 | vitest, msw, Playwright | |

## 3. 결제 연동

- **Rust용 공식 SDK는 없다.** 두 회사 모두 REST가 단순하므로 reqwest로 얇은 클라이언트를 직접 만든다.
- **토스페이먼츠 흐름**
  1. 서버에 주문을 먼저 저장한다(orderId, amount).
  2. 결제창에서 결제한다.
  3. successUrl로 paymentKey, orderId, amount가 돌아온다.
  4. 서버가 **DB의 금액과 돌아온 금액을 대조**한 뒤 `/v1/payments/confirm`을 호출해 승인한다.
  - `Idempotency-Key` 헤더를 지원한다(15일 유효).
  - 부분취소는 cancelAmount로 한다.
- **포트원 V2 흐름**: 결제 요청 → 서버에서 `GET /payments/{id}`로 다시 조회해 검증. 웹훅은 Standard Webhooks 서명으로 검증한다.
- **공통 원칙**: 웹훅 내용은 그대로 믿지 말고 **조회 API로 재확인**한다. 중복 수신은 `pg_tx_id UNIQUE`로 막는다.
- 원문에서 다시 확인할 것: 토스 승인 유효시간과 취소 엔드포인트, 포트원 부분취소 필드명.

## 4. 핵심 도메인 패턴

- **금액**: 원 단위 `BIGINT`(i64)에 `CHECK (amount >= 0)`. 부동소수는 쓰지 않는다.
- **쿠폰 재고**: 조건부 UPDATE 한 번으로 처리한다(`... WHERE stock >= $1`). 쿠폰번호가 미리 정해진 PIN 풀이라면 `FOR UPDATE SKIP LOCKED`로 꺼낸다.
- **쿠폰번호**: CSPRNG로 생성하고 체크디지트를 붙인다. UNIQUE 제약을 걸고 충돌하면 다시 만든다. 평문 대신 HMAC 해시로 저장하는 방안을 검토한다.
- **트랜잭셔널 아웃박스**
  - 결제 확정, 쿠폰 발급, outbox INSERT를 한 트랜잭션으로 커밋한다.
  - worker가 `FOR UPDATE SKIP LOCKED`로 outbox를 가져가 발송하고, 실패하면 지수 백오프로 재시도한다.
- **Idempotency-Key**: `idempotency_keys` 테이블에 `ON CONFLICT DO NOTHING`으로 선점한다. 같은 키로 다시 요청하면 저장된 응답을 재생한다.
- **예약 중복 방지**: `btree_gist` 확장을 쓰고 `EXCLUDE USING gist (room_id WITH =, daterange(...) WITH &&)`로 기간 겹침을 막는다. 렌터카와 대실은 `tstzrange`를 쓴다.
- **다중 공급사 사가**
  - `saga_steps` 테이블과 오케스트레이터(worker)로 진행한다.
  - 순서: 항공 홀드 → 숙박 → 렌터카 → 결제 승인 → 발권.
  - 실패하면 역순으로 보상한다.

## 5. 프로젝트 구조

```
repo/
  server/              # Cargo workspace
    crates/domain      # 엔터티·상태머신·금액 타입 (I/O 없음)
    crates/infra       # sqlx 리포지토리, PG/SMS/공급사 클라이언트
    crates/api         # axum 라우터, utoipa, 인증
    crates/worker      # outbox·saga 소비자
    migrations/
  web/                 # Vite + React, src/api/generated (orval)
  docker-compose.yml   # postgres, otel-collector
  .github/workflows/ci.yml
```

```mermaid
flowchart LR
  B[React SPA 모바일 웹] -->|REST/JSON| API[axum api]
  B -->|결제창| PG[토스페이먼츠 / 포트원]
  API -->|confirm·조회·취소| PG
  PG -->|webhook| API
  API --> DB[(PostgreSQL)]
  W[worker: outbox·saga] --> DB
  W --> SMS[문자 발송사]
  W --> SUP[숙박·렌터카·항공 공급사]
```

- **CI**: fmt, clippy, `sqlx migrate`, `cargo test`, `sqlx prepare --check`, OpenAPI → orval diff 검사, 웹 tsc·vitest·Playwright.
- **테스트**: `#[sqlx::test]`로 테스트마다 격리된 DB를 쓴다. 동시성은 `tokio::spawn` N개로 경합을 일으켜 검증한다. 외부 API는 wiremock으로 대체한다.

## 출처

- crates.io / registry.npmjs.org (2026-12-15 조회)
- https://encore.dev/articles/axum-vs-actix-web
- https://docs.tosspayments.com/en/api-guide
- https://www.tosspayments.com/blog/articles/54253
- https://developers.portone.io/opi/ko/integration/cancel/v2/readme
- https://developers.portone.io/docs/en/result/webhook
- https://jsr.io/@portone/server-sdk@0.20.4
- https://crates.io/crates/tosspayments-rs
