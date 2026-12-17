# 04. 데이터 모델 (ERD)

> 전체 DDL: [schema.sql](schema.sql) v1.3 — PostgreSQL 16에서 적용을 검증했습니다(테이블 49개, 제약 시나리오 **68/68 통과**, 2026-12-17).
> v1.3: 직접 계약 숙소·가맹점 안내 5개 테이블(`room_types`, `room_rates`, `partner_contacts`, `partner_notify_settings`, `partner_notices`) — [08-partner-admin.md](08-partner-admin.md). `suppliers.mode` `direct`, `bookings` `awaiting_approval`, `orders.channel` `assisted`
> v1.3: 쿠폰 발송 방식 3가지(D8, `link`·`mms_image`·`text_code`), 상품 상세페이지 칸(`summary`, `gallery`, `detail_blocks`, `disclosure`, 판매 기간, 구매 한도, 판매 시작 조건 시각) — `products.delivery_mode`·`mms_image_key`, `coupons.delivery_mode`(발급 시 고정), `b2b_campaigns.delivery_mode`, `message_templates.channel`에 `mms` 추가. 바코드 이미지 생성기(F-812): `mms_image_templates`, `mms_image_template_versions`(append-only), `products.mms_template_id`·`mms_display_name`(제휴 상품명)·`mms_usage_place`, `vendors.barcode_format`·`default_mms_template_id`
> v1.2: 예약 테이블 5개(`suppliers`, `booking_quotes`, `bookings`, `booking_events`, `supplier_webhook_events`) 추가, `order_items.item_type`, `refunds.booking_id`, `ledger_entries.booking_id`, 금액 합계 트리거에 예약 포함. 상세 [07-booking.md](07-booking.md) §6.
> v1.0 대비: `refunds`(PG 취소·계좌 환불 통합), `ledger_entries`, `b2b_campaigns`/`b2b_campaign_rows`, `merchant_access_logs` 추가. `payment_cancellations`, `refund_requests` 제거.

## 1. ERD (핵심 엔터티)

```mermaid
erDiagram
  users ||--o{ orders : "회원 주문"
  orders ||--|{ order_items : contains
  orders ||--|{ order_recipients : "받는 분 1~50"
  orders ||--o| message_cards : "카드 1장"
  orders ||--o| payments : pays
  order_items ||--|{ coupons : issues
  order_recipients ||--|{ coupons : receives
  products ||--o{ order_items : ""
  products }o--|| categories : ""
  products }o--o| vendors : "source=vendor"
  products }o--o| merchants : "source=direct"
  products }o--o| regions : ""
  merchants ||--o{ merchant_users : "직원별 PIN"
  coupons ||--o{ coupon_events : "상태 이력 (append-only)"
  coupons ||--o{ coupon_extensions : "연장 (pending 1건)"
  coupons ||--o{ expiry_notices : "받는 분 통지"
  orders ||--o{ expiry_notices : "구매자 통지 (주문 단위)"
  coupons ||--o{ refunds : "철회·환불 (진행 중 1건)"
  payments ||--o{ refunds : "PG 취소"
  orders ||--o{ ledger_entries : "금전 원장 (append-only)"
  coupons ||--o{ ledger_entries : ""
  coupons ||--o{ notifications : "발송"
  message_templates ||--o{ notifications : ""
  merchants ||--o{ merchant_settlements : ""
  merchant_settlements ||--|{ merchant_settlement_items : ""
  coupons ||--o| merchant_settlement_items : "1회만 정산"
  merchants ||--o{ merchant_access_logs : "조회·사용 기록"
  b2b_clients ||--o{ b2b_campaigns : "선결제만"
  b2b_campaigns ||--|{ b2b_campaign_rows : "검증된 행"
  b2b_campaigns ||--o| orders : "channel=b2b"
  terms ||--o{ term_agreements : ""
  orders ||--o{ term_agreements : ""
  refunds ||--o{ term_agreements : "계좌 수집 동의"

  orders {
    uuid id PK
    text order_no UK "PG orderId"
    text channel "b2c | b2b"
    bigint total "= subtotal - discount"
    bigint refunded_total "PG 취소 + 계좌 환불"
    bytea buyer_phone_enc "NULL 허용 (파기)"
    text status
  }
  payments {
    uuid id PK
    text status "confirming | approved | partially_cancelled | cancelled | failed"
    bigint amount
    bigint cancelled_amount
  }
  coupons {
    uuid id PK
    text issuer_key "vendor:id | direct"
    bytea code_hash "UK(issuer_key, code_hash)"
    int token_version "링크 HMAC 입력"
    bigint paid_amount "Σ ≤ order.total (트리거)"
    timestamptz delivered_at "철회 기산일"
    date valid_until
    text status
  }
  refunds {
    uuid id PK
    text kind "withdrawal_7d | issue_failed | after_expiry | ..."
    text method "pg_cancel | bank_transfer"
    text vendor_cancel "not_required | pending | succeeded | failed_*"
    text status "requested → … → completed"
    bigint amount
    bytea account_enc "지급 후 파기"
    uuid approved_by "≠ paid_by (10만원↑)"
  }
  ledger_entries {
    uuid id PK
    text kind "sale | pg_cancel | bank_refund | vendor_cost | ..."
    bigint amount "부호 있는 금액"
  }
```

그 밖의 테이블(다이어그램에서는 생략): `phone_verifications`, `curations`/`curation_items`, `payment_webhook_events`, `outbox`, `idempotency_keys`, `admin_users`, `admin_audit_logs`, `affiliate_clicks`

## 2. 테이블 그룹 (49개)

| 그룹 | 테이블 | 비고 |
|---|---|---|
| 회원·인증 | users, phone_verifications, terms, term_agreements | 비회원은 users 행 없이 `phone_hash`로 주문과 연결. 탈퇴는 익명화 |
| 상품 | vendors, regions, merchants, merchant_users, categories, products, curations, curation_items | 벤더 상품과 직접 상품을 한 테이블에서 `source`로 구분 |
| B2B | b2b_clients, b2b_campaigns, b2b_campaign_rows | 1차 선결제만. CSV 원본은 저장하지 않음 |
| 주문·결제 | orders, order_items, message_cards, order_recipients, payments, payment_webhook_events | v1.0의 `payment_cancellations`는 `refunds`로 통합 |
| 쿠폰 | coupons, coupon_events, coupon_extensions, expiry_notices, refunds | v1.0의 `refund_requests`는 `refunds`로 통합 |
| 원장 | ledger_entries | v1.1 추가 (R-06). v1.2: 예약 매출·공급사 원가도 기록 |
| 예약 | suppliers, booking_quotes, bookings, booking_events, supplier_webhook_events | v1.2 추가 (D6). 예약 1건 = 주문 품목 1개 |
| 직접 계약 숙소·가맹점 안내 | room_types, room_rates, partner_contacts, partner_notify_settings, partner_notices | 08-partner-admin.md |
| 발송 | message_templates, notifications, mms_image_templates, mms_image_template_versions | 생성기 템플릿은 F-812 |
| 비동기 | outbox, idempotency_keys | |
| 정산 | merchant_settlements, merchant_settlement_items | |
| 운영 | admin_users, admin_audit_logs, merchant_access_logs, affiliate_clicks | |

## 3. 규칙을 DB 제약으로 보장한 부분

애플리케이션에 버그가 있어도 DB가 마지막으로 막아 주는 장치다. [schema_checks.sql](schema_checks.sql)의 39개 시나리오를 PostgreSQL 16에서 실행해 **39개 모두 통과**했다(2026-12-17). 막혀야 할 것은 막히고, 허용돼야 할 것은 허용되는지 함께 확인한다.

| # | 규칙 | 제약 | 결과 |
|---|---|---|---|
| 1 | 직접 계약 상품은 이용권만 | `products` CHECK `source='direct' → kind='voucher'` | ✅ 차단 |
| 2 | 유효기간 90일 이상 | `products.valid_days >= 90` | ✅ 차단 |
| 3 | 주문 총액 일치 | `orders` CHECK `total = subtotal - discount` | ✅ 차단 |
| 4 | B2B 후불 금지 (R-08) | `b2b_clients.payment_terms IN ('prepay')` | ✅ 차단 |
| 5 | 쿠폰 금액 합계 ≤ 주문 총액 (R-07) | 지연 제약 트리거 `check_coupon_amounts` | ✅ 차단 |
| 6 | 다른 발급처의 같은 번호 허용 (R-14) | UNIQUE `(issuer_key, code_hash)` | ✅ 허용 |
| 7 | 같은 발급처의 번호 중복 금지 | 위와 같음 | ✅ 차단 |
| 8 | 활성 쿠폰은 번호 필수 | `coupons` CHECK | ✅ 차단 |
| 9 | 재발송 누적 5회 | `coupons.resend_count <= 5` | ✅ 차단 |
| 10~11 | 쿠폰당 진행 중 환불 1건 | 부분 UNIQUE `refunds_open_uidx` | ✅ 허용 / 차단 |
| 12 | 계좌 환불은 예금주 확인 후 완료 (R-21) | `refunds` CHECK | ✅ 차단 |
| 13 | 10만원 이상 계좌 환불은 승인자 ≠ 지급자 (R-21) | `refunds` CHECK | ✅ 차단 |
| 14 | 지급 후 계좌 파기 허용 (R-05) | `account_enc` NULL + `account_purged_at` | ✅ 허용 |
| 15 | PG 취소는 멱등키 필수 (R-03) | `refunds` CHECK | ✅ 차단 |
| 16 | 비회원 구매자 개인정보 파기 허용 (R-05) | `orders.buyer_*` NULL 허용 | ✅ 허용 |
| 17 | 탈퇴 회원은 개인정보 삭제 (R-19) | `users` CHECK | ✅ 차단 |
| 18~19 | 쿠폰 이력·원장 수정 금지 (R-23) | `forbid_mutation()` 트리거 | ✅ 차단 |
| 20~21 | 만료 통지 회차당 1회, 연장 후 새 회차 허용 (R-11) | `expiry_notices` 부분 UNIQUE(audience별) | ✅ 차단 / 허용 |
| 22 | 멱등 키는 사용자별 (R-12) | PK `(scope, principal, key)` | ✅ 허용 |
| 23 | 정산 기간 중복 금지 | EXCLUDE(gist, daterange) | ✅ 차단 |
| 24 | 쿠폰당 대기 중 연장 1건 (R-13) | 부분 UNIQUE | ✅ 차단 |
| 25 | 제휴 카드는 결제 완료 화면만 (R-25) | `affiliate_clicks.placement` CHECK | ✅ 차단 |
| 26 | 쿠폰 품목은 상품 필수 (예약 품목과 구분) | `order_items` CHECK | ✅ 차단 |
| 27 | 체크아웃 > 체크인 | `booking_quotes`/`bookings` CHECK | ✅ 차단 |
| 28~29 | 확정 예약은 공급사 예약번호 필수 (BR-83) | `bookings` CHECK | ✅ 차단 / 허용 |
| 30 | 쿠폰 + 예약 금액 합계 ≤ 주문 총액 (BR-89) | 지연 제약 트리거 `check_order_amounts` | ✅ 차단 |
| 31 | 선물하기 주문에 예약 금지 (BR-88) | 같은 트리거 | ✅ 차단 |
| 32 | 환불 대상은 쿠폰 또는 예약 중 하나 | `refunds` CHECK | ✅ 차단 |
| 33 | 예약당 진행 중 취소 1건 (BR-86) | 부분 UNIQUE `refunds_booking_open_uidx` | ✅ 차단 |
| 34 | 예약 환불은 PG 취소만 | `refunds` CHECK | ✅ 차단 |
| 35 | 렌터카는 운전자 생년 필수, 면허번호 미저장 (BR-91) | `bookings` CHECK | ✅ 차단 |
| 36~37 | 1단계 항공은 제휴 연결만 (BR-95) | `suppliers` CHECK, `affiliate_clicks` | ✅ 차단 / 허용 |
| 38 | 예약 이력 수정 금지 | `forbid_mutation()` | ✅ 차단 |
| 39 | 이용 완료 후 투숙객 연락처 파기 (BR-94) | `guest_pii_purged_at` | ✅ 허용 |

검증 방법:

```bash
createdb design_check && psql -d design_check -v ON_ERROR_STOP=1 -f schema.sql && psql -d design_check -f schema_checks.sql
```

## 4. 개인정보 저장 방식과 보존·파기 매트릭스 (ADR-05, R-05)

번호는 `*_enc`(AES-256-GCM, 앞 1바이트 key id), `*_hash`(HMAC-SHA256), `*_masked`(010-****-1234) 세 벌로 저장한다. 발송에는 enc, 조회·중복 검사에는 hash, 화면에는 masked를 쓴다. **암호문 컬럼은 모두 NULL 허용**이어서 파기할 수 있다.

| 데이터 | 위치 | 보존 기간 | 파기 방법 | 근거 |
|---|---|---|---|---|
| 받는 분 번호 | `order_recipients.phone_enc`, `notifications.to_phone_enc` | 쿠폰 최종 상태 후 N일 (⚖️ 초안 90일) | enc NULL, `pii_purged_at` 기록. hash·masked는 유지 | BR-52 |
| 비회원 구매자 번호·이름 | `orders.buyer_phone_enc`, `buyer_name` | 주문의 모든 쿠폰 최종 상태 후 N일 | NULL, `buyer_pii_purged_at` | BR-52 |
| 투숙객·운전자 | `bookings.guest_name`, `guest_phone_enc`, `driver_birth_year` | 이용 완료 후 N일 (⚖️) | NULL, `guest_pii_purged_at`. 면허번호는 처음부터 저장 안 함 | BR-94 |
| 공급사 웹훅 원문 | `supplier_webhook_events.payload` | 1년 | 행 삭제 | BR-53 |
| 회원 정보 | `users` | 탈퇴 즉시 | 익명화(kakao_id, phone_enc, name NULL) | BR-43 |
| 환불 계좌 | `refunds.account_enc` | 지급 완료 즉시 | NULL, `account_purged_at` | BR-53 |
| B2B 수신자 | `b2b_campaign_rows.phone_enc` | 캠페인 완료 후 N일 | NULL. CSV 원본은 처음부터 저장 안 함 | BR-55 |
| 알림 변수 | `notifications.variables` | – | 처음부터 번호·쿠폰번호·토큰을 넣지 않음. 발송 시점에 원본에서 조립 | BR-53 |
| outbox payload | `outbox.payload` | – | ID만 저장 | BR-53 |
| 멱등 응답 | `idempotency_keys.response_body` | 24시간 | 행 삭제 | BR-53 |
| PG 웹훅 원문 | `payment_webhook_events.payload` | 1년 | 행 삭제 | BR-53 |
| PG 승인 원문 | `payments.raw_response` | 5년 (거래 기록) | 기간 후 삭제. 카드번호는 PG가 마스킹한 상태 | BR-53 |
| 쿠폰번호 | `coupons.code_enc`, `code_hash` | 5년 (거래 기록) | 기간 후 삭제 | BR-53 |
| 쿠폰 링크 토큰 | 저장하지 않음 | – | HMAC으로 매번 계산(BR-24) | R-02 |
| OTP 코드 | `phone_verifications.code_hash` | 3분 유효, 1일 뒤 행 삭제 | 행 삭제 | BR-10 |
| 감사·접근 로그 | `admin_audit_logs`, `merchant_access_logs` | 2년 | 기간 후 파티션 삭제(append-only 트리거 예외 절차) | BR-54 |
| 거래 기록·원장 | orders, payments, coupons, coupon_events, refunds, ledger_entries | 5년 | 기간 후 삭제 | BR-53 |

'기간 후 삭제' 작업은 append-only 트리거를 우회하므로, 운영자 2인 승인과 감사 로그를 남기는 별도 절차로 실행한다.

## 5. 예약 확장 (v1.2에서 1단계로 당겨 반영함)

- v1.1에서 2단계로 예정했던 `order_items.item_type`과 `bookings` 테이블을 1단계에 넣었다. 예약 1건은 주문 품목 1개다.
- 같은 객실·차량의 기간 중복은 공급사가 재고를 관리하므로 우리 DB에서는 막지 않는다. 직접 계약 숙소를 하게 되면(3단계) `btree_gist`로 `EXCLUDE (room_id WITH =, tstzrange(start_at, end_at) WITH &&)`를 건다.
- 여러 공급사를 한 번에 예약하는 묶음(숙소 + 렌터카)은 품목별로 독립 이행한다(BR-89). 하나라도 실패하면 함께 취소해야 하는 패키지 상품은 2단계에서 `booking_saga_steps`로 다룬다.
