# 04. 데이터 모델 (ERD)

> 전체 DDL: [schema.sql](schema.sql) — PostgreSQL 16.15에서 적용을 검증했습니다(테이블 34개, 2026-12-15).

## 1. ERD (핵심 엔터티)

```mermaid
erDiagram
  users ||--o{ orders : "회원 주문"
  orders ||--|{ order_items : contains
  orders ||--|{ order_recipients : "받는 분 1~50"
  orders ||--o| message_cards : "카드 1장"
  orders ||--o| payments : pays
  payments ||--o{ payment_cancellations : "부분취소"
  order_items ||--|{ coupons : issues
  order_recipients ||--|{ coupons : receives
  products ||--o{ order_items : ""
  products }o--|| categories : ""
  products }o--o| vendors : "source=vendor"
  products }o--o| merchants : "source=direct"
  products }o--o| regions : ""
  merchants ||--o{ merchant_users : ""
  coupons ||--o{ coupon_events : "상태 이력"
  coupons ||--o{ coupon_extensions : "연장"
  coupons ||--o{ expiry_notices : "만료 통지"
  coupons ||--o{ refund_requests : "환불"
  coupons ||--o{ notifications : "발송"
  message_templates ||--o{ notifications : ""
  merchants ||--o{ merchant_settlements : ""
  merchant_settlements ||--|{ merchant_settlement_items : ""
  coupons ||--o| merchant_settlement_items : "1회만 정산"
  b2b_clients ||--o{ orders : "channel=b2b"
  terms ||--o{ term_agreements : ""
  orders ||--o{ term_agreements : ""

  orders {
    uuid id PK
    text order_no UK "PG orderId"
    text channel "b2c | b2b"
    text purpose "self | gift"
    bigint total "= subtotal - discount"
    bigint refunded_total
    text status
    timestamptz payment_due_at "30분"
  }
  coupons {
    uuid id PK
    text source "vendor | direct"
    bigint paid_amount "환불 기준"
    bytea code_enc "쿠폰번호(암호화)"
    bytea code_hash UK
    bytea link_token_hash UK "/g/:token"
    text status
    date valid_until
    int resend_count "≤5"
  }
  products {
    uuid id PK
    text source
    text kind "exchange | voucher"
    bigint sale_price
    int valid_days ">=90"
    int stock "direct 재고"
  }
  notifications {
    uuid id PK
    text dedupe_key UK
    text channel_used "alimtalk | lms | mms"
    text status
  }
```

그 밖의 테이블(다이어그램에서는 생략): `phone_verifications`, `curations`/`curation_items`, `payment_webhook_events`, `outbox`, `idempotency_keys`, `admin_users`, `admin_audit_logs`, `affiliate_clicks`

## 2. 테이블 그룹

| 그룹 | 테이블 | 비고 |
|---|---|---|
| 회원·인증 | users, phone_verifications, terms, term_agreements | 비회원은 users 행 없이 `phone_hash`로 주문과 연결 |
| 상품 | vendors, regions, merchants, merchant_users, categories, products, curations, curation_items | 벤더 상품과 직접 상품을 한 테이블에서 `source`로 구분 |
| B2B | b2b_clients | 캠페인은 `orders.channel='b2b'` 주문으로 표현 |
| 주문·결제 | orders, order_items, message_cards, order_recipients, payments, payment_cancellations, payment_webhook_events | |
| 쿠폰 | coupons, coupon_events, coupon_extensions, expiry_notices, refund_requests | |
| 발송 | message_templates, notifications | |
| 비동기 | outbox, idempotency_keys | |
| 정산 | merchant_settlements, merchant_settlement_items | |
| 운영 | admin_users, admin_audit_logs, affiliate_clicks | |

## 3. 규칙을 DB 제약으로 보장한 부분

애플리케이션에 버그가 있어도 DB가 마지막으로 막아 주는 장치다. 아래 항목은 모두 실제 DB에 넣어 보고 막히는 것을 확인했다.

| 규칙 | 제약 | 검증 결과 |
|---|---|---|
| 직접 계약 상품은 이용권만 가능(금액권 자체 발행 금지) | `products` CHECK: `source='direct' → kind='voucher'` | ✅ 차단 |
| 유효기간 90일 이상 | `products.valid_days >= 90` | ✅ 차단 |
| 주문 총액 일치 | `orders` CHECK: `total = subtotal - discount` | ✅ 차단 |
| B2B 주문에는 고객사 필수 | `orders` CHECK: `(channel='b2b') = (b2b_client_id IS NOT NULL)` | ✅ 차단 |
| 정산 기간 중복 금지 | `merchant_settlements` EXCLUDE(gist, daterange) | ✅ 차단 |
| 재발송 누적 5회 | `coupons.resend_count <= 5` | ✅ 차단 |
| 쿠폰당 진행 중인 환불 1건 | 부분 UNIQUE 인덱스 `refund_requests_open_uidx` | ✅ 차단 |
| 쿠폰은 한 번만 정산 | `merchant_settlement_items.coupon_id` UNIQUE | – |
| 같은 메시지 중복 발송 금지 | `notifications.dedupe_key` UNIQUE | – |
| 만료 통지 회차당 1회 | `expiry_notices` PK(coupon, valid_until, seq, audience) | – |
| 벤더 발급 멱등 | `coupons.vendor_tr_id` UNIQUE | – |
| 웹훅 중복 수신 무시 | `payment_webhook_events` UNIQUE(provider, event_key) | – |
| 취소 금액은 결제 금액 이하 | `payments.cancelled_amount <= amount`, `orders.refunded_total <= total` | – |

## 4. 개인정보 저장 방식 (ADR-05)

| 데이터 | 저장 형태 | 용도 | 파기 |
|---|---|---|---|
| 구매자·받는 분 휴대폰 | `*_enc`(AES-256-GCM), `*_hash`(HMAC-SHA256), `*_masked`(010-****-1234) | 발송: enc · 조회와 중복 검사: hash · 화면 표시: masked | enc만 N일 뒤 NULL로 지움(BR-52) |
| 쿠폰번호 | `code_enc`, `code_hash` | 화면 표시, 가맹점 조회 | 거래기록이라 5년 보존 |
| 쿠폰 링크 토큰 | `link_token_hash`(SHA-256)만 저장 | URL 검증 | 원문은 저장하지 않음 |
| 환불 계좌 | `account_enc` | 지급 | 지급 완료 뒤 파기 |
| OTP 코드 | `code_hash` | 검증 | 3분 뒤 무효 |

암호문 앞에는 1바이트 key id를 붙여 키를 교체(회전)할 수 있게 한다.

## 5. 2단계(예약 통합)를 위한 확장 여지

- `orders`와 `payments`는 쿠폰과 예약이 같이 쓰는 구조다. `order_items`에 `item_type`을 추가하고, 예약은 별도의 `bookings` 테이블로 확장한다.
- 객실과 차량의 기간 중복은 이미 켜 둔 `btree_gist` 확장으로 막는다. 예: `EXCLUDE (room_id WITH =, daterange WITH &&)`
- 공급사가 여럿인 예약은 `booking_saga_steps` 테이블과 outbox 토픽(`booking.*`)으로 단계별 처리와 실패 시 보상을 구현한다.
