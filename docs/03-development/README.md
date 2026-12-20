# ③ 개발

> 2026-12-17 착수. 스택(D10): 서버 **Rust**(axum 0.8, sqlx 0.8, utoipa 5) · DB **PostgreSQL 16** · 웹 **React**(Vite) · 앱 **React Native**(Expo SDK 58, Expo Router).
> 일정은 기획서 [§11 19주](../01-planning/02-service-plan.md#11-19주-개략-일정-d1-확정-개발자-4명-예약가맹점-어드민직접-계약-숙소-포함), 설계는 [docs/02-design](../02-design/README.md)을 따른다.

## 1. 저장소 구조

```
server/                      Cargo workspace
  crates/domain/             업무 규칙(BR)·상태 머신·금액 계산. I/O 없음, 단위 테스트
  crates/integrations/       외부 연동 어댑터 (결제·문자·쿠폰 벤더·예약 공급사·객체 저장소). trait + mock + 실제 구현 + 계약 테스트
  crates/mms_render/         바코드 MMS 이미지 합성 (F-812). I/O 없음, Noto Sans KR 한글 서브셋 내장(OFL)
  crates/infra/              DB(sqlx)·업무 처리(process)·암호화·멱등키·outbox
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
pnpm dev:admin                             # 운영 어드민 http://localhost:5174
pnpm dev:partner                           # 가맹점 어드민 http://localhost:5175 (계정은 운영 어드민 가맹점 화면에서 발급)
```

- 첫 운영자: `cargo run -p api -- admin create <이메일> super` (역할: super·ops·cs·finance·viewer). 임시 비밀번호와 TOTP 비밀값·`otpauth://` 주소가 한 번만 나온다. 인증 앱에 등록해 로그인한다. 출력은 저장소에 남기지 않는다.

- 상품 사진 올리기: `cargo run -p api -- media upload <상품 ID> main <파일>` (MMS 합성용은 `mms`). 로컬 저장소는 `server/var/storage`, 주소는 상대 주소 `/files/…` — 웹은 Vite 프록시, 앱은 `EXPO_PUBLIC_API_URL`을 앞에 붙여 읽는다.
- Android 에뮬레이터는 `EXPO_PUBLIC_API_URL`이 없으면 `10.0.2.2:8080`, iOS 시뮬레이터는 `localhost:8080`을 쓴다.
- API를 바꾸면 `pnpm gen:api`로 `packages/api/spec/openapi.json`과 `src/schema.d.ts`를 다시 만든다. CI가 어긋남을 잡는다.
- Expo 버전 서버에 접근할 수 없는 환경에서는 `EXPO_OFFLINE=1`을 붙인다(패키지 버전은 Expo에 들어 있는 목록으로 맞춘다).

## 3. 검사 (CI와 같음)

| 대상 | 명령 |
|---|---|
| 서버 | `cargo fmt --all --check` · `cargo clippy --workspace --all-targets -- -D warnings` · `cargo test --workspace` (DB 테스트는 `DATABASE_URL` 필요, 테스트마다 새 DB를 만들어 마이그레이션 적용) |
| 스키마 | `migrations/0001_init.sql` 적용 후 [schema_checks.sql](../02-design/schema_checks.sql) 68개 시나리오 |
| 클라이언트 | `pnpm -r typecheck` · `pnpm -r test` · `pnpm build` · 앱 JS 번들(`expo export --platform android`) |

## 4. 외부 연동 호환 규칙

외부 업체는 업체가 바뀌거나 API 버전이 올라가도 업무 코드를 고치지 않도록 `integrations` 크레이트의 trait 뒤에만 둔다.

| 영역 | trait | 구현 | 고르는 방법 |
|---|---|---|---|
| 결제 | `PaymentGateway` (confirm·find_by_order·cancel) | `MockPayments`, `TossPayments`(v1) | `PAYMENT_PROVIDER=mock\|toss` |
| 문자·알림톡 | `Messenger` (prepare→send, lookup, upload_mms_image) | `MockMessenger`, `Solapi`(groups API) | `MESSAGING_PROVIDER=mock\|solapi` |
| 객체 저장소 | `ObjectStore` (put·get·delete 멱등, public_url) | `MemoryStore`, `LocalStore`(폴더 + api `/files`), `S3Store`(SigV4 — AWS S3·NCP Object Storage·R2·MinIO) | `STORAGE_PROVIDER=local\|s3\|memory` |
| 예금주 확인 | `AccountVerifier` (verify_holder) | `MockAccountVerifier`, `ManualAccountVerifier`(업체 계약 전: 운영자가 직접 확인해 기록) | `ACCOUNT_VERIFY_PROVIDER=mock\|manual` |
| 쿠폰 벤더 | `CouponVendor` (issue·find·cancel·extend) | `MockVendor` (실제 벤더는 계약 후) | 상품의 벤더 코드로 등록 |
| 예약 공급사 | `BookingSupplier` (search·quote·book·find_by_ref·cancel·parse_webhook, capabilities) | `MockSupplier` (ONDA·렌터카는 계약 후) | 공급사 코드로 등록 |

- **오류는 3가지로만 올린다**: `Retryable`(다시 해도 됨) · `Permanent`(다시 해도 안 됨 → 바로 dead, 보상 처리) · `Unknown`(처리됐는지 모름 → **조회 후** 재시도). HTTP 매핑: 연결 실패·429 → Retryable, 5xx·408·응답 끊김 → Unknown, 나머지 4xx → Permanent.
- **상태를 바꾸는 호출은 모두 멱등키**를 보낸다 (결제 Idempotency-Key, 벤더 tr_id `C{쿠폰ID}`(BR-21), 문자 request id(BR-28) 먼저 저장 후 전송).
- 업체 응답은 어댑터 안에서 공통 타입으로 바꾼다. 업체 원문 필드는 업무 코드로 새지 않는다. 어댑터는 `AdapterInfo{provider, api_version}`을 남긴다.
- 새 어댑터는 `integrations::contract`의 계약 테스트를 통과해야 한다(mock과 실제 어댑터가 같은 테스트를 통과. 실제 어댑터는 wiremock으로).

## 5. 작업 규칙

- **완료 기준**: 관련 BR 번호를 테스트 이름이나 주석에 남긴다 · 서버 테스트와 클라이언트 타입 검사 통과 · API가 바뀌면 스펙·타입 재생성 · 화면은 시안([design/mockups](../../design/mockups/README.md))과 비교한 스크린샷을 PR에 붙인다 · 웹과 앱 화면은 같은 PR 또는 바로 다음 PR에서 맞춘다.
- **DB**: 스키마 변경은 새 마이그레이션 파일(`0002_…sql`)로만 한다. 이미 적용한 파일은 고치지 않는다. 설계 문서 schema.sql도 같이 고친다.
- **쿼리**: 지금은 런타임 검사 쿼리(`sqlx::query_as`) + 실제 DB 통합 테스트로 검증한다. 쿼리가 늘어나는 S1부터 `sqlx prepare`(오프라인 컴파일 타임 검사, ADR-02)로 옮긴다.
- **개인정보**: 휴대폰 번호는 `domain::phone::Phone`으로만 다룬다(Debug·Display가 마스킹). 로그·outbox payload에 번호·쿠폰번호·토큰을 넣지 않는다(R-05).
- **비밀값**: `.env`, 키 파일은 커밋하지 않는다. 스테이징·운영 키는 시크릿 매니저(E2).

## 6. 진행 현황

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
| 인증·OTP(BR-10~12) | ✅ | S1에서 앞당김. 운영자 로그인+TOTP는 ⬜ |
| 운영 어드민·가맹점 어드민 웹 골격 | 🚧 | 운영 어드민 `apps/admin` 1차 완료(아래 S2). 가맹점 어드민은 아직 |
| 스테이징 배포 | ⬜ | 클라우드 결정(E2) 후 |

### S1 — 쿠폰 구매 흐름 서버 (3~5주차 앞부분) 🚧

| 항목 | 상태 | 메모 |
|---|---|---|
| 외부 연동 크레이트: 결제(토스)·문자(솔라피)·쿠폰 벤더·예약 공급사 trait, mock, 계약 테스트 | ✅ | 토스·솔라피는 wiremock으로 검증. 실제 키 연동은 스테이징에서 |
| 개인정보 암호화(AES-GCM, 키 ID 접두)·해시·링크 토큰(BR-24) | ✅ | |
| OTP 발송·확인 (재발송 60초, 하루 10회, 5회 실패, 1회용) | ✅ | |
| 주문 생성(BR-01~06·09): 약관 동의, 판매 상태, 비회원 한도, 직접 계약 재고 차감, 주문번호 | ✅ | |
| 멱등키(BR-05): 같은 키 재요청은 같은 응답, 다른 본문은 422 | ✅ | |
| 결제 승인·확인 중 복구(BR-07), 결제+쿠폰+원장+outbox 한 트랜잭션(BR-20), 결제 기한 만료 | ✅ | worker가 1분마다 복구·만료 |
| 쿠폰 발급: 벤더(tr_id BR-21)·직접 코드(Luhn 12자리 BR-23), 실패 시 자동 환불 | ✅ | 원장 합계 0 확인 |
| 문자 발송: 채널별 문구(BR-25·25a, SMS 90바이트 맞춤), 응답 유실 시 조회 후 재발송(BR-28) | ✅ | |
| API: `/auth/otp`, `/auth/otp/verify`, `/terms/current`, `/orders`, `/orders/{orderNo}`, `/payments/toss/confirm` | ✅ | 통합 테스트 |
| MMS 바코드 렌더러 `mms_render` | ✅ | 아래 「바코드 렌더러」 |
| 7일 청약철회(BR-40): 벤더 취소 성공 → PG 부분취소, "이미 사용됨"이면 거절·쿠폰 used, 3영업일 기한 기록 | ✅ | 공휴일 달력은 아직 없음(주말만 제외) ⚖️ |
| 받는 분 쿠폰 페이지 `/g/{token}`(링크 재발급 410), 연장(BR-41, 벤더 성공 후 반영·5년 상한) | ✅ | 직원 PIN 사용은 이후 |
| 만료 배치(BR-51), 도달 결과 조회 동기화(청약철회 기산일 R-22) | ✅ | worker 1분 주기 |
| outbox 토픽 7개 처리기 모두 연결 (coupon.issue · notification.send · payment.cancel · vendor.cancel · vendor.extend · booking.create · supplier.cancel) | ✅ | |
| MMS 바코드 렌더러 `mms_render` | ✅ | 아래 「바코드 렌더러」 |
| 만료 후 환불(BR-42): 미리보기(≤5만원 90%·>5만원 95%, 원 미만 버림) → 구매자 번호 OTP → 계좌·수집 동의로 신청(신청 때 벤더 상태 조회) → 예금주 확인 → 승인(벤더 재조회) → 이체 후 지급 완료(10만원↑ 승인자≠지급자) → 원장 `bank_refund`·주문·쿠폰 `refunded`, 계좌 원문 파기 | ✅ | 예금주 조회는 `integrations::bank::AccountVerifier` trait + mock(`ACCOUNT_VERIFY_PROVIDER=mock`, 끝자리 0000 불일치·9999 없는 계좌·5555 장애). 실제 업체는 계약 후 어댑터만 추가. 비율·지급 기한은 ⚖️ 확인 |
| 로컬 mock PG(`from_env`)는 다른 프로세스가 승인한 결제의 취소도 받아 준다 (api·worker 분리 실행용, 테스트는 엄격 모드) | ✅ | |
| 만료 통지(BR-50): 30·7·1일 전 받는 분(쿠폰 단위, 쿠폰 링크) M-04~06·선물 구매자(주문 단위, 미사용 장수) M-04-b~06-b, 범위 조회로 마지막 밀린 회차 따라잡기, 본인에게 선물한 주문은 구매자 통지 `skipped_duplicate`, 도달 결과 연결·실패 재발송(최대 3번), 08~21시 창(`not_before`) | ✅ | worker 10:00·15:00 KST. 어드민 「만료 통지」에서 전체·대상·회차 켜기/끄기, 지금 실행, 최근 7일 실적 (`app_settings`, 마이그레이션 0005). 통지 시점은 ⚖️ 확인 |
| 탈퇴·양수인 환불(BR-43) | ⬜ | 선물 받은 분 신청은 지금 403 `FEATURE_DISABLED` |
| 솔라피 도달 웹훅·토스 웹훅 수신 | ⬜ | 지금은 조회 동기화·결제 복구 스케줄로 대신. 스테이징에서 원문 형식 확인 후 |
| 주문서·결제 화면 (웹·앱) | ⬜ | C — 다음 작업 |

### S2 — 예약 서버 (07-booking.md, 08-partner-admin.md) 🚧

| 항목 | 상태 | 메모 |
|---|---|---|
| 숙소·렌터카 검색(공급사별 5분 캐시, 한 공급사 장애는 결과에서만 빠짐), 직접 계약 숙소 섞어 보이기(BR-80·81·100) | ✅ | `/stays`(숙소별 묶음), `/cars` |
| 견적(BR-82): 15분 유효, 취소 규정 스냅샷, 검색 금액과 다르면 `changed` | ✅ | `/booking-quotes` |
| 주문에 예약 담기: 쿠폰과 혼합(BR-89), 선물 불가(BR-88), 여행 약관·제3자 제공 동의(BR-94), 운전자 만 21세(BR-91) | ✅ | `POST /orders` items `type: stay·car` |
| 결제 승인 tx에서 `booking` + outbox `booking.create`, 예약 ID 멱등키·응답 유실 시 조회 먼저(BR-83) | ✅ | |
| 실패·재시도 소진 → 전액 자동 환불(M-13), 확정 대기는 조회로 마무리, 30분 미확정 → 운영자 확인(BR-84) | ✅ | 재시도 소진 때도 마지막으로 조회해서 확정이면 확정 |
| 직접 계약 숙소: 날짜순 행 잠금 재고 차감, 즉시 확정 / 가맹점 승인·거절·마감 자동 거절, 가맹점 안내 기록(BR-102·103) | ✅ | 승인·거절은 함수까지. 가맹점 API·문자 안내는 가맹점 어드민 구간 |
| 고객 취소(BR-85·86): 환불 미리보기, 공급사 취소 성공 → PG 부분취소, 공급사 오류 → 운영자 확인 | ✅ | `/bookings/{no}/cancel-preview`, `/cancel` |
| 공급사 쪽 취소(BR-87): 웹훅(서명 검증·중복 제거·조회로 재확인), 매일 04:30 대사 → 전액 환불·M-16 | ✅ | `/webhooks/suppliers/{code}` |
| 이용 완료(BR-90), 원장 vendor_cost·vendor_recovery(BR-93), 항공 제휴 연결(BR-95) | ✅ | `/flights/handoff` |
| 숙소 상세 `/stays/{id}`, 내 이용권 `/me/trips`, 홀드(가예약), 노쇼, 이용 전날 안내(M-15) | ⬜ | 상세 구조는 ONDA 연동 형식 확인 후 |
| ONDA·렌터카 실제 어댑터 | ⬜ | 계약 후. `BookingSupplier` 계약 테스트를 통과해야 한다 |

> 직접 계약 숙소는 `BookingSupplier` trait이 아니라 infra `process::direct`에서 처리한다. 재고 차감과 예약 상태 변경을 한 트랜잭션으로 묶어야 재실행해도 두 번 차감하지 않기 때문이다(BR-102). 흐름(검색·견적·예약·취소)은 다른 공급사와 같다.

테스트: domain 26 · integrations 5 · infra(outbox 3·구매 8·예약 10·발급 후 6) · api(전시 4·구매 4·예약 2).

### S2 — 주문서·결제 화면 (웹·앱) 🚧

| 항목 | 웹 `apps/shop` | 앱 `apps/mobile` | 메모 |
|---|---|---|---|
| 나에게 구매 → 주문서, 선물하기 1/2 받는 분(여러 번호 붙여 넣기·최근 보낸 사람·메시지 카드 4종) → 2/2 주문서 | ✅ | ✅ | 앱 "연락처에서 선택"은 스토어 출시 때 `expo-contacts`로 |
| 주문서: 상품(예약·쿠폰 혼합, 수량, 빼기) · 인라인 휴대폰 인증 · 합계 · 취소 규정 요약 · 필수 약관(주문 구성별) | ✅ | ✅ | 규칙은 `@yeogi/api` `checkout.ts`·`useCheckout` 한 곳 |
| 예약 탭: 숙소 검색 → 견적 → 주문서, 가격 변경(PriceChange) 재동의 | ✅ | ✅ | 앱은 날짜 고르개 대신 ±1일 |
| 결제: mock 결제창(토스와 같은 성공·실패 리다이렉트 규약) → 금액 대조 → 승인 → 주문 열람 토큰 | ✅ | ✅ | 웹 `VITE_PAYMENT_PROVIDER=toss` + `VITE_TOSS_CLIENT_KEY`면 토스 결제창 SDK v2 (실키 검증 전) |
| 결제 후: 확정 대기(ConfirmWait) ↔ 완료(Complete), 2초 폴링, 확정·발송이 끝나면 멈춤 | ✅ | ✅ | |
| 중복 주문 방지: 같은 주문 내용이면 같은 Idempotency-Key (결제창에서 취소하고 돌아와도 주문 1건), 승인 키도 유지 | ✅ | ✅ | 결제 기한이 지나면 새 키 |
| 앱 토스 결제 WebView · 앱 복귀 | — | ⬜ | O-18: 1단계 앱은 내부 테스트(mock 결제)만 |
| 휴대폰 번호로 주문 조회, 내 이용권 | ✅ | ✅ | 아래 S2 — 내 이용권·주문 조회 |

- 로컬에서 인증번호는 mock 문자 로그(api 로그의 `[mock] message accepted … text=`)에서 본다. 운영 발송 어댑터는 본문을 로그에 남기지 않는다.
- 웹 결제 흐름 상태는 탭 단위 `sessionStorage`(토스 리다이렉트를 견딘다), "다음에도 자동 입력"만 `localStorage`. 앱은 메모리(내부 테스트).
- 이번에 고친 서버 문제: `GET /terms/current`가 예약 약관(`travel_terms`·`privacy_third_party`)을 내려주지 않아 예약 주문이 항상 `TERMS_REQUIRED`로 막혔다 → 내려주도록 고치고 api 테스트에 확인을 넣었다.

테스트: `@yeogi/api` 17 (번호 붙여 넣기·취소 규정 문장·주문 본문·약관 구성·폴링 종료·저장소). 브라우저로 웹(예약+쿠폰 혼합·선물+결제 취소 후 재결제·승인형 숙소 확정 대기·가격 변경)과 앱(Expo 웹 타깃으로 숙소 예약 결제)을 실제 서버에 붙여 끝까지 확인.

### S2 — 내 이용권·주문 조회 (웹·앱) 🚧

| 항목 | 서버 | 웹 | 앱 | 메모 |
|---|---|---|---|---|
| 번호 인증(purpose `order_lookup`)으로 열기, 다른 번호로 보기 | — | ✅ | ✅ | 인증은 탭(웹)·앱 실행 동안만 유지 |
| 주문 조회: 내가 산 주문 목록(선물 포함, 결제 기한 지난 미결제 제외) → 주문 상세 | `GET /me/orders` ✅ | ✅ | ✅ | 50건까지 |
| 주문 상세: 예약 상세로 이동, 쿠폰 7일 청약철회(BR-40, 구매자 인증만) | 기존 API | ✅ | ✅ | |
| 내 이용권: 받은 쿠폰 + 예약자·투숙객인 예약, 사용 가능 / 지난 내역 | `GET /me/trips` ✅ | ✅ | ✅ | 선물한 쿠폰의 링크는 구매자에게 주지 않는다 (받는 분 것, R-02) |
| 예약 상세·취소: 환불 미리보기 → 취소(멱등키) → 진행 중이면 다시 읽기 | 기존 API | ✅ | ✅ | |
| 받는 분 쿠폰 페이지 `/g/{token}`: 바코드·코드·유효기간 D-day·카드 메시지·연장 | 기존 API | ✅ | 웹으로 연다 | |
| 마이 탭: 주문 조회·내 이용권 메뉴 | — | ✅ | ✅ | 회원(카카오 로그인)은 다음 구간 |

테스트: api `my_orders_and_trips`(인증 없음·주문 열람 토큰 401, 미결제 노출 규칙, 선물 받는 분만 링크, 남의 주문번호 비노출) · `@yeogi/api` 20. 브라우저로 웹(구매 → 내 이용권 → 주문 조회 → 쿠폰 구매 취소 → 예약 취소, 다른 기기에서 받는 분이 번호 인증 → 쿠폰 페이지)과 앱(Expo 웹 타깃으로 구매 → 내 이용권 → 주문 조회 → 예약 취소)을 실제 서버에 붙여 확인.

### S2 — 바코드 렌더러 (F-812, BR-25e·25g) 🚧

| 항목 | 상태 | 메모 |
|---|---|---|
| `mms_render`: 템플릿(캔버스·바코드 형식·레이아웃 JSON) + 값 → JPG. 바코드 CODE128(짝수 자리 숫자는 C 세트)·QR, 상품 이미지 cover 맞춤, 글자 줄이기 → 말줄임, 200KB 넘으면 품질을 낮춤 | ✅ | 프리셋 3종 `image_top`·`brand_color`·`image_full` (640×960) |
| 저장 시 검사: 바코드·쿠폰번호 칸 필수, 캔버스 밖, 막대 2px·QR 칸 4px 미만, 여백 포함 겹침 → `BARCODE_TOO_SMALL`·`ELEMENT_OVERLAP` 등 | ✅ | 관리자 화면(F-812 API)에서 그대로 쓴다 |
| 발송 연결: `notification.send`에서 mms 템플릿이면 상품(없으면 벤더 기본) 템플릿의 **게시 버전**으로 합성 → 발송사 업로드 → MMS. 합성 이미지는 저장하지 않는다 | ✅ | 합성·업로드 거절이면 쿠폰번호 단문(SMS)으로 대체, 업로드 일시 장애는 outbox 재시도 |
| 쿠폰 페이지 `barcode {format, value}`: 바코드 MMS 쿠폰은 템플릿 형식, 그 밖은 `vendors.barcode_format`, 직접 발행은 CODE128 → 웹이 SVG로 그림 (`@yeogi/api` `code128Modules`·`qrModules`) | ✅ | 문자 이미지와 화면 바코드가 같은 값·형식 |
| 시드: 게시된 템플릿 「기본 · 이미지 위」 + 바코드 MMS 상품 「골목 베이커리」 | ✅ | |
| 상품 이미지 합성 (`products.mms_image_key`) | ✅ | 아래 「객체 저장소」. 저장소에 없으면 자리 표시로 합성 |
| 관리자 생성기 화면·API (`/mms-templates` 미리보기·테스트 발송·게시) | ✅ | 아래 운영 어드민 1차 |
| MMS 도달 실패 시 SMS 재적재 (`…:sms` dedupe) | ⬜ | 솔라피 도달 웹훅과 같이 |

개발 도구: `cargo run -p mms_render --example preview -- <폴더> [코드]`(프리셋 × 형식 6장), `--example preset_json -- image_top`(레이아웃 JSON), `--example scan -- <이미지>`(바코드 읽기). 로컬 worker에 `MOCK_MMS_DIR=<폴더>`를 주면 mock 발송기가 업로드된 JPG를 저장한다.

테스트: `mms_render` 5 (프리셋 3 × CODE128·QR × 코드 3개를 합성 후 rxing으로 다시 읽기, cover 맞춤, 검사, 말줄임, 도우미) · infra `f812_barcode_mms_and_fallbacks` (MMS·이미지 업로드, 페이지 바코드 형식, 업로드 일시 장애 재시도, 업로드 거절·깨진 템플릿 → SMS) · `@yeogi/api` 25. 브라우저로 바코드 상품 구매 → worker가 보낸 MMS 이미지와 쿠폰 페이지 화면(CODE128·QR)을 각각 스캔해 같은 쿠폰번호가 나오는 것을 확인.

### S2 — 객체 저장소 (상품 이미지, F-810·F-813) 🚧

| 항목 | 상태 | 메모 |
|---|---|---|
| `ObjectStore` trait + 계약 테스트 (쓰기·읽기·덮어쓰기·지우기 멱등, 없는 키 None, 잘못된 키는 영구 오류) | ✅ | memory·local·S3 모두 같은 계약 |
| S3 호환 어댑터: SigV4 서명, path style·가상 호스트, S3 오류 XML 분류(권한 = 영구, SlowDown·429 = 재시도, 5xx = 모름) | ✅ | 서명은 AWS 공식 테스트 벡터·AWS SDK(botocore)와 같은 값인지 단위 테스트 |
| 올리기 `media::upload_product_image`: JPG·PNG·WebP, 2MB 이하, 가로 750px(대표·추가)·320px(MMS) 이상, 6000px 이하 → `products/{id}/{main\|gallery\|mms}/{uuid}.{ext}` → DB에 키 → 이전 파일 삭제 | ✅ | 키가 매번 새 이름이라 CDN 캐시를 비울 필요가 없다. 추가 이미지 10장까지 |
| 운영 도구 `api media upload <상품 ID> <main\|gallery\|mms> <파일>` | ✅ | 운영 어드민 API(`POST /products/{id}/mms-image` 등)가 이 함수를 그대로 부른다 |
| 화면 주소: 상품 목록·상세·내 이용권이 키 대신 공개 주소(`STORAGE_PUBLIC_URL` + 키)를 내보낸다. `sample://`·`http(s)://`는 그대로 | ✅ | 로컬 저장소면 api가 `/files/{key}`로 내려준다 |
| MMS 합성: worker가 `mms_image_key`를 저장소에서 읽어 상품 이미지 칸에 넣는다. 없거나 깨졌으면 자리 표시, 저장소 일시 장애는 재시도 | ✅ | |
| 웹·앱 사진을 못 읽으면 회색 슬롯 | ✅ | |
| 상세 블록 이미지(`detail_blocks[].key`) 주소 변환 | ✅ | `url`을 붙여 내보낸다. 블록 편집은 운영 어드민 구간 |
| 운영 저장소 준비: production은 s3 + https 공개 주소만(시작 검사), S3 올릴 때 `Cache-Control: public, max-age=31536000, immutable`, 로컬 → S3 옮기기 `api media migrate <폴더> [--from-url /files] [--dry-run]`(같은 키·같은 내용 건너뜀·다르면 충돌, 약관 원문 주소 고침), 배포 이미지(`server/Dockerfile`, `client/Dockerfile`) | ✅ | [운영 저장소 설정](production-storage.md): AWS(S3 + CloudFront OAC)·NCP(Object Storage + CDN+) 둘 다 환경 변수만 다름 |
| 자체 서버 배포(하루 주문 1만 건 확정): [사양 검토](self-hosted-spec.md)(실측 근거) + [`deploy/self-hosted/`](../../deploy/self-hosted/README.md) — 앞단 nginx·keepalived(TLS, SSE, 사진 읽기 전용 캐시, 어드민 IP 제한, 인증 문자 한도), 앱 compose(api·worker·웹·MinIO 사이트 복제), PostgreSQL 16 튜닝·pg_hba·pgBackRest(WAL 1분, 4주 시점 복구)·복원 연습, Prometheus·경보 16개·Loki 400일 · 코드: 보존 기간 정리 작업(매일 03:40 KST), `/internal/metrics`, `api migrate` | ✅ | 마이그레이션 0025. nginx -t·postgres 기동·promtool·amtool·compose config로 확인. 실제 서버·Docker 데몬에서는 아직 |
| 설치 단계 확정: 1단계 사무실 단일 서버 → 2단계 IDC 이중화 — [사무실 서버실 요건](office-server-room.md)(전력·UPS·냉방·회선·물리 보안·백업), 설정을 IP 대신 이름(`*.booking.internal`, `compose.env` + `sync-hosts.sh`)으로, nginx 뒤쪽 목록·Prometheus 대상 파일 분리, 점검 모드, pgBackRest 2곳(사무실 백업 장비·클라우드), NUT 순서 있는 종료, UPS·온도·Watchdog 경보, [IDC 이전·이중화 절차](../../deploy/self-hosted/IDC-MOVE.md)(대기 DB·MinIO 복제로 따라오게 한 뒤 15~30분 전환, DB 가상 IP는 쓰기 가능한 쪽으로) | ✅ | nginx 점검 모드·이름 해석 실제 확인, keepalived `-t`, promtool 25개 규칙·단위 테스트(`alerts.test.yml`), amtool, PostgreSQL 설정 덮어쓰기, 복원 연습(최신·시점 복구), UPS 스크립트 가짜 명령 시험, compose config |
| 운영 서버 설치 (1단계) | ⬜ | 장비 구매(서버·백업 장비·UPS·냉방기·방화벽)·회선·클라우드 백업 업체·외부 감시 서비스·인프라 담당 결정 후 `deploy/self-hosted/README.md` §4 순서대로 |

실제 S3 호환 서버로 확인: `S3_CONTRACT_ENDPOINT`(+ `_REGION`·`_BUCKET`·`_ACCESS_KEY_ID`·`_SECRET_ACCESS_KEY`·`_PATH_STYLE`)를 주면 `cargo test -p integrations --test contract s3_live`가 그 저장소로 계약 테스트를 돈다. 로컬에서는 moto S3 서버로 돌려 통과.

테스트: integrations 저장소 단위 5·계약 3 (memory·local·S3 모의 서버, 권한·연결 오류 분류) · infra `f810_product_image_upload_and_mms_composition` (검사 오류 5종, 이전 파일 삭제, MMS 이미지에 업체 이미지가 들어감, 저장소에서 사라지면 자리 표시) · api `product_images_use_storage_urls` (목록·상세 공개 주소, `/files` 내려주기·404). S3 호환 서버(moto)를 저장소로 api·worker를 띄워 `api media upload`로 올린 뒤 웹 홈에 사진이 나오고, 바코드 상품을 사면 MMS 이미지에 업체 이미지와 바코드가 함께 들어가 스캔되는 것을 확인.

### S2 — 운영 어드민 1차 (로그인, 상품 사진, 바코드 생성기 — 05-api.md 어드민 API) 🚧

| 항목 | 상태 | 메모 |
|---|---|---|
| 로그인: 비밀번호(Argon2id) + TOTP(RFC 6238, 앞뒤 30초 허용), 15분에 5번 틀리면 잠금(429), 토큰 8시간 | ✅ | 매 요청마다 계정 활성 여부를 DB에서 확인. 고객·주문 토큰과 서로 못 쓴다 |
| 역할 super·ops·cs·finance·viewer, 감사 로그(`admin_audit_logs`, 덧붙이기만) | ✅ | super는 모든 권한. 게시·되돌리기는 super만 |
| `/api/admin/v1/products` 목록·상세, 대표·추가·MMS 이미지 올리기, 상품별 MMS 미리보기(게시본 + 상품 값 + SMS 대체 문구) | ✅ | |
| `/api/admin/v1/mms-templates`: 만들기(기본 틀 3·CODE128/QR), 초안 저장 때 렌더러 검사(바코드 크기·필수 요소), 미리보기, 테스트 발송, 게시(스캔 확인 체크 필수), 버전 목록, 되돌리기 | ✅ | 버전은 덧붙이기만. 되돌리기는 옛 버전을 다시 가리키고 초안도 그 버전으로 |
| 운영 어드민 웹 `apps/admin` (PC): 로그인, 상품 목록·상세 사진, 생성기 편집기(요소별 위치·크기·글자, 0.5초 뒤 미리보기) | ✅ | 401이면 로그인으로 보내고 돌아온다 |
| 발송 설정: `POST /products/{id}/test-send`(바꿀 설정으로 실제 쿠폰 도착 메시지 M-02-*와 같은 조립·합성, 샘플 쿠폰번호) → `PUT /products/{id}/delivery`(같은 설정·게시 버전의 24시간 안 테스트 ID) | ✅ | BR-77: 판매 중이면 테스트 필수, 판매 전이면 바꿀 때 `delivery_tested_at`을 지운다. 직접 계약은 링크만(BR-25c), 게시된 템플릿만, 상품 이미지 칸이 있으면 업체 이미지 필수(BR-25b). 기록은 `product_delivery_tests`(마이그레이션 0002) |
| 사진·상세: 추가 이미지 순서·빼기·더하기, 상세 블록(이미지·글·안내 상자) `PUT /products/{id}/detail`, 상세 이미지는 `images?slot=detail`로 먼저 올림 | ✅ | BR-78: 대체 텍스트 필수, 글은 굵게·목록만(링크·HTML 거절), 30블록. 뺀 파일은 저장 뒤 저장소에서 지운다 |
| 판매 중 상품 상세 다시 검수: 저장하면 초안(`detail_draft`), 고친 사람이 아닌 운영자가 미리보기로 확인(`POST /detail/review`)하면 반영, 반려(사유)·초안 버리기(`DELETE /detail/draft`). 판매 전 상품은 바로 반영하고 검수 표시를 지운다 | ✅ | 마이그레이션 0015. 보던 초안이 바뀌면 409 `DRAFT_CHANGED`, 고친 사람은 409 `SAME_ADMIN`. 반영할 때 금칙어를 다시 검사하고, 아무도 안 쓰게 된 파일을 지운다 |
| 저장하지 않고 떠난 추가·상세 이미지 정리: 올린 파일을 `product_uploads`에 기록, 워커가 매시 17분 24시간 지난 것 중 상품(고객 화면·초안)에 없는 파일을 지운다 | ✅ | 마이그레이션 0016. 추가 이미지도 올리기만 하고 상세 저장 때 붙는다(판매 중 상품이 검수 없이 바뀌지 않게). `api media upload`는 대표·MMS만 |
| 어드민 목록 쪽 나누기: 상품·주문·발송·환불·가맹점·정산 `?page=&size=`(기본 50, 100까지) → `{items, page, size, total}`. 정산은 조건 전체 합계(건수·쿠폰·판매·수수료·지급·확정 수)를 함께 준다 | ✅ | 전체 건수는 같은 쿼리의 `count(*) OVER ()`. 환불 '기한 임박만'은 SQL 조건으로 옮겼다(쪽을 나눠도 정확). 화면은 이전·다음·n/m 쪽, 조건을 바꾸면 첫 쪽 |
| 쇼핑몰 웹·앱 상품 상세에 추가 이미지 줄과 상세 블록 | ✅ | 글 블록은 HTML 없이 굵게·목록만 그린다(`richLines`) |
| 금칙어: 어드민에서 등록·삭제·문구 확인(`/banned-words`), 메시지 카드·상세 블록·발송 문구·바코드 템플릿 고정 문구에 적용 | ✅ | 띄어쓰기·기호·대소문자 무시, 포함이면 걸림. 고객에게는 어떤 말인지 알리지 않는다. 마이그레이션 0003 |
| 주문·쿠폰 조회(F-801): 주문 검색(주문번호·휴대폰·구매자 이름)·상세(결제·쿠폰·발송 이력), 쿠폰 검색(받는 분 번호·쿠폰번호)·상세(상태 이력) | ✅ | 이름·번호·쿠폰번호는 가려서. 번호 원문은 사유 필수·감사 로그. 검색·열람도 감사 로그 |
| 운영자 재발송(`POST /coupons/{id}/resend`): 같은 번호·링크, 발급 때 방식 그대로(BR-24·25d), 사용 가능한 쿠폰만, 사유 필수, 쿠폰당 24시간 3번 | ✅ | 셀프 재발송 횟수(BR-29)와 따로 센다. `coupon_events`에 `admin_resend` |
| 발송 목록(F-802, 기본 실패만) | ✅ | 다시 보내기는 쿠폰 화면에서 |
| 고객 셀프 재발송(F-305, `POST /g/{token}/resend` → 202): 같은 번호·같은 링크, 발급 때 방식 그대로, 하루(KST) 3번·누적 5번(BR-29). 쿠폰 페이지에 `resend` 동작과 `resendRemaining {today, total}` | ✅ | 쿠폰 행을 잠그고 다시 세서 동시 요청도 한도를 넘지 않는다. `coupon_events`에 `self_resend`(actor recipient), `coupons.resend_count` 증가 |
| 링크 재발급(`POST /coupons/{id}/reissue-link {reason, leakSuspected}`): `token_version` 올림, 새 링크 문자 발송, 사유 필수·감사 로그. 이전 링크는 410 `LINK_GONE` + `reason`(BR-24) | ✅ | 사유: 재발급 `reissued`("새 링크가 문자로 발송됐어요"), 유출 의심 `revoked`("고객센터에 문의해 주세요"), 취소·환불 `cancelled`. problem+json에 `reason` 필드 추가 |
| 상세를 고치면 모바일 미리보기 확인(`detail_reviewed_at`) 다시 받기, 올리고 저장하지 않은 상세 이미지 정리 | ⬜ | 판매 중 상품은 DB 제약상 확인 시각을 지울 수 없어 별도 흐름 필요 |
| 환불 관리(`/refunds`): 목록(기본 진행 중, 종류·상태·기한 임박 필터), 상세(처리 기록), 승인·예금주 다시 확인·계좌 보기(지급 담당, 사유)·지급 완료·거절(사유 문자, 쿠폰 원상태)·확인 필요 판단(다시 시도·벤더 취소 확인) | ✅ | 역할: 승인·거절·판단 ops·finance, 지급·계좌 보기 finance, 예금주 확인 ops·cs·finance. 청약철회 3영업일 기한 1영업일 전부터 경보(BR-40). 마이그레이션 0004 |
| 가맹점 사용 불가 일괄 환불(BR-43a): 미리보기(상품별 사용 가능 쿠폰·금액) → 사유·가맹점 이름 확인·장수 일치 시 신청 → 가맹점 `suspended`·판매 중 상품 `paused` → 쿠폰마다 `refunds(merchant_unavailable, 100%, pg_cancel)`(벤더 쿠폰은 벤더 취소 먼저) → 구매자 M-08-merchant·선물 받은 분 M-11-merchant. 묶음(`refund_batches`, 마이그레이션 0006)별 완료·진행·확인 필요·거절 집계, 환불 목록 `batch` 필터 | ✅ | 어드민 「가맹점」. 신청은 운영·재무 |
| 벤더 단위 사용 불가 일괄 환불(BR-43a 벤더 도산): 그 벤더 상품의 active 쿠폰 전부, 신청 시 벤더 판매 스위치 끔·상품 판매 중지. 벤더가 응답하지 않으면 **재무 권한으로 PIN 취소 생략**(`skipVendorCancel`, `vendor_cancel = skipped`, 묶음에 표시·감사 로그 `refund.vendor_all`) | ✅ | 어드민 「벤더」. 마이그레이션 0007(묶음은 가맹점 또는 벤더). 생략하면 벤더 쪽 사용 여부를 확인하지 못한다 ⚖️ |
| 보안 보완: 운영자 로그인 잠금 계정+IP 5번·계정 20번·IP 20번(0013), API 보안 헤더·HSTS, 어드민 빌드 CSP, `APP_ENV` 필수·local+원격 DB 거절, 정산 계좌 바꾼 사람 24시간 확정 불가(0014), 사진 메타데이터 제거(회전 적용), 웹훅 HMAC 서명 공통 모듈 | ✅ | [배포 점검표](deploy-checklist.md), [검토](../02-design/reviews/review-code-security-2026-12.md) |
| 운영자 세션: 로그인마다 `admin_sessions` 행, 토큰 `sid`와 묶음. 로그아웃(`POST /auth/logout`, `?all=true`면 모든 기기)·유휴 60분·8시간이면 바로 막힘. 어드민 「로그아웃」·「모든 기기에서 로그아웃」, 끊기면 로그인 화면에 안내 | ✅ | 마이그레이션 0012. 매 요청 세션·활성 여부 확인(마지막 사용 시각은 1분에 한 번만 갱신) |
| 인증 문자 남용 방지(BR-11): IP별 10분·1시간 다른 번호·하루, 전체 분당 한도(`OTP_*` 환경 변수), 막힌 요청 `otp_send_blocks`, 어드민 「발송」 위 인증 문자 현황(1분마다 갱신). IP는 키 해시, IPv6 /64, `TRUSTED_PROXY_HOPS` | ✅ | 마이그레이션 0011. 한도 검사는 번호·IP 잠금 안에서 해 동시 요청도 넘지 않는다 |
| 가맹점 월 정산(BR-60·61, F-807): 재무가 끝난 달(KST)을 생성 → 사용 확인된 직접 발행 쿠폰(`used_merchant_id` 또는 상품 가맹점)을 가맹점별 작성 중 정산으로, 수수료 버림·쿠폰별 배분 → 정산 계좌 등록(예금주 확인, 끝 4자리만 표시) → 확정(계좌 스냅샷, 다시 계산 안 함. 그 뒤 늦게 확인된 쿠폰은 다음에 만드는 정산에 이월로 표시) → 이체 목록 CSV → 확정한 사람과 다른 재무가 지급 완료(원장 `merchant_payout`) | ✅ | 어드민 「정산」·가맹점 화면 정산 계좌. 마이그레이션 0008. 명세·이체 CSV는 BOM·수식 주입 방지. 가맹점 어드민 정산 화면은 15~16주 |
| 예약·벤더 정산(BR-93·95·105): 직접 계약 숙소의 이용 완료·노쇼 예약을 가맹점 월 정산에 쿠폰과 함께(결제 − 환불, 이월 같은 규칙, 명세에 `예약 {번호}`) · 벤더 쿠폰 발급 때 매입가 `vendor_cost`, 벤더 취소 때 `vendor_recovery`(한 번) · 「벤더·공급사 정산」: 끝난 달 원장으로 상대별 정산 → 정산서 CSV 대사 → 차이 사유와 확정(지급액은 정산서 금액) → 다른 재무가 지급 완료 · 항공 제휴 월 보고 기록과 입금 확인 | ✅ | 마이그레이션 0017·0018. 개발 시드 벤더 상품에 매입가. 실제 벤더·공급사 정산서 형식은 계약 후 `parse_statement`에 맞춘다 |
| 가맹점 어드민 첫 구간(BR-116, 앱 `apps/partner`, `/api/partner/v1`): 운영이 가맹점 화면에서 대표·직원 계정 발급(임시 비밀번호 한 번만 표시)·초기화·정지 → 가맹점은 아이디·비밀번호 로그인(잠금·서버 세션) → 첫 로그인에서 비밀번호 바꾸기 → 대표는 내 가맹점 정산(확정·지급분, 쿠폰·예약 명세, CSV) | ✅ | 마이그레이션 0019. PC·휴대폰 반응형 |
| 가맹점 쿠폰 확인(BR-45·46): 직원마다 PIN 정하기(로그인 비밀번호 확인, 약한 PIN 거절, 90일 권함) → 「쿠폰 확인」에서 카메라 QR 스캔(BarcodeDetector 지원 브라우저) 또는 번호 입력 → 이 가맹점 직접 쿠폰만 조회 → 처리하는 직원 PIN으로 사용 처리(쿠폰 5번·10분, 가맹점 20번·30분 잠금, 없는 번호 조회 10분 30번 제한) → 서버 시각으로 흐르는 시계·움직이는 띠의 완료 화면 → 「사용 내역」 날짜별 목록·당일(KST)·정산 전 취소(PIN). 직원 계정은 정산 메뉴가 없다 | ✅ | 마이그레이션 없음(0019 컬럼·`merchant_access_logs`) |
| 가맹점 예약·객실(BR-102·103·104·107~109): 직접 계약 숙소가 있는 가맹점만 「예약」(승인 대기 수 표시)·「객실」 메뉴 → 예약 목록(승인 대기 먼저·상태 탭·체크인 날짜) → 상세에서 대표는 승인·거절(사유), 직원도 체크인·노쇼 신고, 연락처는 체크인 3일 전 ~ 체크아웃 다음 날에만 원문(열람 기록) → 운영 어드민 「노쇼 신고」에서 확인 내용을 적고 확정·아님 · 객실 재고 달력에서 대표가 날짜별 객실 수·판매 중지(팔린 수 아래로 못 줄임, 이 달 남은 날 한 번에), 직원은 읽기 전용 · 홈에 승인 대기·오늘 체크인 | ✅ | 마이그레이션 0020(체크인·노쇼 신고·결정 열, 예약 이력 actor `merchant`, 연락처 열람 기록) |
| 가맹점 안내 팝업·직원 계정(BR-112·113·107): 안내가 들어오면 로그인한 모든 화면에 바로 팝업(SSE, DB 트리거 `pg_notify` → api LISTEN 한 연결), 오래된 것부터 한 장씩·"뒤에 n건 더"·예약 보기, 한 명이 확인하면 모든 화면에서 닫힘, 연결이 끊기면 30초 폴링 · 대표의 「직원」: 직원 계정 만들기(임시 비밀번호 한 번)·초기화·정지/다시 쓰기, 기록 `merchant_account_events` | ✅ | 마이그레이션 0021 |
| 가맹점 알림 문자(BR-110·111·114·115): 대표의 「알림」에서 안내 종류별 팝업·문자, 팝업만 켠 안내의 미확인 문자 전환(3~60분), 문자 방해 금지(자정 넘김 가능, 그 시간 문자는 끝날 때 발송) · 승인 요청(M-17)·승인 마감 10분 전(M-21)은 설정과 관계없이 문자 + 방해 금지 무시 · 알림 번호는 그 번호로 인증번호 확인 후 최대 3개, 지우면 번호 원문 삭제 · 문자는 번호마다 `notifications` 한 행(변수에는 안내 ID만, 문구는 발송 때 조립) · 자동 취소·고객 취소 시 가맹점 취소 안내(M-19), 매일 18시 내일 체크인 요약(M-20, 가맹점마다 하루 한 번) · 운영 어드민 가맹점 화면 「가맹점 안내」: 고정 제목 + 200자, 팝업/문자 선택, 10분 안 같은 안내는 다시 확인(`DUPLICATE_NOTICE` → force), 시스템 안내까지 기록(확인자·문자 수·전환 여부), 감사 로그 | ✅ | 마이그레이션 0022, 스케줄 `partner_notices.escalate`·`bookings.approval_due_soon`(1분)·`partner.checkin_summary`(18시). 공개 인증 API는 `partner_contact` 목적을 거절 |
| 예금주 확인 수동 모드(BR-42, 업체 계약 전 운영): `ACCOUNT_VERIFY_PROVIDER=manual`이면 환불 상세에서 운영자가 통장 사본을 보고 일치·불일치·없는 계좌와 메모를 기록(`POST /refunds/{id}/holder-check`, 감사 로그 `refund.holder_manual`), 계좌 보기는 확인 전에도 가능하고 지급은 확인 뒤에만 · 정산 계좌는 "통장 사본으로 직접 확인" 체크 없이 저장 불가(`MANUAL_CHECK_REQUIRED`), 확인 방식(api·manual) 표시 | ✅ | 마이그레이션 0023 |
| 운영 기준 데이터: 어드민 「메시지 템플릿」(서버 카탈로그 29개 코드, 채널·카카오 템플릿 ID·본문·대체 문자, 변수 검사·미리보기(바이트·SMS/LMS), 법무 승인 기록 필수, 판마다 지울 수 없는 기록) · 「약관」(법률 검토 원문 HTML을 저장소에 고정 주소로 올리고 sha256·등록자, 시행 시각 이후 노출, 같은 판 거절) | ✅ | 마이그레이션 0024. 운영 DB에는 개발 시드가 없어 여기서 등록 |
| 운영 점검(`GET /launch-check`, 어드민 「운영 점검」): 실행 환경, 결제·문자·예금주·저장소 연동 방식, 저장소 공개 주소(https), 판매 중 벤더·공급사 연동 모듈, 등록 안 된·멈춘 템플릿, 시행 중이 아닌 필수 약관, 저장소 밖 약관 원문, 슈퍼 관리자 수. 키 값은 보여 주지 않음 | ✅ | [배포 점검표 §8](deploy-checklist.md) |

테스트: infra `admin_auth` 단위(RFC 6238 벡터, base32, 비밀번호) · infra `product_detail` 단위 2(링크·대체 텍스트 검사, 저장 모양) · api `admin` 5 (발송 설정 테스트 발송→저장·판매 중 규칙·설정 불일치·게시 전 템플릿·업체 이미지 필요, 추가 이미지·상세 블록 저장·거절·파일 삭제·고객 상세 반영, 로그인·TOTP·잠금·토큰 범위, 상품 사진·MMS 미리보기, 생성기 초안·미리보기·테스트 발송·게시·되돌리기와 감사 로그) · api `banned_words_register_and_apply`(등록·중복·길이·확인, 상세·발송 문구·템플릿 고정 문구 거절, 지우면 풀림) · api `message_card_banned_words`(고객에게 말을 알리지 않음) · api `admin_order_coupon_lookup_and_resend`(가린 개인정보, 번호 검색·원문 보기 사유·권한, 같은 문구 재발송·하루 3번·셀프 횟수와 분리, 사용한 쿠폰 거절) · api `self_resend_and_link_reissue`(셀프 재발송 하루 3번·같은 링크, 재발급 권한·사유, 이전 링크 410 reissued·revoked, 새 링크 동작, 이력) · infra `br29_self_resend_total_limit`(누적 5번, 사용한 쿠폰 불가, 취소 쿠폰 410 cancelled) · api `after_expiry_bank_refund`(미리보기, 약관·신청자·계좌 검사, 예금주 불일치 → 안내 문자 → 계좌 바꾸기, 멱등, 승인자≠지급자, 계좌 보기 권한, 원장·계좌 파기·입금 문자) · api `after_expiry_refund_reject_and_transferee`(90%, 선물 받은 분 FEATURE_DISABLED, 거절 → 쿠폰 만료로·사유 문자·계좌 파기) · infra `br42_vendor_used_blocks_request_and_approval` · infra `br40_needs_review_resolution`(기한 경보, 벤더 취소 확인 → 카드 취소 완료) · domain `bank`(비율·버림·계좌) · 예금주 확인 계약 테스트 · api `operation_ids_are_unique` · infra `br60_monthly_settlement_flow`(KST 달 경계·벤더 쿠폰 제외, 역할, 작성 중 다시 계산, 예금주 불일치·없는 계좌, 확정·이체 CSV, 같은 사람 지급 거절, 원장, 확정 뒤 늦은 쿠폰은 그 달 제외 → 다음 달 정산에 이월, 작성 중인 달의 늦은 쿠폰은 그 달 재생성 때, 다시 만들어도 중복 없음, 감사 로그) · api `settlement_routes_csv_and_roles`(권한, 끝나지 않은 달, CSV 헤더·BOM, 계좌 가림) · domain `settlement`(수수료 버림·배분·달 경계) · api `otp_ip_limits_and_admin_overview`·`otp_global_limit_and_ipv6_grouping`(다른 번호·10분 건수, 위조 X-Forwarded-For 무시, IPv6 /64, 전체 한도, 현황, IP 원문 없음) · api `admin_logout_all_and_idle_timeout`(이 기기·모든 기기 로그아웃, 유휴 60분, 세션 없는 예전 토큰·남의 세션 거절, 감사 로그) · api `admin_login_lock_per_ip_and_account`·`security_headers_on_api_responses` · infra `env`(APP_ENV·원격 DB) · infra `image_meta` 5(JPEG EXIF·주석 제거·화소 그대로, 회전 적용, PNG 글 청크, WebP EXIF·크기, 못 읽으면 그대로) · integrations `webhook`(창·변조·다른 키) · api `product_gallery_and_detail_blocks`(초안·같은 사람 확인 거절·보던 초안 바뀜·반려·다시 저장·반영·고객 화면, 초안에서 뺀 파일은 반영 때 삭제, 버리기, 고객 화면과 같으면 초안 없음, 판매 전 상품 바로 반영·검수 표시 지움) · api `unattached_uploads_are_swept`(24시간 전 유지, 초안·고객 화면 파일 유지, 붙지 않은 파일 삭제) · infra `paging` 단위(쪽·크기 범위) · api `admin_lists_are_paged`(크기·쪽·전체 수, 100 상한, 넘은 쪽 빈 목록, 음수 거절) · infra `br60_monthly_settlement_flow`에 쪽 나눠도 합계는 전체 · infra `partner_settlements` 단위 2(정산서 CSV 머리줄·따옴표·금액 표기·합산·오류 줄, 대사 결과) · infra `br105_direct_stay_bookings_in_merchant_settlement`(이용 완료 전 제외, 예약 행·수수료, 명세 CSV, 다시 만들어도 한 번, 지급 원장에 예약) · infra `br93_vendor_and_supplier_statement_reconcile`(매입·회수 원장, 끝나지 않은 달·권한, 일치 확정, 형식 오류, 금액 다름·원장에 없음·사유 필수, 같은 사람 지급 거절, 확정분 잠금) · infra `br95_flight_affiliate_month`(이동 수, 끝난 달만, 같은 사람 입금 확인 거절, 확인 뒤 수정 불가) · infra `partner_auth` 단위(비밀번호 규칙·임시 비밀번호) · api `partner_accounts_login_and_own_settlements`(발급 권한·아이디 규칙·중복, 토큰 분리, 임시 비밀번호 동안 막힘·규칙·다른 기기 끊김, 내 정산만·작성 중 숨김·다른 가맹점 404·내부 정보 없음·CSV, 직원 403, 초기화·정지로 끊김, 다른 가맹점 경로 404, 감사 로그) · api `partner_login_lock_and_logout`(5번 잠금·15분 뒤 풀림, 이 기기·모든 기기 로그아웃) · infra `partner_coupons` 단위(PIN 규칙·번호 정리) · infra `br45_lookup_redeem_with_staff_pin_and_cancel`(PIN 없음·약한 PIN·비밀번호 확인, 다른 가맹점·벤더 쿠폰 404, 틀린 PIN 남은 횟수, 사용 처리·재시도 같은 결과·이미 사용, 처리 직원 이름, 사용 내역·합계, 다른 직원 PIN으로 취소, 정산 들어간 쿠폰·다른 날 취소 거절, 쿠폰 이력·접근 로그) · infra `br103_partner_approve_reject_scope_and_contact_window`(목록 순서·상태·다른 가맹점 0건·404, 직원 승인 403, 승인·다시 승인 409, 거절 사유·환불·이력 사유, 마감 지남 APPROVAL_EXPIRED, 연락처 기간·원문 형식·열람 기록·이름 가림) · infra `br104_check_in_no_show_report_and_admin_decision`(체크인 날 전 거절, 체크인·다시 거절, 노쇼 신고·체크인 불가, 확인 대기는 이용 완료 건너뜀, 운영 확인 권한·확인 내용·확정 no_show·감사 로그, 노쇼 아님 → 바로 이용 완료) · infra `br102_partner_calendar_allotment_and_stop_sale`(다른 가맹점 404, 직원 403, BELOW_SOLD, 지난 날짜·요금 없는 날짜, 판매 중지·매진 날짜 견적 SOLD_OUT, 수정자 merchant) · infra `partner_bookings` 단위(달 범위·KST) · api `br107_owner_manages_staff_accounts`(직원 고정 역할·중복 아이디, 직원 403, 대표 자신 403·다른 가맹점 404, 정지 → 세션 401, 초기화 새 비밀번호, 기록 3건) · api `br113_notice_sse_list_and_ack`(SSE 첫 이벤트·다른 가맹점 안내는 안 옴·새 안내·확인 때 이벤트, 확인 안 한 것 오래된 순, 멱등 확인·확인자, 다른 가맹점 404, 토큰 없으면 401) · infra `br45_merchant_pin_lock_lookup_limit_and_blocked_states`(쿠폰 5번 잠금·다른 쿠폰은 됨, 가맹점 20번 잠금, 없는 번호 30번 조회 제한, 환불 중·만료·정지 가맹점 막힘) · infra `aftercare::br42_manual_holder_check_mode`(수동 모드 계좌 보기·기록·메모·권한, 이미 확인됨 409, 정산 계좌 확인 체크) · api `message_templates_and_terms_admin`(시드가 카탈로그를 덮고 모두 미리보기 통과, 법무 기록·변수·채널 오류, Cs 403, 판 올림·기록, 약관 과거 시각·저장소 sha·같은 판 409) · api `launch_check_lists_mock_and_local_setup`(권한, 가짜 연동·로컬 저장소 막힘, 템플릿 지우면 코드 표시) · infra `media_migrate`(미리 보기·복사·키 규칙 밖 건너뜀·이미 있음·충돌) · api `internal_metrics_require_token`(토큰 없음·틀림 404, 지표 이름) · api `housekeeping_deletes_only_expired_rows`(기간 지난 것만, dead 작업 유지, 다시 돌려도 0건) · `@yeogi/api` 32. 브라우저로 로그인(틀린 코드 오류) → 상품에 MMS 이미지 올리기 → 미리보기 → 새 템플릿에서 바코드를 80px로 줄이면 오류 → 저장·테스트 발송 → v1·v2 게시 → v1로 되돌리기, ops 계정은 게시·되돌리기 버튼이 막히는 것을 확인. 판매 중 상품의 발송 방식을 문자로 바꾸려면 테스트 발송 전·테스트 뒤 설정 변경 시 저장이 막히고, 테스트(LMS 문구 확인) 후 저장되는 것, 서핑 상품에 추가 이미지 2장·글·이미지·안내 상자를 저장하면 쇼핑몰 상세(모바일 폭)에 그대로 나오는 것을 확인. 판매 중 서핑 상품에 글을 더해 저장하면 "초안으로 저장"되고 고친 운영자는 확인 버튼이 막히며 쇼핑몰은 그대로, 다른 운영자가 초안 미리보기를 보고 "확인하고 반영"하면 쇼핑몰 상세에 나오는 것을 확인. 주문 목록을 5건씩 나누면 "1 / 5 쪽 · 총 21건"에서 다음 쪽으로 넘어가고(주소에 page=2), 없는 쪽에서는 "첫 쪽으로"가 나오는 것, 정산 합계 줄이 서버 합계로 나오는 것을 확인. 금칙어를 등록하면 같은 말(기호만 다른) 재등록이 막히고, 문구 확인과 상품 상세 저장에서 걸리는 것, 웹으로 산 바코드 쿠폰을 주문 목록 → 주문 상세 → 쿠폰 화면에서 찾아 사유를 적고 번호를 본 뒤 세 번 다시 보내면(MMS 이미지로 발송) 네 번째는 막히고, 쿠폰번호로도 찾아지는 것을 확인. 웹으로 산 바코드 쿠폰 페이지에서 '문자로 다시 받기'를 세 번 누르면 남은 횟수가 줄고 네 번째는 막히는 것, 어드민에서 링크를 재발급하면 이전 링크가 "새 링크가 문자로 발송됐어요"로 바뀌고 이력에 남는 것을 확인. 웹으로 산 쿠폰을 만료시킨 뒤 쿠폰 페이지 → 환불 신청(90%) → 예금주 불일치 안내 → 계좌 다시 입력 → 어드민 환불 목록에서 승인 → 계좌 보기 → 지급 완료 → 고객 화면 "환불금을 보냈어요"와 문자 M-08-account·M-08-bank를 확인. 지난달 사용된 서핑 쿠폰 2장으로 정산 생성(90,000원·수수료 10%·지급 81,000원) → 계좌가 없으면 확정 버튼이 막힘 → 가맹점 화면에서 예금주 불일치 오류 뒤 계좌 등록 → 확정 → 명세·이체 목록 CSV 내려받기 → 확정한 관리자는 지급 완료가 막히고 다른 재무 담당이 지급 완료하는 것을 확인. 지난달 벤더 쿠폰 매입 3건으로 「벤더·공급사 정산」을 만들고 정산서 CSV(금액 다름 1건·없는 건 1건, "12,500원" 표기)를 올리면 건별 대사가 다른 건부터 나오고, 사유 없이는 확정이 막히고, 확정한 재무는 지급 완료가 막히며 다른 관리자가 지급 완료(지급액 = 정산서 금액)하는 것, 항공 제휴 11월 보고를 기록한 사람은 입금 확인이 막히고 다른 관리자가 확인하는 것을 확인. 운영 계정으로 서핑 스쿨 가맹점 화면에서 대표 계정을 만들면 임시 비밀번호가 한 번 보이고, 휴대폰 크기 가맹점 어드민에서 대문자 아이디로 로그인 → 비밀번호 바꾸기(아이디 포함 거절) → 홈 최근 정산 81,000원 → 정산 목록·상세·명세 CSV 내려받기, 운영자가 정지하면 가맹점 화면이 "로그인이 끊겼어요"로 돌아가는 것을 확인. 웹으로 산 서핑 쿠폰 2장을 직원 계정(정산 메뉴 없음)으로 확인: PIN 없이 조회하면 "먼저 직원 PIN을 정해 주세요", 연속 숫자 PIN 거절 → PIN 저장 → 검사 숫자가 틀린 번호 오류 → 조회 결과 → 틀린 PIN "4번 더 틀리면…" → 사용 처리 → 완료 화면 시계가 1초씩 흐름 → 다시 조회하면 "이미 사용한 쿠폰"·처리 직원 → 사용 내역 2건 90,000원 → 틀린 PIN으로 취소 거절 → 취소하면 1건, 그 쿠폰은 다시 사용 가능, 홈에 오늘 사용 처리 합계. 웹으로 산 직접 계약 숙소 예약으로 휴대폰 크기 가맹점 화면 확인: 직원 홈에 승인 대기·오늘 체크인, 직원은 승인 대기 상세에 승인 버튼 없이 안내, 오늘 체크인 예약의 번호 보기(010-…)·체크인 처리·이력, 안 온 예약 노쇼 신고 → "운영팀 확인 중", 대표는 기타 사유 메모 없이 거절이 막히고 승인 → 확정, 객실 재고에서 팔린 날을 0실로 줄이면 "12월 20일은 이미 1실이 팔려…", 내일 판매 중지·5실 저장, 직원은 읽기 전용, 운영 어드민 「노쇼 신고」에서 확인 내용을 적고 확정하면 가맹점 상세가 "노쇼 확정 (운영팀)". 대표(휴대폰)와 직원(PC) 두 화면을 열어 두고 안내를 넣으면 두 화면에 바로 팝업(31ms), 하나 더 오면 "뒤에 1건 더", 대표가 확인하면 직원 화면도 다음 안내로 넘어가고 직원이 확인하면 두 화면 모두 닫힘(확인자 기록). 대표 「직원」에서 계정을 만들면 임시 비밀번호가 한 번 보이고, 직원을 정지하면 그 직원 화면이 로그인으로 돌아가는 것을 확인.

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
