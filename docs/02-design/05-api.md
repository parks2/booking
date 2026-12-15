# 05. API 명세 (v1 설계안)

> 개발 단계에서는 utoipa가 코드로부터 OpenAPI 스펙을 생성합니다(ADR-08). 이 문서는 그 전에 합의할 **계약(계약서 역할의 API 정의)**입니다.
> BR-xx는 [요구사항 명세](01-requirements.md)의 업무 규칙 번호입니다.

## 1. 공통 규약

| 항목 | 규약 |
|---|---|
| 기본 경로 | shop `/api/v1`, 가맹점 `/api/partner/v1`, 어드민 `/api/admin/v1`, 웹훅 `/webhooks/*` |
| 형식 | JSON, 필드명은 camelCase, 시각은 ISO-8601 UTC, 날짜는 `YYYY-MM-DD`(KST 기준), 금액은 정수(원) |
| 인증 | `Authorization: Bearer <jwt>` 헤더. 종류는 `member`(회원), `guest`(OTP로 받은 번호 한정 토큰), `partner`(가맹점), `admin`(운영자) |
| 멱등성 | 상태를 바꾸는 주요 요청에는 `Idempotency-Key: <uuid>` 헤더가 필수다(BR-05). 같은 키로 다시 요청하면 처음 응답을 그대로 돌려준다 |
| 오류 | RFC 9457 `application/problem+json` 형식. `{ "type", "title", "status", "code", "detail" }` |
| 목록 | 커서 방식 페이지네이션 `?cursor=&limit=`, 응답은 `{ items, nextCursor }` |
| 요청 제한 | OTP·재발송·직원 확인은 IP와 대상 기준으로 제한한다. 초과하면 429를 돌려준다 |

### 주요 오류 코드

| code | HTTP | 의미 |
|---|---|---|
| `OUT_OF_STOCK` | 409 | 직접 상품 재고 부족 |
| `AMOUNT_MISMATCH` | 409 | 결제 승인 금액이 주문 금액과 다름(BR-03) |
| `ORDER_EXPIRED` | 409 | 30분 결제 기한 초과(BR-04) |
| `INVALID_STATE` | 409 | 현재 쿠폰 상태에서 할 수 없는 작업 |
| `WITHDRAWAL_PERIOD_OVER` | 409 | 청약철회 7일 기간 경과(BR-40) |
| `RESEND_LIMIT` | 429 | 재발송 한도 초과(BR-29) |
| `PIN_LOCKED` | 423 | 직원 확인 PIN 잠금(BR-45) |
| `OTP_INVALID` / `OTP_EXPIRED` | 400 | 인증번호가 틀렸거나 만료됨 |
| `IDEMPOTENCY_CONFLICT` | 422 | 같은 키로 다른 요청을 보냄 |
| `PAYMENT_FAILED` | 402 | PG 승인 실패 |

## 2. shop API (`/api/v1`)

### 2.1 인증

| 메서드 | 경로 | 인증 | 설명 |
|---|---|---|---|
| POST | `/auth/otp` | – | OTP 발송 `{ phone, purpose }` (BR-10, BR-11) |
| POST | `/auth/otp/verify` | – | `{ verificationId, code }` → `{ guestToken, expiresIn }` (BR-12) |
| GET | `/auth/kakao/start` | – | 카카오 로그인 리다이렉트 |
| GET | `/auth/kakao/callback` | – | `{ accessToken }` 반환, refresh 토큰은 쿠키로 설정 |
| POST | `/auth/refresh` | 쿠키 | 액세스 토큰 재발급 |
| POST | `/auth/logout` | member | |

### 2.2 전시

| 메서드 | 경로 | 설명 |
|---|---|---|
| GET | `/home` | 홈 구성(카테고리, 큐레이션 목록, 랭킹)을 한 번에 반환 |
| GET | `/categories` | |
| GET | `/curations/{code}` | 큐레이션과 상품 목록 |
| GET | `/products?category=&region=&q=&cursor=` | 상품 목록 |
| GET | `/products/{id}` | 상세(사용처, 유효기간, 환불 규정, 총액) |
| GET | `/terms/current` | 현재 시행 중인 약관 목록 |

### 2.3 주문·결제

**POST `/orders`** — 인증: member 또는 guest · Idempotency-Key 필수

```json
// 요청
{
  "purpose": "gift",
  "items": [{ "productId": "0193…", "quantity": 1 }],
  "recipients": [
    { "name": "엄마", "phone": "01012345678" },
    { "name": "아빠", "phone": "01087654321" }
  ],
  "messageCard": { "templateCode": "thanks_01", "senderName": "민지", "message": "항상 고마워요" },
  "buyer": { "name": "김민지" },
  "agreedTermIds": ["…", "…"]
}
// 응답 201
{
  "orderId": "0193…", "orderNo": "O2612151234AB",
  "subtotal": 90000, "discount": 0, "total": 90000,
  "paymentDueAt": "2026-12-15T05:30:00Z",
  "toss": { "orderId": "O2612151234AB", "orderName": "속초 서핑 강습 외 1건", "amount": 90000 }
}
```

검증 항목: BR-01·02(받는 분 수와 수량), BR-06(필수 약관), 상품 판매 상태, 직접 상품 재고 확보(BR-04). 선물이면 받는 분 1명당 쿠폰 1장이므로 `quantity`는 무시한다.

**POST `/payments/toss/confirm`** — 인증: 주문자 · Idempotency-Key 필수

```json
// 요청 (토스 successUrl에서 받은 값)
{ "paymentKey": "tgen_…", "orderId": "O2612151234AB", "amount": 90000 }
// 응답 200
{ "orderNo": "O2612151234AB", "status": "paid",
  "coupons": [{ "id": "…", "recipientMasked": "010-****-5678", "status": "issuing" }] }
```

처리 순서: 금액 대조(BR-03) → 토스 confirm 호출 → 한 트랜잭션으로 결제·쿠폰·outbox 저장(BR-20). [시퀀스 S1](06-sequences.md#s1) 참고.

| 메서드 | 경로 | 인증 | 설명 |
|---|---|---|---|
| GET | `/orders` | member, guest | 내 주문 목록 |
| GET | `/orders/{orderNo}` | 주문자 | 주문 상세(쿠폰별 상태, 발송 상태) |
| POST | `/orders/{orderNo}/coupons/{couponId}/withdraw` | 주문자 · Idem | 7일 청약철회(BR-40) → `{ refundAmount, status: "cancelled" }` |
| POST | `/orders/{orderNo}/coupons/{couponId}/recipient` | 주문자 · Idem | 받는 분 번호 변경 후 재발송(미사용 쿠폰만, 기존 링크 무효화) |

### 2.4 쿠폰 — 회원 쿠폰함

| 메서드 | 경로 | 인증 | 설명 |
|---|---|---|---|
| GET | `/me/coupons?tab=active\|done\|sent` | member | 쿠폰함(만료 임박순) |
| DELETE | `/me` | member | 탈퇴. 잔여 쿠폰이 있으면 먼저 환불 안내(BR-43) |

### 2.5 쿠폰 페이지 — 받는 분 (토큰 기반, 로그인 불필요)

`{token}`은 링크 토큰이다(BR-24). 토큰이 틀리거나 무효화되면 404를 돌려준다.

| 메서드 | 경로 | 설명 |
|---|---|---|
| GET | `/g/{token}` | 쿠폰 정보: 상품, 쿠폰번호, 바코드 값, 상태, 만료일, 사용처, 메시지 카드, 가능한 작업 목록(`actions`). 벤더 상품이면 사용 여부를 즉시 동기화한다(BR-47) |
| POST | `/g/{token}/resend` | 셀프 재발송(BR-29) |
| POST | `/g/{token}/extend` | 3개월 연장(BR-41) → `{ validUntil }` |
| POST | `/g/{token}/staff-redeem` | 직원 확인 `{ pin }` (BR-45). 직접 상품 전용 |
| POST | `/g/{token}/refund-requests` | 인증: 신청자 번호의 guest 토큰 · Idem. `{ bankCode, accountNo, accountHolder }` → `{ refundRateBps, refundAmount, status }` (BR-42, BR-43) |

```json
// GET /g/{token} 응답 예
{
  "product": { "brand": "속초서핑", "name": "서핑 입문 강습 1인", "imageUrl": "…" },
  "code": "123456789012", "barcode": { "format": "CODE128", "value": "123456789012" },
  "status": "active", "validUntil": "2027-12-15", "daysLeft": 365,
  "usage": { "type": "staff_confirm", "places": [{ "name": "속초서핑 본점", "address": "…", "lat": 38.2, "lng": 128.6 }] },
  "card": { "templateCode": "thanks_01", "senderName": "민지", "message": "항상 고마워요" },
  "actions": ["resend", "extend", "staff_redeem"],
  "resendRemaining": { "today": 3, "total": 5 }
}
```

### 2.6 기타

| 메서드 | 경로 | 설명 |
|---|---|---|
| POST | `/affiliate-clicks` | `{ partner, placement, regionId, orderNo? }` → 이동할 URL 반환 |

## 3. 가맹점 API (`/api/partner/v1`)

| 메서드 | 경로 | 설명 |
|---|---|---|
| POST | `/auth/login` | `{ loginId, password }` |
| GET | `/coupons/lookup?code=` | 쿠폰번호로 조회. 이 가맹점 상품만 보이고, 다른 가맹점 상품이면 404 |
| POST | `/coupons/{id}/redeem` | 사용 처리(Idem). 상태가 `active`일 때만 가능 |
| POST | `/coupons/{id}/redeem-cancel` | 당일 취소(BR-46) |
| GET | `/redemptions?date=` | 사용 내역 |
| GET | `/settlements` | 정산 내역 |

## 4. 어드민 API (`/api/admin/v1`)

모든 호출은 역할(RBAC)을 검사하고 감사 로그를 남긴다(BR-54).

| 영역 | 주요 엔드포인트 |
|---|---|
| 인증 | `POST /auth/login` (비밀번호 + TOTP) |
| 대시보드 | `GET /dashboard` |
| 주문·쿠폰 | `GET /orders?q=`, `GET /orders/{orderNo}`, `GET /coupons?phone=&code=`, `GET /coupons/{id}` (번호 원문 열람 시 감사 로그), `GET /coupons/{id}/events` |
| 발송 | `GET /notifications?status=failed`, `POST /notifications/{id}/retry`, `GET/PUT /message-templates` |
| 비동기 | `GET /outbox?status=dead`, `POST /outbox/{id}/retry` |
| 대사 | `GET /reconciliation?date=` |
| 환불 | `GET /refund-requests?status=`, `POST /refund-requests/{id}/approve`, `POST /refund-requests/{id}/paid`, `POST /refund-requests/{id}/reject` |
| 상품 | `GET/POST/PUT /products`, `POST /vendors/{code}/sync`, `GET/POST/PUT /curations`, `GET/POST /categories` |
| 가맹점 | `GET/POST/PUT /merchants`, `POST /merchants/{id}/users`, `PUT /merchants/{id}/redeem-pin` |
| 정산 | `POST /settlements/generate?month=`, `POST /settlements/{id}/confirm`, `GET /settlements/{id}/export.csv`, `POST /settlements/{id}/paid` |
| B2B | `GET/POST /b2b/clients`, `POST /b2b/campaigns` (상품, 고객사), `POST /b2b/campaigns/{id}/recipients` (CSV 업로드 → 검증 결과), `POST /b2b/campaigns/{id}/confirm` (결제 확인), `POST /b2b/campaigns/{id}/send`, `GET /b2b/campaigns/{id}/report.csv` |
| 운영자 | `GET/POST/PUT /admin-users`, `GET /audit-logs` |

## 5. 웹훅

| 경로 | 보낸 곳 | 처리 |
|---|---|---|
| `POST /webhooks/toss` | 토스페이먼츠 | `payment_webhook_events`에 저장해 중복을 거른다. 내용은 **토스 결제 조회 API로 다시 확인**한 뒤에 반영한다. 즉시 200으로 응답한다 |
| `POST /webhooks/solapi` | 솔라피 | 서명을 검증하고 `provider_msg_id`로 메시지를 찾아 `delivered` 또는 `failed`로 갱신한다. 즉시 2xx로 응답하고 실제 처리는 비동기로 한다 |

## 6. 외부 연동 어댑터 (infra 크레이트의 트레이트)

```rust
trait PaymentGateway { confirm, cancel(partial, idempotency_key), get_payment }
trait CouponVendor   { list_goods, issue(tr_id), cancel, extend, get_status }
trait MessageSender  { send(alimtalk_with_fallback | lms | mms), get_result }
```

로컬과 테스트 환경에서는 **목(mock) 구현**을 쓴다. 장애, 지연, 중복 응답을 일부러 만들어 BR-21, BR-22, BR-27을 테스트할 수 있게 한다.
