# 05. API 명세 (v1 설계안)

> 개발 단계에서는 utoipa가 코드로부터 OpenAPI 스펙을 생성합니다(ADR-08). 이 문서는 그 전에 합의할 **계약(계약서 역할의 API 정의)**입니다.
> BR-xx는 [요구사항 명세](01-requirements.md)의 업무 규칙 번호입니다.
> **v1.3**: 어드민 발송 방식 API(D8), 바코드 이미지 생성기, 상품 등록·상세페이지(F-813) — §4
> **v1.2**: 예약 API(통합 검색, 숙소·렌터카, 견적, 예약 상세·취소, 항공 연결, 공급사 웹훅)는 [07-booking.md §5](07-booking.md)에 있다. `POST /orders`는 예약 품목(`type: stay|car`, `quoteId`)을 함께 받는다. `GET /me/coupons`는 `GET /me/trips`(예약 + 쿠폰)로 대체한다.
> **v1.1**: 철회·연장 `202` 응답(R-13), `/g/{token}` 응답 확장(R-27), 링크 `410` 사유(R-02), 결제 확인 중 상태와 주문 열람 토큰(R-01·28), 환불 미리보기·은행 목록·예금주 확인(R-21·29), F-306 엔드포인트 제거, B2B 선결제만(R-08).

## 1. 공통 규약

| 항목 | 규약 |
|---|---|
| 기본 경로 | shop `/api/v1`, 가맹점 `/api/partner/v1`, 어드민 `/api/admin/v1`, 웹훅 `/webhooks/*` |
| 형식 | JSON, 필드명은 camelCase, 시각은 ISO-8601 UTC, 날짜는 `YYYY-MM-DD`(KST 기준), 금액은 정수(원) |
| 인증 | `Authorization: Bearer <jwt>` 헤더. 종류는 `member`(회원), `guest`(OTP로 받은 번호 한정 토큰), `order`(결제 승인 때 발급하는 **주문 열람 토큰**, 24시간, 해당 주문 읽기 전용), `partner`(가맹점), `admin`(운영자) |
| 멱등성 | 상태를 바꾸는 주요 요청에는 `Idempotency-Key: <uuid>` 헤더가 필수다(BR-05). 키는 **요청한 사람(principal) 단위**로 구분한다(R-12). 같은 사람이 같은 키로 다시 요청하면 처음 응답을 그대로 돌려준다. 처리 중인 키는 409, 60초 넘게 처리 중이면 잠금을 회수한다 |
| 비동기 작업 | 외부 연동이 끝나야 결과가 정해지는 요청(철회, 연장, 환불)은 `202 Accepted`와 `{ status, pollUrl }`을 돌려준다(R-13) |
| 오류 | RFC 9457 `application/problem+json` 형식. `{ "type", "title", "status", "code", "detail" }` |
| 목록 | 고객 API는 커서 방식 `?cursor=&limit=`, 응답은 `{ items, nextCursor }`. 어드민 목록은 쪽 번호 `?page=&size=`(기본 50, 100까지), 응답은 `{ items, page, size, total }` |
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
| `PAYMENT_CONFIRMING` | 202 | PG 승인 결과를 아직 확정하지 못함. 주문 조회로 폴링(BR-07) |
| `GUEST_LIMIT_EXCEEDED` | 409 | 비회원 결제 한도 초과(BR-09) |
| `ALREADY_USED` | 409 | 벤더 조회 결과 이미 사용된 쿠폰(BR-40·42) |
| `HOLDER_MISMATCH` | 422 | 예금주 확인 실패(BR-42) |
| `FEATURE_DISABLED` | 403 | flag로 꺼 둔 기능(탈퇴·양수인 환불 등, BR-43) |
| `LINK_GONE` | 410 | 링크 무효. `reason`: `reissued` \| `revoked` \| `cancelled` (BR-24) |

## 2. shop API (`/api/v1`)

### 2.1 인증

| 메서드 | 경로 | 인증 | 설명 |
|---|---|---|---|
| POST | `/auth/otp` | – | OTP 발송 `{ phone, purpose }` (BR-10, BR-11). 429 `OTP_TOO_SOON`·`OTP_DAILY_LIMIT`(번호), `OTP_IP_LIMIT`(IP), `OTP_BUSY`(전체) |
| POST | `/auth/otp/verify` | – | `{ verificationId, code }` → `{ guestToken, expiresIn }` (BR-12). 회원이 호출하면 `users.phone_verified_at`을 기록한다 |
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
  "buyer": { "name": "김민지", "phone": "01011112222" },   // 비회원: guest 토큰의 번호와 같아야 함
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

검증 항목: BR-01·02(받는 분 수와 수량), BR-06(필수 약관), BR-09(비회원 한도), 상품 판매 상태, 직접 상품 재고 확보(BR-04). 주문서 화면에서 OTP를 바로 입력하므로, 비회원은 이 요청 직전에 `/auth/otp/verify`를 호출한다. 선물이면 받는 분 1명당 쿠폰 1장이므로 `quantity`는 무시한다.

**POST `/payments/toss/confirm`** — 인증: 주문자 · Idempotency-Key 필수

```json
// 요청 (토스 successUrl에서 받은 값)
{ "paymentKey": "tgen_…", "orderId": "O2612151234AB", "amount": 90000 }
// 응답 200
{ "orderNo": "O2612151234AB", "status": "paid", "orderAccessToken": "eyJ…",
  "coupons": [{ "id": "…", "recipientMasked": "010-****-5678", "status": "issuing" }] }
// 응답 202 (토스 응답 지연·5xx) — 클라이언트는 결제 확인 중 화면에서 GET /orders/{orderNo}를 폴링
{ "orderNo": "O2612151234AB", "status": "confirming", "orderAccessToken": "eyJ…" }
```

처리 순서: 금액 대조(BR-03) → `payments=confirming` 커밋 → 토스 confirm 호출 → 한 트랜잭션으로 결제·쿠폰·outbox·원장 저장(BR-20). 응답을 받지 못하면 `recover_payment`가 맞춘다(BR-07). [시퀀스 S1](06-sequences.md#s1), [S9](06-sequences.md#s9) 참고.

| 메서드 | 경로 | 인증 | 설명 |
|---|---|---|---|
| GET | `/orders` | member, guest | 내 주문 목록 |
| GET | `/orders/{orderNo}` | 주문자, order 토큰 | 주문 상세. 결제 직후 화면이 2초 간격으로 폴링한다(아래 예) |
| POST | `/orders/{orderNo}/coupons/{couponId}/withdraw` | 주문자 · Idem | 7일 청약철회(BR-40) → **202** `{ refundId, refundAmount, status: "requested" }`. 결과는 주문 상세에서 확인 |

```json
// GET /orders/{orderNo} 응답 예
{ "orderNo": "O2612151234AB", "status": "paid", "paymentStatus": "approved", "total": 90000,
  "recipients": [
    { "recipientMasked": "010-****-5678", "couponId": "…", "couponStatus": "active",
      "delivery": "delivered", "channel": "alimtalk",
      "actions": [{ "type": "withdraw", "enabled": true }, { "type": "resend", "enabled": true }] },
    { "recipientMasked": "010-****-4321", "couponId": "…", "couponStatus": "issuing",
      "delivery": "pending", "channel": null, "actions": [] }
  ],
  "refunds": [], "serverTime": "2026-12-16T01:00:00Z" }
```

`delivery`: `pending` | `accepted` | `delivered` | `failed`. 클라이언트는 결제 후 30초가 지나도 `pending`이 남으면 "발송이 지연되고 있어요" 안내로 바꾼다.

> F-306(받는 분 번호 변경)은 Phase 1.5로 미뤄 1차 API에서 뺐다.

### 2.4 쿠폰 — 회원 쿠폰함

| 메서드 | 경로 | 인증 | 설명 |
|---|---|---|---|
| GET | `/me/coupons?tab=active\|done\|sent` | member | 쿠폰함(만료 임박순) |
| DELETE | `/me` | member | 탈퇴. 잔여 쿠폰이 있으면 먼저 환불 안내(BR-43) |

### 2.5 쿠폰 페이지 — 받는 분 (토큰 기반, 로그인 불필요)

`{token}`은 HMAC 링크 토큰이다(BR-24). 서명이 틀리면 404, 서명은 맞지만 version이 지났거나 쿠폰이 취소됐으면 **410** `{ code: "LINK_GONE", reason }`을 돌려준다. 이 경로의 모든 조회는 서버가 저장한 상태로 바로 응답한다.

| 메서드 | 경로 | 설명 |
|---|---|---|
| GET | `/g/{token}` | 쿠폰 정보(아래 예). 벤더 상품의 마지막 동기화가 5분이 지났으면 비동기 갱신을 걸고 `stale: true`로 응답한다(BR-47) |
| POST | `/g/{token}/resend` | 셀프 재발송(BR-29). 같은 링크로 다시 보낸다 |
| POST | `/g/{token}/extend` | 3개월 연장(BR-41) → **202** `{ extensionId, status: "pending_vendor", newValidUntil }` |
| POST | `/g/{token}/staff-redeem` | 직원 확인 `{ pin }` (BR-45). 직접 상품 전용. 쿠폰·가맹점 잠금 시 423 |
| GET | `/g/{token}/refund-preview` | 환불 금액 미리보기 `{ kind, refundRateBps, refundAmount, expectedPaidBy, available, disabledReason }` |
| POST | `/g/{token}/refund-requests` | 인증: 신청자 번호의 guest 토큰 · Idem. `{ bankCode, accountNo, accountHolder, agreedTermIds }` → **202** `{ refundId, refundAmount, status, holderVerification: "pending" }`. 신청 시점에 벤더 상태를 동기 조회해 사용됐으면 409 `ALREADY_USED` (BR-42, BR-43) |
| PUT | `/g/{token}/refund-account` | 인증: 신청자 guest 토큰. 예금주 확인이 안 된(불일치·없는 계좌) 계좌 환불의 계좌를 바꾸고 다시 확인 `{ bankCode, accountNo, accountHolder }`. 확인된 계좌는 409 `ACCOUNT_LOCKED` |
| GET | `/banks` | 환불 계좌 입력용 은행 목록 `{ code, name }` |

```json
// GET /g/{token} 응답 예
{
  "product": { "brand": "속초서핑", "name": "서핑 입문 강습 1인", "imageUrl": "…" },
  "code": "123456789012", "barcode": { "format": "CODE128", "value": "123456789012" },
  "status": "active", "validUntil": "2027-12-15", "daysLeft": 365,
  "usage": { "type": "staff_confirm", "usedAt": null, "usedPlace": null,
             "places": [{ "name": "속초서핑 본점", "address": "…", "lat": 38.2, "lng": 128.6, "hours": "09:00-18:00" }] },
  "card": { "templateCode": "thanks_01", "senderName": "민지", "message": "항상 고마워요" },
  "actions": [
    { "type": "resend", "enabled": true },
    { "type": "extend", "enabled": false, "disabledReason": "만료 30일 전부터 연장할 수 있어요" },
    { "type": "staff_redeem", "enabled": true },
    { "type": "refund", "enabled": false, "disabledReason": "만료 후에 신청할 수 있어요" }
  ],
  "resendRemaining": { "today": 3, "total": 5 },
  "extendPreview": { "newValidUntil": "2028-03-15" },
  "refund": null,
  "notices": ["주차 2시간 무료", "예약 필수: 033-000-0000"],
  "stale": false,
  "serverTime": "2026-12-16T01:00:00Z"
}
```

### 2.6 기타

| 메서드 | 경로 | 설명 |
|---|---|---|
| POST | `/affiliate-clicks` | `{ partner, placement: "order_complete", regionId, orderNo }` → 이동할 URL 반환. 결제 완료 화면에서만 호출한다(R-25) |

## 3. 가맹점 API (`/api/partner/v1`)

> v1.3: 가맹점 어드민(예약 확인·승인·체크인·재고·알림 설정, SSE 안내 팝업)과 운영 어드민 예약·대리 예약·직접 계약 숙소 API는 [08-partner-admin.md §4](08-partner-admin.md)에 있다.

| 메서드 | 경로 | 설명 |
|---|---|---|
| POST | `/auth/login` | `{ loginId, password }` → 가맹점 토큰(`kind=partner`, 서버 세션 12시간·2시간 미사용이면 끊김). 401 `LOGIN_FAILED`(어느 쪽이 틀렸는지 말하지 않음), 429 `LOGIN_LOCKED`(15분 안에 계정+IP 5번·계정 20번·IP 20번). 운영자 토큰과 서로 쓸 수 없다 ✅ |
| POST | `/auth/logout?all=` | 이 기기만 또는 모든 기기 ✅ |
| GET | `/me` | 계정·가맹점 이름·역할(owner 대표 · staff 직원)·`mustChangePassword` ✅ |
| PUT | `/me/password` | `{ currentPassword, newPassword }` — 10자 이상·문자와 숫자·아이디 넣지 않기(422 `WEAK_PASSWORD`), 지금 비밀번호 틀림 422 `WRONG_PASSWORD`. 다른 기기 세션은 끊긴다. 임시 비밀번호인 동안 다른 API는 403 `PASSWORD_CHANGE_REQUIRED` ✅ |
| GET | `/me/pin` | 내 직원 PIN 상태 `{ pinSet, pinRotatedAt, changeRecommended }`(90일이 지나면 바꾸기 권함) ✅ |
| PUT | `/me/pin` | `{ password, pin }` — 직원별 확인 PIN 정하기·바꾸기(BR-45). 로그인 비밀번호로 본인 확인(422 `WRONG_PASSWORD`), 6자리·같은 숫자 반복·연속 숫자 거절(422 `WEAK_PIN`). 바꾸면 틀린 횟수가 지워진다 ✅ |
| GET | `/coupons/lookup?code=` | 쿠폰번호(하이픈·공백 무시, 앱은 쿠폰 QR을 스캔해 같은 번호로 조회)로 조회 → 상품·금액·상태·유효기간·끝 4자리·`canRedeem`/`blockedReason`·사용 시각과 처리 직원·`canCancel`·`pinLockedUntil`. 이 가맹점의 직접 발행 쿠폰만 보이고 다른 가맹점·벤더 쿠폰은 404 `COUPON_NOT_FOUND`, 검사 숫자가 틀리면 422 `INVALID_CODE`, 없는 번호 조회가 10분에 30번이면 429 `LOOKUP_LOCKED`. 모든 조회를 `merchant_access_logs`에 남긴다 ✅ |
| POST | `/coupons/{id}/redeem` | `{ pin }` 직원 PIN 확인 후 사용 처리(`active`만, 409 `NOT_REDEEMABLE`). PIN 틀림 422 `WRONG_PIN`(남은 횟수 안내), 같은 쿠폰 5번이면 10분·같은 가맹점 20번이면 30분 잠금 429 `COUPON_PIN_LOCKED`·`MERCHANT_PIN_LOCKED`, PIN 없음 409 `PIN_NOT_SET`, 정지 가맹점 409 `MERCHANT_SUSPENDED`. 같은 직원이 10분 안에 다시 보내면 같은 결과(재시도 안전). 응답의 `serverTime`으로 완료 화면 시계를 맞춘다 ✅ |
| POST | `/coupons/{id}/redeem-cancel` | `{ pin }` 당일 취소(BR-46): 이 매장이 사용 처리한 쿠폰을 같은 날(KST)·정산에 들어가기 전에만, 아니면 409 `CANCEL_NOT_ALLOWED`. 쿠폰은 다시 `active` ✅ |
| GET | `/redemptions?date=` | 그날(KST, 기본 오늘) 이 가맹점 사용 처리 목록·건수·금액, 건별 `canCancel` ✅ |
| GET | `/settlements?year=&page=&size=` | 내 가맹점 정산(대표만 — 직원은 403 `FORBIDDEN`). 확정·지급분만, 최근 달부터. 운영자 이메일 같은 내부 정보는 빼고 지급 계좌는 은행·끝 4자리 ✅ |
| GET | `/settlements/{id}`, `/settlements/{id}/export.csv` | 정산 상세(쿠폰·예약 명세)와 명세 CSV. 다른 가맹점·작성 중인 정산은 404 ✅ |

## 4. 어드민 API (`/api/admin/v1`)

모든 호출은 역할(RBAC)을 검사하고 감사 로그를 남긴다(BR-54).

| 영역 | 주요 엔드포인트 |
|---|---|
| 인증 | `POST /auth/login` (비밀번호 + TOTP, 같은 코드 재사용 거절 → 세션 토큰), `POST /auth/logout?all=` (이 기기 또는 모든 기기 세션 끊기). 유휴 60분·8시간이면 401. 15분 안에 계정+IP 5번·계정 20번·IP 20번 틀리면 429 `LOGIN_LOCKED` |
| 대시보드 | `GET /dashboard` |
| 주문·쿠폰 | `POST /coupons/{id}/reissue-link` (token_version 올림, 사유 필수), `GET /orders?q=`, `GET /orders/{orderNo}`, `GET /coupons?phone=&code=`, `GET /coupons/{id}` (번호 원문 열람 시 감사 로그), `GET /coupons/{id}/events` |
| 발송 | `GET /notifications?status=failed`, `POST /notifications/{id}/retry`, `GET/PUT /message-templates` |
| 비동기 | `GET /outbox?status=dead`, `POST /outbox/{id}/retry` |
| 대사·재무 | `GET /reconciliation?date=`, `GET /ledger?orderNo=`, `GET /reports/liability?month=`, `GET /payments?status=confirming` (장기 건), `POST /payments/{orderNo}/recover` |
| 인증 문자 | `GET /otp-overview`(최근 1시간 발송·차단 사유별, 24시간 차단 많은 IP 해시 앞자리, 한도) |
| 환불 | `GET /refunds?status=&kind=&overdue=`, `POST /refunds/{id}/approve`(벤더 상태 재조회), `POST /refunds/{id}/verify-holder`, `POST /refunds/{id}/reveal-account`(지급 담당, 사유·감사 로그), `GET /refunds/{id}`(처리 기록 포함), `POST /refunds/{id}/paid`(10만원↑ 승인자와 다른 운영자만), `POST /refunds/{id}/reject`, `POST /refunds/{id}/resolve`(needs_review 판단), `GET /merchants?q=`(사용 가능 쿠폰 수), `GET /merchants/{id}/refund-all`(미리보기·지난 묶음 진행), `POST /merchants/{id}/refund-all` `{reason, expectedCount}`(운영·재무, 사용 불가 일괄 환불 BR-43a — 장수가 바뀌었으면 409 `COUNT_CHANGED`, 대상 없으면 409 `NOTHING_TO_REFUND`), `GET /vendors`, `GET /vendors/{id}/refund-all`, `POST /vendors/{id}/refund-all` `{reason, expectedCount, skipVendorCancel}`(벤더 도산 일괄 환불, PIN 취소 생략은 재무만), 목록 `?batch=` 필터 |
| 설정 | `GET /settings/expiry-notice`(설정·최근 7일 실적·지금 보낼 대상 수·마지막 실행), `PUT /settings/expiry-notice`(운영, 감사 로그 `settings.expiry_notice`), `POST /settings/expiry-notice/run`(운영, 지금 실행) — 만료 통지 전체·받는 분·구매자·회차(30·7·1일 전) 켜고 끄기 (BR-50) |
| 상품 등록·상세 (F-813) | `GET /products?status=&vendor=&deliveryMode=&q=`, `GET /vendors/{code}/catalog?q=` (가져올 벤더 상품 찾기), `POST /products` (`{from:"vendor", vendorCode, goodsCode}` 또는 `{from:"direct", merchantId}` → 초안), `PUT /products/{id}/basic`, `PUT /products/{id}/detail` (갤러리·상세 블록·사용 방법·유의사항·고시), `POST /products/{id}/images` (업로드, 규격 검사), `GET /products/{id}/preview-url` (쇼핑몰 모바일 미리보기, 10분 토큰), `POST /products/{id}/detail/review` (`draftAt` — 판매 중 상품은 `PUT /detail`이 초안을 만들고, 고친 사람이 아닌 운영자가 확인하면 반영. 409 `SAME_ADMIN`·`DRAFT_CHANGED`·`NOTHING_TO_REVIEW`), `POST /products/{id}/detail/reject` (`draftAt`, `reason`), `DELETE /products/{id}/detail/draft`, `PUT /products/{id}/delivery` (`deliveryMode`, `mmsTemplateId`, `mmsDisplayName`, `mmsUsagePlace` — 판매 중이면 테스트 발송 ID 필수), `POST /products/{id}/test-send` (현재 또는 바꿀 설정으로), `POST /products/{id}/status` (`on_sale`이 안 되면 `422 PRODUCT_NOT_READY` + 빠진 항목 목록), `GET /products/{id}/history`, `POST /vendors/{code}/sync`, `GET/POST/PUT /curations`, `GET/POST /categories` |
| 바코드 이미지 생성기 (F-812) | `GET/POST /mms-templates`, `PUT /mms-templates/{id}` (초안 저장: 프리셋, 칸별 on/off·변수/고정 문구·크기·색, 바코드 크기 검사 → `422 BARCODE_TOO_SMALL`·`ELEMENT_OVERLAP`), `POST /mms-templates/{id}/preview` (초안 + 상품 ID 또는 샘플 값 → JPG, 용량 표시), `POST /mms-templates/{id}/test-send` (운영자 번호), `POST /mms-templates/{id}/publish` (스캔 확인 체크 필수, 관리자만), `GET /mms-templates/{id}/versions`, `POST /mms-templates/{id}/republish?version=` (되돌리기), `PUT /vendors/{code}` (`barcodeFormat`, `defaultMmsTemplateId`) |
| 발송 방식 (D8) | `POST /products/{id}/mms-image` (이미지 업로드, 형식·용량 검사), `POST /products/{id}/mms-preview` (샘플 바코드로 합성한 이미지 + SMS 대체 문구·바이트 수 반환), `POST /products/{id}/test-send` (로그인한 운영자 번호로만), `PUT /vendors/{code}/delivery-mode` (벤더 상품 일괄 변경, 변경 건수 반환), `GET /notifications/stats?from=&to=` (방식·채널별 건수, 도달률, 대체 비율, 발송비) |
| 가맹점 | `GET/POST/PUT /merchants`, `POST /merchants/{id}/users`, `POST /merchants/{id}/users/{uid}/reset-pin`, `POST /merchants/{id}/unlock-pin`, `GET /merchants/{id}/access-logs` |
| 정산 | `GET /settlements?month=&status=&merchant=`, `POST /settlements/generate?month=`(재무, 끝난 달만 — 아니면 422 `MONTH_NOT_CLOSED`. 작성 중은 다시 계산, 확정·지급은 그대로. 확정된 달의 늦게 확인된 쿠폰은 이월해 `carriedOver`·항목 `carriedOver`로 표시), `GET /settlements/{id}`(쿠폰 명세 포함), `POST /settlements/{id}/confirm`(재무, 정산 계좌 없으면 409 `NO_SETTLE_ACCOUNT`, 계좌를 바꾼 지 24시간 안 된 본인은 409 `ACCOUNT_CHANGED_BY_SELF`, 계좌 스냅샷), `GET /settlements/{id}/export.csv`(명세), `GET /settlements/transfers.csv?month=`(재무, 확정된 정산의 이체 목록 — 계좌 원문, 감사 로그), `POST /settlements/{id}/paid`(확정한 사람과 다른 재무만 — 409 `SAME_ADMIN`, 원장 `merchant_payout`), `GET·PUT /merchants/{id}/settle-account`(재무가 등록, 예금주 확인 통과해야 저장 — 422 `HOLDER_MISMATCH`·`ACCOUNT_NOT_FOUND`) |
| 가맹점 어드민 계정 | `GET /merchants/{id}/accounts`, `POST /merchants/{id}/accounts` `{loginId, name, role: owner\|staff}`(운영, 임시 비밀번호는 응답에만 — 409 `LOGIN_ID_TAKEN`, 422 `INVALID_LOGIN_ID`), `POST /merchants/{id}/accounts/{accountId}/reset-password`(새 임시 비밀번호, 모든 세션 끊김), `PUT /merchants/{id}/accounts/{accountId}/active` `{active}`(정지하면 바로 끊김). 모두 감사 로그 |
| 벤더·공급사 정산 (BR-93) | `GET /partner-settlements?month=&kind=vendor\|supplier&status=&page=`, `POST /partner-settlements/generate?month=`(재무, 끝난 달만, 원장 `vendor_cost`+`vendor_recovery` → 상대별 작성 중 정산), `GET /partner-settlements/{id}`(건별 대사, 다른 건 먼저), `POST /partner-settlements/{id}/statement`(본문 `text/csv` `거래ID,금액`, 작성 중만 — 422 `STATEMENT_FORMAT` 줄 번호), `POST /partner-settlements/{id}/confirm` `{diffReason}`(409 `NO_STATEMENT`, 다른 건이 있으면 422 `DIFF_REASON_REQUIRED`), `POST /partner-settlements/{id}/paid`(409 `SAME_ADMIN`) |
| 항공 제휴 (BR-95) | `GET /affiliate/flight/{month}`(우리 이동 수, 기록 없으면 `status=none`), `PUT /affiliate/flight/{month}` `{reportedClicks, reportedBookings, commissionAmount, memo}`(재무, 끝난 달만 — 422 `MONTH_NOT_CLOSED`, 입금 확인 뒤 409 `SETTLEMENT_STATE`), `POST /affiliate/flight/{month}/received`(기록한 사람과 다른 재무 — 409 `SAME_ADMIN`) |
| B2B | `GET/POST /b2b/clients`, `POST /b2b/campaigns` (상품, 고객사, `deliveryMode` 선택 — 비우면 상품 설정), `POST /b2b/campaigns/{id}/recipients` (CSV 업로드 → 검증 결과), `POST /b2b/campaigns/{id}/confirm` (선결제 입금 확인), `POST /b2b/campaigns/{id}/send` (08~21시 밖이면 예약), `POST /b2b/campaigns/{id}/resume` (중단된 청크부터 이어서), `GET /b2b/campaigns/{id}/report.csv` |
| 운영자 | `GET/POST/PUT /admin-users`, `GET /audit-logs` |

## 5. 웹훅

| 경로 | 보낸 곳 | 처리 |
|---|---|---|
| `POST /webhooks/toss` | 토스페이먼츠 | `payment_webhook_events`에 저장해 중복을 거른다. 내용은 **토스 결제 조회 API로 다시 확인**한 뒤에 반영한다. `confirming` 결제면 `recover_payment`를 호출한다. 우리 `refunds`에 없는 취소면 대사 불일치로 표시한다(R-17). 즉시 200으로 응답한다 |
| `POST /webhooks/solapi` | 솔라피 | 서명을 검증하고 `provider_msg_id`로 메시지를 찾아 `delivered` 또는 `failed`로 갱신한다. 도달하면 쿠폰의 `delivered_at`과 만료 통지 회차 상태도 갱신한다. 즉시 2xx로 응답하고 실제 처리는 비동기로 한다 |

## 6. 외부 연동 어댑터 (infra 크레이트의 트레이트)

```rust
trait PaymentGateway { confirm, cancel(partial, idempotency_key), get_payment }
trait CouponVendor   { list_goods, issue(tr_id), cancel, extend, get_status }
trait MessageSender  { send(request_id, alimtalk_with_fallback | lms), get_result, find_by_request_id }
trait AccountVerifier { verify_holder(bank_code, account_no, holder) }   // 예금주 조회
```

로컬과 테스트 환경에서는 **목(mock) 구현**을 쓴다. 벤더는 계약 전까지(9주차) mock으로 개발한다. 장애, 지연, 중복 응답을 일부러 만들어 BR-21, BR-22, BR-27을 테스트할 수 있게 한다.
