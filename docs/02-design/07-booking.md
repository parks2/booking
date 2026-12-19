# 07. 예약 (숙소·렌터카·항공) — 1단계 범위

> v1.3: 직접 계약 숙소(공급사 `direct`, 승인형 `awaiting_approval`), 가맹점 어드민, 가맹점 예약 안내는 [08-partner-admin.md](08-partner-admin.md).

> **결정 D6 (2026-12-17 사용자 확정)**: 디자인 시안 v0.1의 5탭 구성(`홈 · 예약 · 쿠폰·선물 · 내 이용권 · 마이`)으로 가고, **예약을 1단계(MVP)에 포함**한다.
> 이 문서는 예약 도메인의 범위, 업무 규칙(BR-80~93), 상태, 시퀀스(S10~S12), API, 데이터 모델을 한곳에 정리한다. 쿠폰 쪽 문서(01~06)와 겹치는 공통 규칙(결제, outbox, 환불 체인, 원장)은 그대로 재사용한다.
> ⚖️ = 법률 자문 후 확정 · 🔜 = 1.5단계 이후

## 1. 1단계 범위

| 상품 | 1단계 방식 | 공급 경로 | 이유 | 대체안 |
|---|---|---|---|---|
| **숙소 (국내)** | **실제 예약**: 우리 결제 → 공급사 예약 확정 | 채널매니저 **ONDA Channel API** (숙소 2.5만~5.4만 곳) | 국내 숙소를 확보하는 가장 현실적인 경로. 연동 약 1개월 | 계약 지연 시 해당 기간만 제휴 링크 |
| **렌터카 (제주)** | **실제 예약** | 제주 렌터카 B2B 제휴 1곳 (캐플릭스·카모아 등 협상) | 공개 API가 없어 제휴 협상이 필요 | **8주차까지 계약이 안 되면** 제휴 링크(Rentalcars 등)로 출시 |
| **항공** | **앱 안 검색 → 제휴처로 연결** (외부 사이트 표시) | 어필리에이트 | 직접 발권은 여행업 등록 + 콘솔사 예치금 또는 Duffel 승인이 필요하고, 발권 후에는 되돌리기 어렵다 | 🔜 1.5단계: Duffel 또는 콘솔사 연동으로 실제 발권 |
| 해외 숙소 | 🔜 1.5단계 | Hotelbeds 또는 Expedia Rapid | 인증 심사 기간 | 1단계는 제휴 링크 |
| 모텔 대실 | 제외 | – | 토론 결론 유지 (API 없음, 직접 계약 필요) | – |

**사업 모델**: 숙소·렌터카는 **우리가 결제를 받고(머천트) 공급사에 넷 요금을 지급**한다. 이 방식은 국내외여행업 등록(자본금 3천만원, 보증보험)이 필요할 가능성이 크다 ⚖️. 그래서 준비사항 A9를 2단계에서 **1주차 착수**로 앞당긴다.

## 2. 업무 규칙

| ID | 규칙 |
|---|---|
| BR-80 | **검색**: 통합 검색은 지역·숙소명·상품명 하나로 숙소, 렌터카, 쿠폰을 함께 찾는다. 날짜·인원은 세션에 저장해 모든 탭에 적용한다. 공급사 검색 결과는 같은 조건으로 **5분간 캐시**한다 |
| BR-81 | **가격 표시**: 목록과 상세의 모든 가격은 **세금·수수료를 포함한 총액**이다(1박 또는 대여 기간 전체). 공급사가 현장 결제 항목(예: 보험 추가)을 주면 "현장 결제"로 따로 표시한다 |
| BR-82 | **견적(quote)**: 결제 전에 공급사에 요금·재고·취소 규정을 **다시 조회**해 견적을 만든다. 견적은 **15분 유효**다. 검색 때와 금액이 다르면 결제 화면에서 바뀐 금액을 보여주고 다시 동의를 받는다. 주문은 유효한 견적으로만 만들 수 있다 |
| BR-83 | **예약 확정**: 결제 승인과 같은 트랜잭션에서 예약을 `booking` 상태로 바꾸고 outbox(`booking.create`)를 넣는다. worker는 **예약 ID를 멱등키**로 공급사에 예약을 요청한다. 타임아웃이면 재시도 전에 공급사에 우리 참조번호로 **예약 여부를 먼저 조회**한다. 공급사가 홀드(가예약)를 지원하면 결제 전에 홀드를 잡는다(어댑터 기능 플래그) |
| BR-84 | **예약 실패**: 공급사가 거절하거나 재시도가 소진되면 예약을 `failed`로 바꾸고 `refunds(kind=booking_failed, 100%)`를 만들어 **결제 금액 전액을 자동 취소**한다. 결제 후 **5분 안에 확정되지 않으면** 고객 화면에 "숙소 확인 중"을 표시하고, 30분이 지나면 운영자 큐로 보낸다 |
| BR-85 | **취소 규정 스냅샷**: 견적 시점의 취소 규정(시각별 환불 비율 구간)을 예약 행에 JSON으로 저장한다. 환불 금액은 **취소를 요청한 시각(KST)과 스냅샷**으로 서버가 계산한다. 무료 취소 기한(`free_cancel_until`)은 목록·상세·주문서·내 이용권에 항상 보여준다 |
| BR-86 | **고객 취소**: 순서는 **공급사 취소 성공 → PG 부분취소**다(쿠폰의 BR-40과 같은 체인). 취소 전에 환불 금액 미리보기를 보여준다. 공급사 취소가 기술적으로 실패하면 `needs_review`로 보낸다. 체크인(대여 시작) 이후에는 앱에서 취소할 수 없고 고객센터로 안내한다 |
| BR-87 | **공급사 쪽 취소·변경**(오버부킹, 숙소 사정): 웹훅이나 대사로 알게 되면 예약을 `cancelled_by_supplier`로 바꾸고 **전액 환불**한다. 고객에게 즉시 알리고(M-16) 비슷한 숙소를 추천하며, 운영자 큐에 올린다 |
| BR-88 | **선물하기는 쿠폰만**이다. 예약은 본인 구매만 할 수 있다(1단계). 다른 사람이 투숙하면 투숙객 정보에 그 사람을 적는다 |
| BR-89 | **혼합 주문**: 한 주문에 쿠폰과 예약을 함께 담을 수 있다. 품목별로 따로 이행하고 따로 취소한다. 일부 품목이 실패하면 **그 품목 금액만** 환불한다. 할인이 생기면 품목 금액에 비례 배분하고 끝전은 마지막 품목에 붙인다(BR-08 확장). DB는 `Σ(쿠폰 paid_amount) + Σ(예약 amount) ≤ orders.total`을 지연 제약 트리거로 보장한다 |
| BR-90 | **이용 완료**: 체크아웃(반납) 시각 다음 날 0시(KST)에 `completed`로 바꾼다. 노쇼는 공급사 통보로 `no_show`가 되며 환불하지 않는다(취소 규정에 따름) |
| BR-91 | **렌터카 운전자**: 운전자 이름과 생년만 받는다. 상품마다 만 나이·면허 경력 조건을 결제 전에 보여주고 동의를 받는다. **면허는 현장에서 확인**하고 우리는 면허번호를 저장하지 않는다 |
| BR-92 | **이용 안내**: 체크인(대여) 전날 18시에 안내 알림(M-15)을 보낸다. 주소, 체크인 시간, 주차, 연락처, 취소 기한이 지났는지를 담는다. 08~21시 규칙(BR-31)을 따른다 |
| BR-93 | **공급사 정산과 원장**: 예약 확정 시 `vendor_cost`(공급사 지급 예정, 넷 요금)를, 취소 시 `vendor_recovery`를 원장에 남긴다. 벤더 쿠폰도 같다: 발급 때 매입가(`products.cost_price`)를 `vendor_cost`로, 벤더 취소가 끝나면 한 번만 `vendor_recovery`로 남긴다. 끝난 달(KST)에 재무가 어드민 「벤더·공급사 정산」에서 상대별 정산을 만들고(원장 매입 − 회수, 벤더는 거래 ID·공급사는 예약번호 단위), 상대가 보낸 정산서 CSV(`거래ID,금액`)를 올려 건별로 대사한다(일치·금액 다름·정산서에 없음·원장에 없음). 다른 건이 있으면 사유(300자)를 남겨야 확정되고 지급액은 정산서 금액, 지급 완료는 확정한 사람과 다른 재무가 누른다. 확정·지급한 정산은 다시 만들어도 바뀌지 않는다 (0018) |
| BR-94 | **개인정보 제3자 제공**: 투숙객·운전자 이름과 연락처는 공급사에 넘어가므로 결제 전에 **제3자 제공 동의**를 받는다(공급사명 명시). 우리 쪽 연락처 암호문은 이용 완료 후 N일(⚖️) 뒤 파기한다 |
| BR-95 | **항공 연결**: 항공 탭은 출발지·도착지·날짜·인원을 우리 화면에서 받고, 제휴처 검색 결과로 이동한다. 이동 전에 "외부 사이트에서 예약·결제합니다"를 표시하고 `affiliate_clicks(placement=flight_search)`를 남긴다. 결제·취소는 제휴처 책임이며 내 이용권에는 나오지 않는다. 제휴 수수료는 끝난 달마다 재무가 제휴처 보고(이동 수·예약 수·수수료)를 우리 이동 수 옆에 기록하고, 기록한 사람과 다른 재무가 입금 확인한다(`affiliate_statements`) |

## 3. 예약 상태 (`bookings.status`)

```mermaid
stateDiagram-v2
  [*] --> pending_payment : 견적으로 주문 생성
  pending_payment --> expired : 결제 기한 30분 경과
  pending_payment --> booking : 결제 승인 (같은 tx에서 outbox booking.create)
  booking --> confirmed : 공급사 확정 (공급사 예약번호 저장, M-12)
  booking --> failed : 공급사 거절·재시도 소진 → 전액 자동 환불 (M-13)
  booking --> needs_review : 30분 넘게 미확정
  needs_review --> confirmed : 운영자 확인
  needs_review --> failed : 운영자 판단 → 전액 환불
  confirmed --> cancel_requested : 고객 취소 (스냅샷으로 환불액 계산)
  cancel_requested --> cancelled : 공급사 취소 성공 → PG 부분취소 (M-14)
  cancel_requested --> needs_review : 공급사 취소 오류
  confirmed --> cancelled_by_supplier : 공급사 사정 취소 → 전액 환불 (M-16)
  confirmed --> completed : 체크아웃 다음 날 0시
  confirmed --> no_show : 공급사 노쇼 통보
```

## 4. 처리 흐름

### S10. 숙소 예약: 검색 → 견적 → 결제 → 확정

```mermaid
sequenceDiagram
  autonumber
  actor U as 고객
  participant A as api
  participant DB as PostgreSQL
  participant P as 공급사(ONDA)
  participant T as 토스페이먼츠
  participant K as worker
  U->>A: GET /stays?region&checkIn&checkOut&adults
  A->>P: 검색 (같은 조건 5분 캐시)
  A-->>U: 숙소 목록 (총액, 무료취소 기한)
  U->>A: POST /booking-quotes {offerId, 날짜, 인원}
  A->>P: 요금·재고·취소규정 재조회 (가능하면 홀드)
  A->>DB: booking_quotes insert (15분 유효, 취소규정 스냅샷)
  A-->>U: quoteId, 총액, 바뀐 금액이면 changed=true
  U->>A: POST /orders {items:[{type:stay, quoteId, guest}, {type:coupon,...}]}
  A->>DB: 견적 유효성 확인, orders + order_items + bookings(pending_payment) (1 tx)
  U->>T: 결제창
  U->>A: POST /payments/toss/confirm
  A->>DB: payments=confirming 커밋 (BR-07)
  A->>T: 승인
  A->>DB: payments=approved, orders=paid, bookings=booking, coupons(issuing), ledger(sale), outbox(booking.create, coupon.issue) (1 tx)
  A-->>U: 결제 완료 화면 (예약 "확정 중")
  K->>P: 예약 요청 (멱등키 = booking id)
  alt 확정
    P-->>K: 공급사 예약번호
    K->>DB: bookings=confirmed, ledger(vendor_cost), outbox(M-12)
  else 거절 또는 재시도 소진
    K->>DB: bookings=failed, refunds(booking_failed) + outbox(payment.cancel)
    K->>T: 해당 품목 금액 부분취소
    K->>DB: refunds=completed, ledger(pg_cancel), outbox(M-13)
  end
```

> 렌터카도 같은 흐름이다. 공급사가 수동 확정이면 `booking` 상태가 길어지므로 BR-84의 5분·30분 규칙과 고객 안내 문구를 상품별로 둔다.

### S11. 고객 예약 취소

```mermaid
sequenceDiagram
  actor U as 고객
  participant A as api
  participant DB as PostgreSQL
  participant K as worker
  participant P as 공급사
  participant T as 토스페이먼츠
  U->>A: GET /bookings/{no}/cancel-preview
  A->>DB: 취소규정 스냅샷 + 현재 시각(KST) → 환불 비율·금액
  A-->>U: 환불 금액, 수단, 소요 기간
  U->>A: POST /bookings/{no}/cancel (Idempotency-Key)
  A->>DB: bookings=cancel_requested, refunds(booking_cancel, vendor_cancel=pending) + outbox(supplier.cancel) (1 tx)
  A-->>U: 202 접수
  K->>P: 공급사 취소 (멱등)
  alt 성공
    K->>DB: refunds=approved, outbox(payment.cancel)
    K->>DB: payments FOR UPDATE
    K->>T: 부분취소 (환불 금액)
    K->>DB: refunds=completed, bookings=cancelled, ledger(pg_cancel, vendor_recovery), outbox(M-14)
  else 공급사 오류
    K->>DB: refunds=needs_review, bookings=needs_review → 운영자
  end
```

### S12. 공급사 쪽 변경 감지

```mermaid
sequenceDiagram
  participant P as 공급사
  participant A as api(웹훅)
  participant K as worker(대사)
  participant DB as PostgreSQL
  actor U as 고객
  alt 웹훅 지원
    P->>A: 예약 취소·변경 이벤트
    A->>DB: supplier_webhook_events 저장 (중복 제거)
  else 웹훅 없음
    K->>P: 매일 04:30, 앞으로 30일 안의 확정 예약 상태 조회
  end
  K->>DB: 우리 상태와 다르면 bookings=cancelled_by_supplier, refunds(supplier_cancel, 100%) + outbox(payment.cancel)
  K->>U: M-16 "숙소 사정으로 예약이 취소되었어요" + 비슷한 숙소 링크
  K->>DB: 운영자 큐 (고객 연락)
```

## 5. API (`/api/v1`, 5장 공통 규약을 따름)

| 메서드 | 경로 | 설명 |
|---|---|---|
| GET | `/search?q=&checkIn=&checkOut=&adults=` | 통합 검색 → `{ stays[], cars[], coupons[], counts }` (BR-80) |
| GET | `/stays?region=&checkIn=&checkOut=&adults=&freeCancel=&sort=` | 숙소 목록. 가격은 총액(BR-81), `freeCancelUntil`, `nearbyCouponCount` 포함 |
| GET | `/stays/{stayId}?checkIn=&checkOut=&adults=` | 숙소 상세와 객실별 요금(`offers[]`: offerId, 총액, 남은 객실, 취소 규정 요약), 근처 쿠폰 |
| GET | `/cars?pickupAt=&returnAt=&location=` | 렌터카 목록 (차종, 총액, 보험 포함 여부, 운전자 조건) |
| POST | `/booking-quotes` | `{ offerId, checkIn, checkOut, adults }` 또는 렌터카 조건 → `{ quoteId, kind, amount, previousAmount, changed, cancelPolicy, freeCancelUntil, expiresAt, conditions[] }` (BR-82) |
| POST | `/orders` | items에 예약 품목 추가: `{ type: "stay", quoteId, guest: { name, phone } }`, `{ type: "car", quoteId, driver: { name, birthYear } }`. 쿠폰 품목과 섞을 수 있음(BR-89). `agreedTermIds`에 제3자 제공 동의 필수(BR-94) |
| GET | `/me/trips?tab=upcoming\|past\|sent` | 내 이용권: 예약과 쿠폰을 **이용일(쿠폰은 만료일) 순**으로 합친 목록. 예약 옆에 같은 지역에서 쓸 수 있는 쿠폰을 묶어 줌 |
| GET | `/bookings/{bookingNo}` | 예약 상세 (상태, 공급사 예약번호, 주소, 체크인 안내, 취소 기한, actions[]) |
| GET | `/bookings/{bookingNo}/cancel-preview` | `{ refundRateBps, refundAmount, method, expectedBy, cancellable, disabledReason }` (BR-85) |
| POST | `/bookings/{bookingNo}/cancel` | Idem → **202** `{ refundId, refundAmount, status }` (BR-86) |
| GET | `/flights/handoff?from=&to=&date=&adults=` | 제휴처 검색 URL과 외부 이동 안내 문구 (BR-95) |

오류 코드 추가: `QUOTE_EXPIRED`(409), `PRICE_CHANGED`(409, 새 금액 포함), `SOLD_OUT`(409), `NOT_CANCELLABLE`(409, 체크인 이후), `GIFT_NOT_ALLOWED`(422, 예약을 선물로 주문).

**어드민**: `GET /bookings?status=&supplier=`, `POST /bookings/{id}/confirm-manually`, `POST /bookings/{id}/fail`(전액 환불), `GET/POST /suppliers`, `POST /suppliers/{code}/pause`(판매 중지 스위치), `GET /reports/supplier-reconciliation?month=`.

**웹훅**: `POST /webhooks/suppliers/{code}` — 서명 검증 → `supplier_webhook_events` 저장 → 공급사 조회 API로 재확인 후 반영(토스 웹훅과 같은 원칙).

**어댑터 트레이트**

```rust
trait BookingSupplier {
    fn capabilities(&self) -> Caps;               // supports_hold, instant_confirm, has_webhook
    async fn search(&self, q: SearchQuery) -> Vec<Offer>;
    async fn quote(&self, offer_id, stay: StayQuery) -> Quote;      // 요금·재고·취소규정 재확인
    async fn hold(&self, quote_id) -> Option<HoldRef>;              // 지원 시
    async fn book(&self, booking_id /* 멱등키 */, quote, guest) -> BookResult;
    async fn find_by_ref(&self, booking_id) -> Option<SupplierBooking>;
    async fn cancel(&self, supplier_ref, idem_key) -> CancelResult;
}
```

ONDA 어댑터, 렌터카 제휴사 어댑터, **mock 어댑터**(지연, 거절, 타임아웃 후 실제 확정, 가격 변동, 공급사 취소를 일부러 만듦)를 둔다.

## 6. 데이터 모델 (schema.sql §9)

| 테이블 | 내용 |
|---|---|
| `suppliers` | 공급사(코드, 종류 stay·car·flight, 연동 방식 api·affiliate, 판매 중지 여부) |
| `booking_quotes` | 견적. 공급사 offer, 일정, 인원, 금액, **취소 규정 스냅샷**, `expires_at`(15분), 홀드 참조 |
| `bookings` | 예약 1건 = 주문 품목 1개(`order_item_id` UNIQUE). 상태, 일정(`start_at < end_at`), 금액·넷 요금, 취소 규정 스냅샷, `free_cancel_until`, 공급사 예약번호(UNIQUE), 투숙객·운전자 정보(암호문 파기 가능) |
| `booking_events` | 상태 이력 (append-only) |
| `supplier_webhook_events` | 공급사 웹훅 원문 (중복 제거, 1년 후 파기) |

기존 테이블 변경: `order_items.item_type`(coupon·stay·car)과 쿠폰 전용 컬럼의 NULL 허용, `refunds.booking_id`(쿠폰 또는 예약 중 정확히 하나), 환불 종류 `booking_cancel`·`booking_failed`·`supplier_cancel`, `ledger_entries.booking_id`, 금액 합계 트리거에 예약 금액 포함, 약관 종류 `travel_terms`·`privacy_third_party`, 제휴 클릭 위치 `flight_search`.

## 7. 화면 (디자인 시안 v0.1 기준)

| 화면 | 시안 | 상태 |
|---|---|---|
| 홈 (통합 검색, 예약·쿠폰 카테고리, 오늘 이용권, 지역 묶음) | 홈 | ✅ |
| 숙소 검색 결과 (탭: 숙소·렌터카·쿠폰, 무료취소 필터, 총액) | 숙소 검색 결과 | ✅ |
| 숙소 상세 (객실 선택, 근처 쿠폰 함께 담기, 취소 규정) | 숙소 상세 | ✅ |
| 통합 주문서 (예약 + 쿠폰, 투숙객, 제3자 제공 동의) | 통합 주문서 | ✅ 제3자 제공 동의 포함 |
| 결제 완료 (예약 확정·쿠폰 발송 상태) | 결제 완료 | ✅ |
| 내 이용권 (예약 + 쿠폰 타임라인) | 내 이용권 | ✅ |
| 예약 취소 (미리보기 → 신청 → 진행 단계) | 취소·환불 | ✅ `BookingCancel` |
| 렌터카 검색·상세 (운전자 조건) | 렌터카 목록·상세 | ✅ `Car`, `CarDetail` |
| 항공 검색 → 제휴처 이동 | 항공 | ✅ `Flight` |
| 가격 변동 안내, 예약 확정 대기, 공급사 취소 안내 | 가격 변경, 확정 대기 | ✅ `PriceChange`, `ConfirmWait` · 공급사 취소 안내는 추가 필요 |

## 8. 일정 영향

예약을 넣으면 개발량이 약 5주 늘어난다(공급사 어댑터 2개, 검색·견적, 예약 상태 머신, 취소, 공급사 대사, 화면 6~8개). 계약과 등록도 길다(여행업 등록 1~2개월, ONDA 계약·연동 약 1~2개월). 개발자를 4명으로 늘려 예약 백엔드를 한 사람이 전담하는 것으로 **MVP 기간 17주를 확정**했다(D1, 2026-12-17, 기획서 §11). 이후 가맹점 어드민·직접 계약 숙소·대리 예약을 1단계에 더해 **19주로 확정**했다(O-14 A안).
