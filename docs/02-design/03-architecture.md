# 03. 시스템 아키텍처

## 1. 구성도

```mermaid
flowchart TB
  subgraph Client["클라이언트"]
    SHOP["shop (React PWA)<br/>+ Capacitor 앱"]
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
    SOLAPI["솔라피<br/>(알림톡·LMS·MMS)"]
    VENDOR["쿠폰 벤더 API<br/>(기프티쇼 비즈 등)"]
    KAKAO["카카오 로그인 / 지도"]
    AFF["어필리에이트<br/>(Agoda 등, 링크만)"]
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
  API --> KAKAO
  SHOP -.->|외부 이동| AFF
```

**원칙**
- 외부 연동 중 **사용자가 응답을 기다려야 하는 것은 결제 승인뿐**이다. 나머지(발급, 발송, 취소 보상)는 모두 worker가 outbox를 통해 비동기로 처리한다. 그래서 벤더나 문자 발송사에 장애가 나도 결제와 주문은 영향을 받지 않는다.
- api와 worker는 **같은 Cargo workspace의 서로 다른 바이너리**다. 도메인 로직과 DB 접근 코드는 공유한다.

## 2. worker 작업 목록

| 종류 | 이름 | 주기·트리거 | 설명 |
|---|---|---|---|
| outbox | `coupon.issue` | 결제 확정 시 | 벤더 발급 또는 직접 쿠폰 활성화 → 링크 토큰 생성 → `notification.send` 적재 |
| outbox | `notification.send` | 발급, 재발송, 통지 시 | 솔라피 발송(알림톡 → LMS 대체) |
| outbox | `payment.cancel` | 청약철회, 발급 실패 시 | 토스 부분취소(멱등키 사용) |
| outbox | `vendor.cancel` / `vendor.extend` | 철회, 연장 시 | 벤더 API 호출 |
| 스케줄 | `orders.expire_pending` | 1분 | 미결제 주문 만료, 재고 복원 |
| 스케줄 | `notifications.reconcile` | 5분 | 접수 후 10분이 지나도 결과가 없는 메시지를 발송사에 조회 |
| 스케줄 | `coupons.expiry_notice` | 매일 10:00 KST | D-30, D-7, D-1 통지를 `expiry_notices`에 적재하고 발송 |
| 스케줄 | `coupons.expire` | 매일 00:05 KST | 만료일이 지난 `active` 쿠폰을 `expired`로 변경 |
| 스케줄 | `vendor.sync_catalog` | 매일 04:00 | 벤더 상품, 가격, 판매 중지 동기화 |
| 스케줄 | `vendor.sync_coupon_status` | 매일 03:00 | 활성 벤더 쿠폰의 사용 여부 동기화(BR-47) |
| 스케줄 | `pii.purge` | 매일 02:00 | 받는 분 번호 암호문과 지급 완료된 계좌 정보 파기 |
| 스케줄 | `reconcile.payments` | 매일 06:00 | 결제, 쿠폰, 취소 금액을 대사하고 불일치를 리포트 |

**outbox 처리 방식** — 아래 쿼리로 작업을 가져온다.

```sql
WITH job AS (
  SELECT id FROM outbox
  WHERE status = 'pending' AND next_run_at <= now()
  ORDER BY id FOR UPDATE SKIP LOCKED LIMIT 50)
UPDATE outbox o SET status = 'running', locked_until = now() + interval '5 min', attempts = attempts + 1
FROM job WHERE o.id = job.id RETURNING o.*;
```

- 성공하면 `done`으로 바꾼다.
- 실패하면 `pending`으로 되돌리고 `next_run_at = now() + 2^attempts × 30초(최대 1시간)`로 다시 예약한다.
- 시도 횟수가 상한을 넘으면 `dead`로 바꾼다.
- `locked_until`이 지난 `running` 작업은 워커가 죽은 것으로 보고 다시 `pending`으로 돌린다.
- 스케줄 작업은 PostgreSQL advisory lock으로 한 번에 한 인스턴스만 실행한다.

## 3. 저장소 구조

```
booking/
  server/                      # Cargo workspace
    Cargo.toml
    crates/
      domain/                  # 엔터티, 상태 머신, 업무 규칙(BR), 금액 계산. I/O 없음, 단위 테스트 집중
      infra/                   # sqlx 리포지토리, 암호화(AES-GCM/HMAC), 외부 클라이언트(toss/solapi/vendor)
      api/                     # axum 라우터, 인증, 검증, utoipa(OpenAPI) → bin: api
      worker/                  # outbox 소비자, 스케줄러 → bin: worker
    migrations/                # sqlx migrate (docs/02-design/schema.sql에서 시작)
  web/                         # pnpm workspace
    apps/shop/                 # 쇼핑·선물·쿠폰 페이지 (PWA + Capacitor)
    apps/partner/
    apps/admin/
    packages/ui/               # 공통 컴포넌트 (디자인 시스템)
    packages/tokens/           # 디자인 토큰 → Tailwind preset
    packages/api-client/       # OpenAPI로 생성한 클라이언트 (orval)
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
| ADR-08 | API 스펙은 **utoipa로 코드에서 생성 → orval로 TS 클라이언트 생성** | 서버와 클라이언트 타입이 어긋나지 않는다. CI에서 diff를 검사한다 | 스펙 먼저 작성 |
| ADR-09 | 웹은 **pnpm 모노레포에 앱 3개**, 공통 ui·tokens 패키지 | 디자인 시스템 하나로 세 앱을 만든다 | 앱별 저장소 |
| ADR-10 | 앱은 **PWA → Capacitor** (결정 D4) | 화면 코드를 한 벌만 유지한다 | React Native |
| ADR-11 | 인증: 회원·게스트는 **짧은 JWT(15~30분) + 회전형 refresh 쿠키**, 운영자는 **비밀번호 + TOTP 필수** | 게스트 토큰은 휴대폰 번호 범위로만 권한을 준다 | 서버 세션 |

## 5. 배포 (초안, 클라우드는 준비사항 E2에서 확정)

| 환경 | 구성 |
|---|---|
| local | docker-compose(postgres) + `cargo run` + `pnpm dev`. 외부 연동은 목(mock) 어댑터 사용 |
| staging | 토스·솔라피·벤더 테스트 키 사용. 운영과 같은 구성 |
| production | 서울 리전. api 2대 이상, worker 2대(작업 중복은 SKIP LOCKED와 advisory lock으로 방지). 관리형 PostgreSQL(일일 백업, PITR). 시크릿 매니저. CDN |

**관측성**
- 로그는 tracing으로 JSON 형식으로 남기고, 모든 로그에 request_id를 붙인다.
- 트레이스는 OpenTelemetry로 수집한다.
- 대시보드에 다음 지표를 둔다: 발송 성공률, outbox 적체량, dead 건수, 대사 불일치 건수.

## 6. 비기능 요구사항 반영

| 요구 | 설계 반영 |
|---|---|
| 데이터 정합성 | outbox(BR-20), 멱등키(BR-05, BR-21), 대사 배치, DB 제약(CHECK, UNIQUE, EXCLUDE) |
| 동시성 | 직접 상품 재고는 조건부 UPDATE(`stock >= n`)로 차감한다. 쿠폰 상태 변경은 `WHERE status = 기대상태` 조건을 붙인 갱신으로 처리한다(낙관적 전이) |
| 보안 | 쿠폰 링크 토큰은 해시로만 저장한다. 직원 확인 PIN에는 잠금을 건다. 운영자 계정은 TOTP와 감사 로그를 쓴다. CORS 허용 목록을 둔다. API 키 등 비밀값은 저장소 밖에 둔다. 인증, OTP, 재발송 API에는 요청 빈도 제한을 건다 |
| 개인정보 | 번호는 암호화·해시·마스킹 세 가지로 나눠 저장한다(ADR-05). 파기 배치를 돌린다(BR-52). 원문 열람은 감사 로그에 남긴다 |
| 성능 | 쿠폰 페이지는 정적 번들에 API 1회 호출로 그린다. 바코드는 클라이언트에서 렌더링한다(JsBarcode 등) |
| 가용성 | 외부 장애는 outbox가 흡수한다. 벤더가 장애일 때는 상품 판매를 일시 중지하는 스위치(어드민)를 쓴다 |
