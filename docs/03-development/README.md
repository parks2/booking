# ③ 개발

> 2026-12-17 착수. 스택(D10): 서버 **Rust**(axum 0.8, sqlx 0.8, utoipa 5) · DB **PostgreSQL 16** · 웹 **React**(Vite) · 앱 **React Native**(Expo SDK 58, Expo Router).
> 일정은 기획서 [§11 19주](../01-planning/02-service-plan.md#11-19주-개략-일정-d1-확정-개발자-4명-예약가맹점-어드민직접-계약-숙소-포함), 설계는 [docs/02-design](../02-design/README.md)을 따른다.

## 1. 저장소 구조

```
server/                      Cargo workspace
  crates/domain/             업무 규칙(BR)·상태 머신·금액 계산. I/O 없음, 단위 테스트
  crates/integrations/       외부 연동 어댑터 (결제·문자·쿠폰 벤더·예약 공급사). trait + mock + 실제 구현 + 계약 테스트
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

## 4. 외부 연동 호환 규칙

외부 업체는 업체가 바뀌거나 API 버전이 올라가도 업무 코드를 고치지 않도록 `integrations` 크레이트의 trait 뒤에만 둔다.

| 영역 | trait | 구현 | 고르는 방법 |
|---|---|---|---|
| 결제 | `PaymentGateway` (confirm·find_by_order·cancel) | `MockPayments`, `TossPayments`(v1) | `PAYMENT_PROVIDER=mock\|toss` |
| 문자·알림톡 | `Messenger` (prepare→send, lookup, upload_mms_image) | `MockMessenger`, `Solapi`(groups API) | `MESSAGING_PROVIDER=mock\|solapi` |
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
| 운영 어드민·가맹점 어드민 웹 골격 | ⬜ | D·C |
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
| 받는 분 쿠폰 페이지 `/g/{token}`(링크 재발급 410), 연장(BR-41, 벤더 성공 후 반영·5년 상한) | ✅ | 셀프 재발송·직원 PIN 사용은 이후 |
| 만료 배치(BR-51), 도달 결과 조회 동기화(청약철회 기산일 R-22) | ✅ | worker 1분 주기 |
| outbox 토픽 7개 처리기 모두 연결 (coupon.issue · notification.send · payment.cancel · vendor.cancel · vendor.extend · booking.create · supplier.cancel) | ✅ | |
| MMS 바코드 렌더러 `mms_render` | ✅ | 아래 「바코드 렌더러」 |
| 만료 후 환불(BR-42: 계좌·예금주 확인·승인자≠지급자), 탈퇴·양수인 환불(BR-43), 만료 통지(BR-50) | ⬜ | 예금주 조회 업체·법률 확인 후 |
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
| 상품 이미지 합성 (`products.mms_image_key`) | ⬜ | 객체 저장소 붙을 때. 지금은 브랜드 이름 자리 표시 |
| 관리자 생성기 화면·API (`/mms-templates` 미리보기·테스트 발송·게시) | ⬜ | 운영 어드민 구간 |
| MMS 도달 실패 시 SMS 재적재 (`…:sms` dedupe) | ⬜ | 솔라피 도달 웹훅과 같이 |

개발 도구: `cargo run -p mms_render --example preview -- <폴더> [코드]`(프리셋 × 형식 6장), `--example preset_json -- image_top`(레이아웃 JSON), `--example scan -- <이미지>`(바코드 읽기). 로컬 worker에 `MOCK_MMS_DIR=<폴더>`를 주면 mock 발송기가 업로드된 JPG를 저장한다.

테스트: `mms_render` 5 (프리셋 3 × CODE128·QR × 코드 3개를 합성 후 rxing으로 다시 읽기, cover 맞춤, 검사, 말줄임, 도우미) · infra `f812_barcode_mms_and_fallbacks` (MMS·이미지 업로드, 페이지 바코드 형식, 업로드 일시 장애 재시도, 업로드 거절·깨진 템플릿 → SMS) · `@yeogi/api` 25. 브라우저로 바코드 상품 구매 → worker가 보낸 MMS 이미지와 쿠폰 페이지 화면(CODE128·QR)을 각각 스캔해 같은 쿠폰번호가 나오는 것을 확인.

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
