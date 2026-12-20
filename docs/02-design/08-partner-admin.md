# 08. 가맹점 어드민 · 직접 계약 숙소 · 가맹점 예약 안내 (설계)

> v1.3 (2026-12-17) · 기획: [03-partner-admin-plan.md](../01-planning/03-partner-admin-plan.md) · 예약 공통 규칙 BR-80~95: [07-booking.md](07-booking.md)
> 스키마: [schema.sql](schema.sql) §5c (`room_types`, `room_rates`, `partner_contacts`, `partner_notify_settings`, `partner_notices`), `suppliers.mode='direct'`, `bookings.awaiting_approval`, `orders.channel='assisted'`. 제약 검증 58~68.

## 1. 업무 규칙

### 직접 계약 숙소

| # | 규칙 | 관련 |
|---|---|---|
| BR-100 | 가맹점은 `merchants` 한 곳이 쿠폰 매장과 숙소를 함께 가질 수 있다. 직접 계약 숙소는 `suppliers(mode='direct', merchant_id)`로 등록하고, 예약 흐름은 다른 공급사와 같은 `BookingSupplier` 어댑터(`DirectSupplier`)를 쓴다. 쇼핑몰 검색 결과에는 ONDA 숙소와 섞어 보여 준다 | F-1018 |
| BR-101 | 1단계 직접 계약은 **숙소만**(DB 제약). 객실 타입마다 확정 방식을 고른다: `instant`(결제 즉시 확정) / `approval`(가맹점 승인, 응답 시간 10~120분) | F-1018 |
| BR-102 | 요금·재고는 `room_rates`(객실 타입 × 날짜)에 둔다. 견적(`booking_quotes`)은 숙박 날짜들의 요금 합계다. 예약할 때 해당 날짜 행들을 **날짜 순서로 `FOR UPDATE`** 잠그고 `sold + 1 <= allotment`이고 `closed = false`일 때만 `sold`를 올린다(DB 제약 `sold <= allotment`). 취소·거절·자동 거절 때는 같은 트랜잭션에서 `sold`를 내린다. 요금은 운영자만, 재고 수와 판매 중지는 가맹점도 바꿀 수 있다(`updated_by_type`) | F-1018, F-710 |
| BR-103 | **승인형 흐름**: 결제 승인 → 재고 차감 → `awaiting_approval`(`approval_due_at = now + approval_minutes`) → 가맹점 승인 시 `confirmed`(`supplier_ref = booking_no`) / 거절 또는 마감 초과 시 `failed` → 재고 복구 → BR-84의 실패 환불(전액 PG 취소, M-13). 고객 화면은 "숙소 확인 중(최대 N분)"을 보여 준다. 마감 감시는 `bookings.watch_pending` 스케줄이 1분마다 한다 | F-708 |
| BR-104 | 체크인 처리는 가맹점이 한다(`completed`는 체크아웃 다음 날 자동). 노쇼 신고는 체크인 다음 날 12시까지, 운영자가 확인하면 `no_show` | F-709 |
| BR-116 | 가맹점 어드민 계정은 운영자가 만든다(대표 owner·직원 staff). 임시 비밀번호는 발급 화면에만 보이고 첫 로그인에서 바꿔야 한다. 정산은 대표만 보며 확정·지급분만 보인다(작성 중은 금액이 바뀔 수 있어 숨김). 계정 정지·비밀번호 초기화는 그 계정의 모든 세션을 바로 끊는다 (0019) | F-703 |
| BR-105 | 직접 계약 숙소 정산은 이용 완료(`completed`)·노쇼 확정 건의 `amount - 수수료`로 월 단위 쿠폰 정산과 함께 낸다(`merchant_settlement_items`에 예약 행 추가, 0017). 금액은 결제 금액 − 완료된 환불, 기준 시각은 이용 완료 시각(없으면 체크아웃). 확정된 달 뒤에 완료된 예약은 쿠폰처럼 다음 정산에 이월 | F-703 |

### 상담원 대리 예약

| # | 규칙 | 관련 |
|---|---|---|
| BR-106 | 상담원은 어드민에서 견적까지 만들고 `orders(channel='assisted', assisted_by)`를 `pending_payment`로 만든다. 고객 휴대폰으로 **결제 링크 문자**를 보낸다. 링크는 주문 열람 토큰과 같은 방식(HMAC, 저장 안 함)이고 **견적 만료 시각까지만** 유효하다. 카드 정보는 상담원이 받지 않는다. 고객이 링크에서 투숙객 정보를 확인하고 직접 결제한다 | F-1017 |

### 가맹점 어드민

| # | 규칙 | 관련 |
|---|---|---|
| BR-107 | 가맹점 어드민은 운영 어드민과 별도 앱·별도 토큰(`partner`)이다. 역할은 `owner`(사장: 전체, 직원·알림 설정) / `staff`(직원: 쿠폰 사용 처리, 예약 조회·체크인). 승인·거절과 재고 변경은 `owner`만 | F-704, F-705 |
| BR-108 | 가맹점은 자기 `merchant_id`의 쿠폰(직접 계약 이용권)과 예약(자기 `suppliers.merchant_id`)만 본다. 그 밖은 404 | F-702, F-707 |
| BR-109 | 투숙객 연락처 원문은 **체크인 3일 전 ~ 체크아웃 다음 날**에만 보여 주고 그 밖에는 마스킹한다. 원문 열람은 `merchant_access_logs`에 남긴다 | F-707 |

### 가맹점 예약 안내

| # | 규칙 | 관련 |
|---|---|---|
| BR-110 | 안내 채널은 가맹점·이벤트마다 `partner_notify_settings`(팝업, 문자, 둘 다)로 정한다. 하나도 안 고를 수는 없다(DB 제약). `escalate_after_min`은 팝업만 켠 경우에만 쓸 수 있다: 그 시간 안에 아무도 확인하지 않으면 문자로 전환한다 | F-711 |
| BR-111 | **승인 필요 건(M-17)과 승인 마감 임박(M-21)은 설정과 관계없이 문자를 함께 보내고**, 방해 금지 시간도 무시한다(놓치면 고객 예약이 자동 취소된다). 그 밖의 문자는 방해 금지 시간이면 `not_before`로 미룬다 | F-711 |
| BR-112 | 안내 한 건은 `partner_notices` 한 행이다. 팝업은 확인 시각·확인자를 남긴다(한 명이 확인하면 그 가맹점 모든 화면에서 닫힘). 문자는 `notifications` 행과 연결한다(`sms_notification_id`). 문자 문구에는 투숙객 연락처를 넣지 않고 이름은 마스킹한다 | F-1016 |
| BR-113 | 팝업은 로그인한 가맹점 화면에 **실시간**으로 보낸다: 서버가 `partner_notices`를 넣은 트랜잭션에서 `pg_notify('partner_notice', merchant_id)` → API 서버가 SSE(`GET /api/partner/v1/events`)로 전달. 연결이 끊기면 30초 폴링(`GET /notices?unacked=1`)으로 대신한다 | F-706 |
| BR-114 | 운영자 수동 안내(`event='admin_notice'`)는 고정 템플릿 + 메모 200자이고, 보낸 운영자를 남긴다(DB 제약). 같은 예약에 10분 안에 같은 안내를 두 번 보내면 확인을 묻는다 | F-1016 |
| BR-115 | 가맹점 알림 번호는 가맹점당 최대 3개, 등록할 때 그 번호로 OTP를 보내 본인 확인한다. 번호는 다른 개인정보와 같이 암호화·해시·마스킹으로 저장한다 | F-711 |

## 2. 예약 상태 추가

`07-booking.md` §2의 상태에 승인형 단계를 더한다.

```mermaid
stateDiagram-v2
  [*] --> pending_payment
  pending_payment --> booking : 결제 승인
  booking --> confirmed : 즉시 확정 (instant)
  booking --> awaiting_approval : 승인형 객실 (재고 차감, 마감 시각 설정)
  awaiting_approval --> confirmed : 가맹점 승인
  awaiting_approval --> failed : 거절 또는 마감 초과 → 재고 복구, 전액 환불
  confirmed --> cancel_requested : 고객·운영자 취소
  cancel_requested --> cancelled : 재고 복구, 환불
  confirmed --> completed : 체크아웃 다음 날
  confirmed --> no_show : 노쇼 신고 + 운영자 확인
```

## 3. 시퀀스

### S13. 승인형 예약과 가맹점 안내

```mermaid
sequenceDiagram
  autonumber
  participant C as 고객
  participant API as API 서버
  participant DB as PostgreSQL
  participant W as worker
  participant P as 가맹점 어드민
  participant SMS as 솔라피
  C->>API: 결제 승인 (예약 품목)
  API->>DB: room_rates FOR UPDATE, sold+1, booking=awaiting_approval, approval_due_at
  API->>DB: partner_notices(M-17, popup+sms), outbox notification.send
  API->>DB: pg_notify partner_notice
  API-->>P: SSE 팝업 "새 예약 승인 필요, 30분 안에"
  W->>SMS: 가맹점 번호로 알림톡 (BR-111)
  C-->>C: "숙소 확인 중" 화면
  alt 가맹점 승인
    P->>API: POST /bookings/{no}/approve
    API->>DB: confirmed, supplier_ref, 팝업 확인 기록
    W->>SMS: 고객에게 M-12 예약 확정
  else 거절 또는 마감 초과
    P->>API: POST /bookings/{no}/reject (사유)
    API->>DB: failed, sold-1, refunds(booking_failed)
    W->>W: payment.cancel → 고객 M-13
  end
```

### S14. 팝업 미확인 → 문자 전환

```mermaid
sequenceDiagram
  autonumber
  participant E as 이벤트
  participant DB as PostgreSQL
  participant SCH as 스케줄 partner_notices.escalate
  participant P as 가맹점 어드민
  participant SMS as 솔라피
  E->>DB: partner_notices(via_popup, escalate 5분)
  DB-->>P: SSE 팝업
  SCH->>DB: 1분마다 미확인 + 시간 초과 건 조회
  alt 5분 안에 확인
    P->>DB: popup_acked_at, acked_by
  else 미확인
    SCH->>DB: escalated_at, notifications 적재
    SCH->>SMS: 가맹점 번호로 문자
  end
```

## 4. API

### 4.1 가맹점 API 추가 (`/api/partner/v1`)

| 메서드 | 경로 | 설명 |
|---|---|---|
| GET | `/home` | 오늘 할 일: 승인 대기(남은 시간), 오늘 체크인, 오늘 쿠폰 사용 수, 안 읽은 안내 수 |
| GET | `/events` | **SSE**. 연결 직후와 안내가 들어오거나 누가 확인할 때마다 `notice` 이벤트 `{unacked}`(DB 트리거 `pg_notify('partner_notice', merchant_id)` → api 한 연결이 LISTEN 해 나눠 줌). 30초마다 keep-alive, 1분마다 세션 재확인(끊긴 세션이면 닫음). 화면은 토큰을 헤더로 보내려고 fetch로 읽고, 끊기면 5초 뒤 다시 잇고 그동안 30초 폴링 (BR-113) ✅ |
| GET | `/notices?unacked=true&page=` | 안내 목록(확인 안 한 것만은 오래된 것부터, 전체는 최근부터, 확인자 이름) ✅ |
| POST | `/notices/{id}/ack` | 팝업 확인. 한 명이 확인하면 모든 화면에서 닫힘(멱등, 다른 가맹점 404) ✅ |
| GET | `/bookings?from=&to=&status=&page=` | 자기 숙소 예약 목록(승인 대기 먼저, 체크인 날짜 순). status = awaiting_approval·confirmed·completed·no_show·cancelled(취소·거절). 이름은 연락처 기간 밖이면 가림 ✅ |
| GET | `/bookings/{no}` · `/bookings/today` | 상세(할 수 있는 일 `canApprove`·`canCheckIn`·`canReportNoShow`, 이력, 노쇼 신고 마감) · 오늘 요약(승인 대기·가장 빠른 마감·오늘 체크인, 숙소 유무) ✅ |
| POST | `/bookings/{no}/reveal-phone` | 연락처 원문. BR-109 기간 밖이면 403 `CONTACT_CLOSED`. 열 때마다 `merchant_access_logs(booking_phone_reveal)` ✅ |
| POST | `/bookings/{no}/approve` | 승인(owner). 마감 지나면 `409 APPROVAL_EXPIRED` ✅ |
| POST | `/bookings/{no}/reject` | 거절 `{reason: full\|facility\|other, memo}` (owner, 기타는 메모 필수, 422 `INVALID_REASON`). 이력 사유 `merchant_rejected:{reason}` ✅ |
| POST | `/bookings/{no}/check-in` | 체크인 처리(직원도). 확정 예약을 체크인 날부터 체크아웃 전날까지 ✅ |
| POST | `/bookings/{no}/no-show` | 노쇼 신고(직원도, 체크인 시각 ~ 다음 날 12시 KST, 체크인한 예약 불가). 운영자 확인 대기 동안 이용 완료 배치가 건너뛴다. 운영 어드민 `GET /no-show-reports`·`POST /bookings/{no}/no-show-decision {confirm, memo}`(운영·상담, 감사 로그) → `no_show` 또는 평소처럼 이용 완료 ✅ |
| GET | `/rooms` | 내 직접 계약 객실 ✅ |
| GET/PUT | `/rooms/{roomTypeId}/calendar?month=` | 재고 수·판매 중지 수정(owner, `{changes:[{date, allotment?, closed?}]}` 한 번에 62일까지, 날짜 순서로 잠금). 요금은 읽기 전용. `sold`보다 적게 줄이면 `422 BELOW_SOLD`, 지난 날짜·요금 없는 날짜 422 `INVALID_CHANGE` ✅ |
| GET/POST | `/staff` · POST `/staff/{id}/reset-password` · PUT `/staff/{id}/active` | 직원 계정(owner). 대표는 자기 가맹점 **직원**만 만들고(역할은 직원 고정, 임시 비밀번호 한 번)·초기화·정지(세션 바로 끊김). 대표 계정·자기 자신은 403(운영팀). 한 일은 `merchant_account_events`(0021) ✅ |
| GET/PUT | `/notify-settings` | 이벤트별 채널(`events[{event, popup, sms, escalateAfterMin}]`)·방해 금지(`quietFrom`·`quietTo` "HH:MM", 함께 또는 둘 다 없음)(owner). 둘 다 끄기·문자 켠 안내에 전환·1~60분 밖은 422 `INVALID_SETTING`. 승인 요청·마감 임박은 `smsForced`(끌 수 없음). 응답에 확인된 번호 수 `contactCount` ✅ |
| GET/POST | `/contacts` → `POST /contacts/{id}/verify {code}` · DELETE `/contacts/{id}` | 알림 번호(owner). 등록하면 그 번호로 인증번호(목적 `partner_contact`, 기존 OTP 한도 그대로) → 확인해야 문자 대상. 확인된 번호 3개면 409 `CONTACT_LIMIT`, 확인된 같은 번호 409 `CONTACT_EXISTS`. 지우면 `phone_enc` 삭제 ✅ |

기존 쿠폰 API(`/coupons/lookup`, `/redeem`, `/redeem-cancel`, `/redemptions`, `/settlements`)는 그대로 쓴다.

### 4.2 운영 어드민 API 추가 (`/api/admin/v1`)

| 영역 | 엔드포인트 |
|---|---|
| 예약 관리 | `GET /bookings?supplier=&merchant=&status=&from=&to=`, `GET /bookings/{no}` (안내 기록 포함), `POST /bookings/{no}/cancel` (`{mode: policy\|full, reason}` — full은 관리자 승인), `POST /bookings/{no}/approve`·`/reject` (가맹점 대신), `POST /bookings/{no}/no-show/confirm` |
| 가맹점 안내 | `POST /merchants/{id}/partner-notices` (`{bookingNo?, memo, popup, sms, force}`, 운영·상담, 감사 로그 `merchant.partner_notice`, 10분 안 같은 예약·같은 내용이면 409 `DUPLICATE_NOTICE`), `GET /merchants/{id}/partner-notices?page=` (시스템 안내 포함, 확인자·문자 수·전환 시각) ✅ |
| 대리 예약 | `POST /assisted/quotes` (검색·견적), `POST /assisted/orders` (`{quoteId, buyerName, buyerPhone, guest}` → 주문 + 결제 링크 문자), `POST /assisted/orders/{orderNo}/resend-link` |
| 직접 계약 숙소 | `POST /direct-stays` (가맹점 연결 → 공급사 `direct`), `PUT /direct-stays/{id}`, `GET/POST/PUT /direct-stays/{id}/room-types`, `PUT /room-types/{id}/calendar` (기간·요일 패턴 일괄 입력), `POST /direct-stays/{id}/status` (판매 시작 조건 검사) |

## 5. 아키텍처 영향

- 앱: `web/partner`(이미 있는 가맹점 앱)를 **가맹점 어드민**으로 키운다. 반응형, 카메라 스캔은 브라우저 `BarcodeDetector` → 지원 안 되면 `zxing-wasm`.
- 서버: `BookingSupplier`에 `DirectSupplier` 구현 추가(외부 호출 없이 DB 재고). 승인 대기 감시는 기존 `bookings.watch_pending`에 합친다.
- 실시간: Postgres `LISTEN/NOTIFY` + axum SSE. API 인스턴스가 여러 대여도 각자 LISTEN 하므로 별도 브로커가 필요 없다. 
- 스케줄 추가: `partner_notices.escalate`(1분), `partner.checkin_summary`(매일 18시, M-20), `bookings.approval_due_soon`(1분, M-21).
- outbox 토픽 추가 없음: 가맹점 문자는 기존 `notification.send`를 쓴다(템플릿 M-17~22).

## 6. 개인정보

| 데이터 | 위치 | 보존·파기 |
|---|---|---|
| 가맹점 알림 번호 | `partner_contacts.phone_enc` | 계약 종료 또는 번호 삭제 시 즉시 enc NULL |
| 가맹점 안내 본문 | `partner_notices.title/body` | 이름 마스킹·연락처 없음. 5년 보존(거래 기록) |
| 투숙객 연락처 열람 | `merchant_access_logs` | 기존 규칙(R-23) |
