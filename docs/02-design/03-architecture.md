# 03. 시스템 아키텍처

> **v1.4 (개발 착수, D10)**: 앱은 Capacitor 대신 **React Native(Expo)**. 웹(React)과 앱이 API 클라이언트·데이터 훅·디자인 토큰을 공유한다. 저장소 구조와 ADR-08·10 갱신. 개발 안내: [docs/03-development](../03-development/README.md).

> **v1.3**: 가맹점 어드민·직접 계약 숙소·가맹점 안내(Postgres LISTEN/NOTIFY + SSE 실시간 팝업) — [08-partner-admin.md §5](08-partner-admin.md).
> **v1.3**: 쿠폰 발송 방식 3가지(D8) — `notification.send`가 방식별로 알림톡/LMS 또는 MMS/SMS로 보내고, MMS 이미지는 worker가 발송 시점에 합성한다(저장 안 함). 렌더러(`mms_render` 모듈)는 어드민 미리보기와 worker가 같은 코드를 써서 미리보기와 실제 발송이 같다(F-812). 상품 이미지 저장용 객체 저장소 추가
> **v1.2**: 예약 1단계 포함(D6) — 공급사 어댑터(ONDA·렌터카), 예약 outbox 토픽, 공급사 대사·이용 안내 스케줄, 공급사 웹훅. 상세 [07-booking.md](07-booking.md).
> **v1.1**: 설계 검토 반영 — 결제 복구(R-01), outbox 펜싱·토픽 정책(R-09), 환불 체인(R-03), 벤더 동기화 확대(R-04·15), 파기 작업(R-05), 범위 조정(OTel 제외, 벤더 mock).

## 1. 구성도

```mermaid
flowchart TB
  subgraph Client["클라이언트"]
    SHOP["shop 웹 (React)<br/>+ 앱 (React Native·Expo)"]
    PARTNER["partner (React)"]
    ADMIN["admin (React)"]
  end

  subgraph Edge["엣지"]
    CDN["CDN + 정적 호스팅<br/>(웹 번들)"]
    LB["로드밸런서 (TLS)"]
  end

  subgraph App["애플리케이션 (Rust)"]
    API["api 바이너리 (axum)<br/>/api/v1 · /api/partner/v1 · /api/admin/v1 · /webhooks"]
    WORKER["worker 바이너리<br/>outbox 소비자 + 스케줄러"]
  end

  DB[("PostgreSQL 16")]

  subgraph Ext["외부 서비스"]
    TOSS["토스페이먼츠"]
    SOLAPI["솔라피<br/>(알림톡·LMS·MMS·SMS)"]
    VENDOR["쿠폰 벤더 API<br/>(기프티쇼 비즈 등)"]
    KAKAO["카카오 로그인 / 지도"]
    SUP["숙소·렌터카 공급사<br/>(ONDA, 제주 렌터카)"]
    AFF["어필리에이트<br/>(항공·해외 숙소, 링크만)"]
  end

  SHOP & PARTNER & ADMIN --> CDN
  SHOP & PARTNER & ADMIN -->|REST/JSON| LB --> API
  SHOP -->|결제창| TOSS
  API -->|승인·취소·조회| TOSS
  TOSS -->|웹훅| LB
  SOLAPI -->|발송 결과 웹훅| LB
  API <--> DB
  WORKER <--> DB
  WORKER -->|발급·취소·연장·상태조회| VENDOR
  WORKER -->|발송·결과조회| SOLAPI
  WORKER -->|부분취소| TOSS
  API -->|검색·견적| SUP
  WORKER -->|예약·취소·상태조회| SUP
  SUP -->|예약 변경 웹훅| LB
  API --> KAKAO
  SHOP -.->|외부 이동| AFF
```

**원칙**
- 외부 연동 중 **사용자가 응답을 기다려야 하는 것은 결제 승인과 환불 신청·승인 때의 벤더 상태 조회뿐**이다. 나머지(발급, 발송, 취소 보상)는 모두 worker가 outbox를 통해 비동기로 처리한다. 그래서 벤더나 문자 발송사에 장애가 나도 결제와 주문은 영향을 받지 않는다.
- api와 worker는 **같은 Cargo workspace의 서로 다른 바이너리**다. 도메인 로직과 DB 접근 코드는 공유한다.

## 2. worker 작업 목록

| 종류 | 이름 | 주기·트리거 | 설명 |
|---|---|---|---|
| outbox | `coupon.issue` | 결제 확정 시 | 벤더 발급 또는 직접 쿠폰 활성화 → `notification.send` 적재 (링크 토큰은 발송 시 계산) |
| outbox | `notification.send` | 발급, 재발송, 통지 시 | `sending` + 요청 ID 커밋 → 쿠폰의 `delivery_mode`에 따라 발송. `link`: 알림톡 → LMS 대체. `text_code`: LMS(이미지·URL 없음) → SMS 대체. `mms_image`: 쿠폰번호로 바코드 생성(`barcoders`·`qrcode` 크레이트) → 상품 템플릿의 게시 버전대로 상품 이미지(객체 저장소)·텍스트와 메모리에서 합성(`image`·`ab_glyph`, Noto Sans KR 내장, JPG) → 솔라피 파일 업로드 → MMS. 도달 실패 시 SMS 알림을 새 dedupe 키(`…:sms`)로 적재 (BR-25) |
| outbox | `vendor.cancel` | 철회·환불 시 | 벤더 취소. **성공 핸들러만** `payment.cancel`을 적재한다 |
| outbox | `payment.cancel` | 벤더 취소 성공, 직접 쿠폰 철회, 발급 실패 시 | `payments` 행 `FOR UPDATE` → 토스 부분취소(`refunds.pg_idempotency_key`) → 원장 기록 |
| outbox | `booking.create` | 결제 확정 시 (예약 품목) | 공급사 예약(멱등키 = booking id). 타임아웃이면 `find_by_ref`로 먼저 조회. 확정 → 원장 `vendor_cost`, M-12 |
| outbox | `supplier.cancel` | 예약 취소·공급사 확인 후 | 공급사 취소. **성공 핸들러만** `payment.cancel`을 적재 |
| outbox | `vendor.extend` | 연장 시 | 벤더 연장 → 성공하면 `valid_until` 반영, 만료 통지 재예약 |
| 스케줄 | `payments.recover` | 1분 | 1분 넘게 `confirming`인 결제에 `recover_payment` 실행 |
| 스케줄 | `orders.expire_pending` | 1분 | 미결제 주문 만료(**PG 조회 후**), 재고 복원 |
| 스케줄 | `bookings.watch_pending` | 1분 | 5분 넘게 `booking`이면 고객 화면 '확인 중', 30분이면 `needs_review` |
| 스케줄 | `bookings.complete` | 매일 00:10 KST | 체크아웃(반납) 지난 확정 예약 → `completed` |
| 스케줄 | `bookings.d1_notice` | 매일 18:00 KST | 다음 날 체크인·대여 예약에 M-15 |
| 스케줄 | `suppliers.reconcile` | 매일 04:30 | 30일 안의 확정 예약을 공급사에 조회해 공급사 쪽 취소·변경 감지(S12) |
| 스케줄 | `refunds.sla_alert` | 매시 | 철회 접수 후 2영업일이 지난 미완료 환불을 운영자 큐에 경보 |
| 스케줄 | `notifications.reconcile` | 5분 | 접수 후 10분이 지나도 결과가 없는 메시지를 발송사에 조회 |
| 스케줄 | `coupons.expiry_notice` | 매일 10:00 KST (+ 15:00 재시도) | 범위 조회로 밀린 회차까지 `expiry_notices`에 적재(마지막 회차만). 받는 분은 쿠폰 단위, 구매자는 선물 주문 단위, `phone_hash` 중복 제거, 실패는 최대 3번, 08~21시만. **`app_settings.expiry_notice`(어드민 설정)로 전체·대상·회차를 끈다** |
| 스케줄 | `coupons.expire` | 매일 00:05 KST | 만료일이 지난 `active` 쿠폰을 `expired`로 변경 |
| 스케줄 | `vendor.sync_catalog` | 매일 04:00 | 벤더 상품, 가격, 판매 중지 동기화 |
| 스케줄 | `vendor.sync_coupon_status` | 매일 03:00 + 요청 시 | `active`, `expired`, `refund_pending` 벤더 쿠폰 동기화. 쿠폰 페이지에서 5분 TTL이 지나면 비동기 갱신(BR-47) |
| 스케줄 | `pii.purge` | 매일 02:00 | 04 §4 매트릭스에 따라 파기(받는 분·비회원 구매자 번호, 지급 완료 계좌, B2B 행, 알림 변수, 멱등 응답, 웹훅 원문) |
| 스케줄 | `reconcile.payments` | 매일 06:00 | **원장 기준**으로 토스 거래 내역, 쿠폰, 환불을 대사. 어드민 밖에서 일어난 취소(웹훅)는 불일치로 표시 |
| 스케줄 | `ledger.liability_report` | 매월 1일 | 전월 말 미사용 잔액(부채) 리포트 생성(BR-56) |

**outbox 처리 방식** — 아래 쿼리로 작업을 가져온다.

```sql
WITH job AS (
  SELECT id FROM outbox
  WHERE status = 'pending' AND next_run_at <= now()
  ORDER BY id FOR UPDATE SKIP LOCKED LIMIT 50)
UPDATE outbox o SET status = 'running', locked_until = now() + interval '5 min', attempts = attempts + 1
FROM job WHERE o.id = job.id RETURNING o.*;
```

- 성공하면 `UPDATE outbox SET status='done' WHERE id=$1 AND attempts=$2 AND status='running'`으로 바꾼다. **영향받은 행이 0이면** 잠금이 만료돼 다른 워커가 가져간 것이므로 결과를 버린다(펜싱, R-09). 외부 호출은 모두 멱등키를 쓰므로 두 번 실행돼도 안전하다.
- 실패하면 `pending`으로 되돌리고 `next_run_at = now() + 2^attempts × 30초(최대 1시간)`로 다시 예약한다.
- 시도 횟수가 토픽의 `max_attempts`를 넘으면 `dead`로 바꾸고 `on_dead`를 실행한다.
- payload에는 ID만 담는다(번호, 쿠폰번호, 토큰 없음).
- `locked_until`이 지난 `running` 작업은 워커가 죽은 것으로 보고 다시 `pending`으로 돌린다.
- 스케줄 작업은 PostgreSQL advisory lock으로 한 번에 한 인스턴스만 실행한다.

**토픽별 정책** (`max_attempts`는 DB 기본값 없이 적재할 때 반드시 넣는다)

| 토픽 | max_attempts | on_dead |
|---|---|---|
| `coupon.issue` | 8 (~1시간) | 쿠폰 `issue_failed` → `refunds(issue_failed)` → `payment.cancel` 적재 → 구매자 알림 |
| `notification.send` | 3 | 알림 `failed` → 운영자 발송 실패 큐 |
| `vendor.cancel` | 6 | `refunds.vendor_cancel=failed_error`, `status=needs_review` |
| `payment.cancel` | 8 | `refunds.status=needs_review` + 긴급 경보(돈이 안 나간 상태) |
| `vendor.extend` | 6 | `coupon_extensions.status=rejected` → 요청자에게 실패 안내 |
| `booking.create` | 6 (~15분) | 예약 `failed` → `refunds(booking_failed)` → `payment.cancel` → M-13 (공급사가 늦게 확정했을 가능성 때문에 dead 직전 `find_by_ref` 한 번 더) |
| `supplier.cancel` | 6 | `refunds.status=needs_review`, 예약 `needs_review` |

**결제 복구 함수 `recover_payment(orderNo)`** (R-01, 시퀀스 S9)

```
BEGIN; SELECT … FROM orders WHERE order_no=$1 FOR UPDATE;
  payments.status가 confirming이 아니면 → 끝 (이미 처리됨)
  토스 GET /v1/payments/orders/{orderNo} 조회
    DONE      → payments=approved, orders=paid, coupons(issuing)·outbox·원장(sale) 생성 (S1 후반부와 같은 코드)
    미승인/만료 → payments=failed, orders=payment_failed, 재고 복원
    조회 실패  → 그대로 두고 다음 주기에 재시도 (30분 넘으면 운영자 경보)
COMMIT;
```

호출하는 곳: ① confirm API가 타임아웃·5xx를 받았을 때 ② 토스 웹훅 ③ `payments.recover`·`orders.expire_pending` 배치.

## 3. 저장소 구조

```
booking/
  server/                      # Cargo workspace
    Cargo.toml
    crates/
      domain/                  # 엔터티, 상태 머신, 업무 규칙(BR), 금액 계산. I/O 없음, 단위 테스트 집중
      infra/                   # sqlx 리포지토리, 암호화(AES-GCM/HMAC), 외부 클라이언트(toss/solapi/vendor/suppliers: onda, jeju_car, mock)
      api/                     # axum 라우터, 인증, 검증, utoipa(OpenAPI) → bin: api
      worker/                  # outbox 소비자, 스케줄러 → bin: worker
    migrations/                # sqlx migrate (docs/02-design/schema.sql에서 시작)
    seeds/dev.sql              # 로컬 샘플 데이터
  client/                      # pnpm workspace (node-linker=hoisted — Metro 호환)
    apps/shop/                 # 쇼핑몰 웹 (React + Vite)
    apps/mobile/               # 쇼핑몰 앱 (React Native + Expo Router) — iOS·Android
    apps/partner/              # 가맹점 어드민 웹 (S5~)
    apps/admin/                # 운영 어드민 웹 (S3~)
    packages/tokens/           # 디자인 토큰 (웹 CSS 변수 · 앱 StyleSheet 공용)
    packages/api/              # OpenAPI 타입 + fetch 클라이언트 + react-query 훅 (웹·앱 공용)
  design/                      # 디자인 소스
  docs/
  docker-compose.yml           # 로컬: postgres
  .github/workflows/ci.yml
```

## 4. 기술 결정 기록 (ADR 요약)

| # | 결정 | 이유 | 다른 선택지 |
|---|---|---|---|
| ADR-01 | 웹 프레임워크는 **axum 0.8** | tokio·tower 생태계를 쓰고 사실상 표준이다 | actix-web |
| ADR-02 | DB 접근은 **sqlx(컴파일 타임 쿼리 검증)**, ORM은 쓰지 않음 | `FOR UPDATE SKIP LOCKED`, EXCLUDE, 부분 인덱스 같은 PostgreSQL 기능을 그대로 쓸 수 있다 | SeaORM, diesel |
| ADR-03 | 작업 큐는 **PostgreSQL outbox 테이블** | 상태 변경과 작업 적재를 한 트랜잭션에 묶을 수 있고, 인프라를 늘리지 않아도 된다 | Redis, SQS, apalis |
| ADR-04 | 기본 키는 **UUIDv7** | 시간순으로 정렬돼 인덱스 지역성이 좋고, 외부에 노출해도 순번을 추측할 수 없다 | bigserial |
| ADR-05 | 개인정보는 **앱 레벨 AES-256-GCM + HMAC 검색 해시** | DB가 유출돼도 원문이 드러나지 않고, 파기는 암호문만 지우면 된다. 키는 시크릿 매니저에 두고 회전할 수 있게 key id를 함께 저장한다 | pgcrypto (키가 DB 세션에 노출됨) |
| ADR-06 | 금액은 **i64 원 단위**, 비율은 bps(정수) | 부동소수 오차를 없앤다 | NUMERIC |
| ADR-07 | PG·벤더·솔라피 클라이언트는 **reqwest로 직접 구현** | 공식 Rust SDK가 없고 REST API가 단순하다 | 커뮤니티 크레이트 |
| ADR-08 | API 스펙은 **utoipa로 코드에서 생성 → openapi-typescript로 TS 타입 생성, openapi-fetch로 호출** (v1.4: orval 대신. React Native에서도 그대로 동작하고 생성 코드가 타입뿐이다) | 서버와 클라이언트 타입이 어긋나지 않는다. CI에서 diff를 검사한다 | 스펙 먼저 작성, orval |
| ADR-09 | 클라이언트는 **pnpm 모노레포 하나**: 웹 3개(shop·partner·admin) + 앱 1개(mobile), 공통 tokens·api 패키지 | 디자인 토큰·API 타입·데이터 훅을 웹과 앱이 함께 쓴다 | 앱별 저장소 |
| ADR-10 | 앱은 **React Native(Expo, Expo Router)** (D10, 2026-12-17 — D4의 Capacitor를 대체) | 네이티브 화면·제스처 품질, 푸시·보안 저장소·카메라(가맹점 스캔 확장)를 표준 모듈로 쓴다. 화면 코드는 웹과 따로지만 데이터 계층(api·훅)과 토큰은 공유한다 | Capacitor(화면 한 벌), Flutter |
| ADR-11 | 인증: 회원·게스트는 **짧은 JWT(15~30분) + 회전형 refresh 쿠키**, 운영자는 **비밀번호 + TOTP 필수** | 게스트 토큰은 휴대폰 번호 범위로만 권한을 준다 | 서버 세션 |

## 5. 배포 (초안, 클라우드는 준비사항 E2에서 확정)

| 환경 | 구성 |
|---|---|
| local | docker-compose(postgres) + `cargo run` + `pnpm dev`. 외부 연동은 목(mock) 어댑터 사용. **벤더는 9주차까지 mock 어댑터로 개발**한다(계약 4~8주) |
| staging | 토스·솔라피·벤더 테스트 키 사용. 운영과 같은 구성 |
| production | **자체 서버(2026-12-20, 하루 주문 1만 건 기준), 단계적**: 1단계 사무실 서버실 단일 서버(nginx·api·worker·웹·MinIO·PostgreSQL 16·모니터링) + 사무실 백업 장비·클라우드에 pgBackRest(WAL 1분, 4주 시점 복구) → 2단계 IDC 서버 2대(서로 대기, keepalived 가상 IP) → 필요 시 역할 분리(앞단 2·앱 2·DB 2·운영 1). 설정은 IP 대신 이름(`*.booking.internal`)이라 단계가 바뀌어도 주소만 바꾼다. worker 중복은 SKIP LOCKED와 advisory lock으로 방지. [사양 검토](../03-development/self-hosted-spec.md), [사무실 서버실](../03-development/office-server-room.md), [설정](../../deploy/self-hosted/README.md), [IDC 이전](../../deploy/self-hosted/IDC-MOVE.md) |

**관측성**
- 로그는 tracing으로 JSON 형식으로 남기고, 모든 로그에 request_id를 붙인다.
- 트레이스(OpenTelemetry)는 1차 범위에서 뺐다. request_id와 outbox id를 로그에 남겨 추적한다.
- 암호 키 회전은 1차에 자동화하지 않고 **수동 절차서**(key id를 올리고 재암호화 배치 실행)로 대신한다.
- 대시보드에 다음 지표를 둔다: 발송 성공률, outbox 적체량, dead 건수, 대사 불일치 건수.

## 6. 비기능 요구사항 반영

| 요구 | 설계 반영 |
|---|---|
| 데이터 정합성 | outbox(BR-20) + 펜싱, 결제 복구(BR-07), 멱등키(BR-05, BR-21, principal 포함), 원장 기준 대사, DB 제약(CHECK, UNIQUE, EXCLUDE, 금액 합계 트리거, append-only 트리거) — 25개 시나리오를 [schema_checks.sql](schema_checks.sql)로 검증 |
| 동시성 | 직접 상품 재고는 조건부 UPDATE(`stock >= n`)로 차감한다. 쿠폰 상태 변경은 `WHERE status = 기대상태` 조건을 붙인 갱신으로 처리한다(낙관적 전이) |
| 보안 | 쿠폰 링크 토큰은 HMAC으로 계산하고 저장하지 않는다(BR-24). 직원별 PIN에 쿠폰·가맹점 두 단위 잠금을 건다(BR-45). PG 취소는 어드민에서만 한다. 운영자 계정은 TOTP(재사용 거절)와 감사 로그를 쓰고, 토큰은 서버 세션과 묶어 로그아웃·모든 기기 로그아웃·유휴 60분·8시간이면 끊는다. CORS 허용 목록을 둔다. API 응답에 보안 헤더(nosniff·프레임 금지·CSP·no-store, 운영은 HSTS), 어드민 웹은 빌드 CSP(`script-src 'self'`). 올린 사진은 메타데이터를 빼고 저장한다. 실행 환경은 `APP_ENV` 필수([배포 점검표](../03-development/deploy-checklist.md)). API 키 등 비밀값은 저장소 밖에 둔다. 인증, OTP, 재발송 API에는 요청 빈도 제한을 건다. 클라이언트 IP는 `TRUSTED_PROXY_HOPS`(앞단 프록시 수)만큼만 `X-Forwarded-For`를 믿고, 0이면 연결 주소를 쓴다 — 로드밸런서 뒤에 둘 때 반드시 맞춘다 |
| 개인정보 | 번호는 암호화·해시·마스킹 세 가지로 나눠 저장한다(ADR-05). 암호문은 모두 NULL 허용이고 파기 매트릭스(04 §4)에 따라 지운다. 원문 열람은 감사 로그에, 가맹점 조회는 접근 로그에 남긴다(append-only) |
| 성능 | 쿠폰 페이지는 정적 번들에 API 1회 호출로 그린다. 바코드는 클라이언트에서 렌더링한다(JsBarcode 등) |
| 가용성 | 외부 장애는 outbox가 흡수한다. 벤더가 장애일 때는 상품 판매를 일시 중지하는 스위치(어드민)를 쓴다 |

## 7. 앱(React Native) 고려 (R-30)

> v1.4: Capacitor 대신 React Native. 아래 항목은 그대로 적용한다. 앱은 브라우저가 아니라 CORS와 관계없고, API 주소는 `EXPO_PUBLIC_API_URL`로 준다.

- 화면 코드는 같고, 앱 셸만 추가한다. 앱 링크 대상에서 `/g/*`를 제외한다.
- 결제창이 카드사·은행 앱을 열 수 있도록 외부 scheme 허용 목록을 앱 설정에 둔다. 결제 후 복귀는 `confirming` 화면(02 §2)이 받는다.
- 인증 토큰은 앱에서 보안 저장소(Keychain/Keystore)에 둔다. refresh 쿠키를 쓸 수 없는 환경이므로 앱 전용 refresh 엔드포인트를 둔다.
- 스토어 심사용으로 "실물 서비스 이용권 판매라 인앱결제 대상 아님" 근거를 정리한다.
