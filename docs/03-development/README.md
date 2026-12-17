# ③ 개발

> 2026-12-17 착수. 스택(D10): 서버 **Rust**(axum 0.8, sqlx 0.8, utoipa 5) · DB **PostgreSQL 16** · 웹 **React**(Vite) · 앱 **React Native**(Expo SDK 58, Expo Router).
> 일정은 기획서 [§11 19주](../01-planning/02-service-plan.md#11-19주-개략-일정-d1-확정-개발자-4명-예약가맹점-어드민직접-계약-숙소-포함), 설계는 [docs/02-design](../02-design/README.md)을 따른다.

## 1. 저장소 구조

```
server/                      Cargo workspace
  crates/domain/             업무 규칙(BR)·상태 머신·금액 계산. I/O 없음, 단위 테스트
  crates/infra/              DB(sqlx)·외부 연동. outbox 적재/가져오기/펜싱
  crates/api/                axum 라우터 (bin: api). `api openapi`로 스펙 출력
  crates/worker/             outbox 소비자 + 스케줄러 (bin: worker)
  migrations/0001_init.sql   설계 schema.sql v1.3 그대로 (49 테이블)
  seeds/dev.sql              로컬 샘플 데이터 (실제 업체 아님)
client/                      pnpm workspace
  apps/shop/                 쇼핑몰 웹 (React + Vite)
  apps/mobile/               쇼핑몰 앱 (React Native + Expo Router)
  packages/api/              OpenAPI 타입 + 클라이언트 + react-query 훅 — 웹·앱 공용
  packages/tokens/           디자인 토큰 — 웹 CSS 변수·앱 StyleSheet 공용
docker-compose.yml           로컬 PostgreSQL
.github/workflows/ci.yml     서버·클라이언트 검사
```

**웹과 앱이 나누는 것**: API 타입·호출·캐시(훅), 금액·이미지 표시 규칙, 디자인 토큰, 하단 5탭 정의. **따로 만드는 것**: 화면 컴포넌트(웹은 DOM·CSS, 앱은 React Native 컴포넌트). 운영 어드민·가맹점 어드민은 웹만 만든다.

## 2. 로컬 실행

```bash
docker compose up -d                       # PostgreSQL (localhost:5432)
cd server && cp .env.example .env
cargo run -p api                           # 마이그레이션 적용 후 :8080
psql postgres://postgres:postgres@localhost:5432/booking_dev -f seeds/dev.sql
cd ../client && pnpm install
pnpm dev:shop                              # 웹 http://localhost:5173 (/api → :8080 프록시)
EXPO_PUBLIC_API_URL=http://<PC의 IP>:8080 pnpm dev:mobile   # 앱 (Expo Go 또는 에뮬레이터)
```

- Android 에뮬레이터는 `EXPO_PUBLIC_API_URL`이 없으면 `10.0.2.2:8080`, iOS 시뮬레이터는 `localhost:8080`을 쓴다.
- API를 바꾸면 `pnpm gen:api`로 `packages/api/spec/openapi.json`과 `src/schema.d.ts`를 다시 만든다. CI가 어긋남을 잡는다.
- Expo 버전 서버에 접근할 수 없는 환경에서는 `EXPO_OFFLINE=1`을 붙인다(패키지 버전은 Expo에 들어 있는 목록으로 맞춘다).

## 3. 검사 (CI와 같음)

| 대상 | 명령 |
|---|---|
| 서버 | `cargo fmt --all --check` · `cargo clippy --workspace --all-targets -- -D warnings` · `cargo test --workspace` (DB 테스트는 `DATABASE_URL` 필요, 테스트마다 새 DB를 만들어 마이그레이션 적용) |
| 스키마 | `migrations/0001_init.sql` 적용 후 [schema_checks.sql](../02-design/schema_checks.sql) 68개 시나리오 |
| 클라이언트 | `pnpm -r typecheck` · `pnpm -r test` · `pnpm build` · 앱 JS 번들(`expo export --platform android`) |

## 4. 작업 규칙

- **완료 기준**: 관련 BR 번호를 테스트 이름이나 주석에 남긴다 · 서버 테스트와 클라이언트 타입 검사 통과 · API가 바뀌면 스펙·타입 재생성 · 화면은 시안([design/mockups](../../design/mockups/README.md))과 비교한 스크린샷을 PR에 붙인다 · 웹과 앱 화면은 같은 PR 또는 바로 다음 PR에서 맞춘다.
- **DB**: 스키마 변경은 새 마이그레이션 파일(`0002_…sql`)로만 한다. 이미 적용한 파일은 고치지 않는다. 설계 문서 schema.sql도 같이 고친다.
- **쿼리**: 지금은 런타임 검사 쿼리(`sqlx::query_as`) + 실제 DB 통합 테스트로 검증한다. 쿼리가 늘어나는 S1부터 `sqlx prepare`(오프라인 컴파일 타임 검사, ADR-02)로 옮긴다.
- **개인정보**: 휴대폰 번호는 `domain::phone::Phone`으로만 다룬다(Debug·Display가 마스킹). 로그·outbox payload에 번호·쿠폰번호·토큰을 넣지 않는다(R-05).
- **비밀값**: `.env`, 키 파일은 커밋하지 않는다. 스테이징·운영 키는 시크릿 매니저(E2).

## 5. 진행 현황

### S0 — 개발 골격 (1~2주차) 🚧

| 항목 | 상태 | 메모 |
|---|---|---|
| Cargo workspace(domain·infra·api·worker), 설정·로그(JSON)·request id | ✅ | |
| 마이그레이션 0001 (schema v1.3), 개발 시드 | ✅ | schema_checks 68/68 |
| 도메인 규칙: 금액 배분(BR-08)·주문 모양(BR-01·02·09)·쿠폰 상태 머신·휴대폰 정규화/마스킹·outbox 정책 | ✅ | 단위 테스트 14개 |
| outbox 적재·가져오기(SKIP LOCKED)·완료 펜싱·재시도/dead·멈춘 작업 회수, worker 루프(advisory lock) | ✅ | DB 테스트 3개. 토픽 처리기는 S1부터 |
| 전시 API: `/home`, `/categories`, `/curations/{code}`, `/products`(필터·검색·커서), `/products/{id}`, problem+json, OpenAPI | ✅ | 통합 테스트 4개 |
| 공용 패키지: tokens, api(타입 생성·클라이언트·훅) | ✅ | |
| 쇼핑몰 웹: 5탭 골격, 홈, 상품 목록·검색, 쿠폰 상품 상세 | ✅ | 실제 API로 확인 |
| 쇼핑몰 앱: 5탭(Expo Router), 홈, 상품 목록·검색, 쿠폰 상품 상세 | ✅ | Android·iOS JS 번들, 웹 미리보기로 화면 확인. 실기기 확인은 아직 |
| CI (서버·스키마·클라이언트·스펙 일치) | ✅ | 첫 실행은 푸시 후 확인 |
| 인증·OTP(BR-10~12), 운영자 로그인+TOTP | ⬜ | D |
| 운영 어드민·가맹점 어드민 웹 골격 | ⬜ | D·C |
| 스테이징 배포 | ⬜ | 클라우드 결정(E2) 후 |

### 다음 구간 (기획서 §11과 같은 구간, 앱 작업 추가)

| 주차 | 서버 (A·B) | 웹·앱 (C, 앱은 웹과 같은 구간에) | 어드민·인프라 (D) |
|---|---|---|---|
| 3~5 | 주문 생성(BR-01~06·09, 멱등키), 토스 결제 승인·복구(BR-07), 원장 · 공급사 trait·mock, 검색·견적 | 주문서·받는 분 입력·결제 화면(웹·앱). 앱 결제는 토스 결제위젯 WebView + 앱 복귀 처리 | OTP·발송(알림톡/LMS·SMS 대체), 바코드 렌더러 `mms_render` |
| 6~8 | 쿠폰 발급·선물 outbox, 실제 벤더 · 예약 확정·실패 환불 | 숙소 검색·상세(웹·앱), 받는 분 쿠폰 페이지(웹 전용 `/g/*`) | 상품 등록·상세페이지·발송 설정·바코드 생성기 |
| 9~11 | 취소·연장·환불, 만료 통지 · ONDA·직접 계약 공급사 | 렌터카·항공 연결, 내 이용권, 취소(웹·앱) | 예약 관리, 가맹점 어드민 기반 |
| 12~14 | 직접 계약 이용권, B2B · 렌터카, 대사 | 가격 변동·확정 대기(웹·앱), 가맹점 어드민 화면 | 직접 계약 숙소 등록, 대리 예약 |
| 15~16 | 대리 예약 결제 링크·정산 · 가맹점 안내(SSE) | 안내 팝업·알림 설정, 앱 푸시 토큰 등록, 접근성 | B2B, 모니터링 |
| 17~19 | 통합·부하·보안 테스트, 출시 (4명 공동) | 앱 내부 테스트 배포(TestFlight·내부 트랙) | |

> 앱 스토어 출시: **O-18 (나) 확정** (2026-12-17) — 1단계(19주)는 웹 출시와 앱 내부 테스트 배포(TestFlight·Play 내부 트랙)까지, 스토어 출시는 1.5단계 첫 달. 그래서 19주 일정은 바뀌지 않는다. 앱 화면은 웹과 같은 구간에 만들되, 일정이 밀리면 앱 화면을 먼저 미룬다(웹 출시 우선).
