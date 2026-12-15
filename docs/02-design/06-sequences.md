# 06. 주요 처리 흐름 (시퀀스)

<a id="s1"></a>
## S1. 선물 구매 → 결제 → 발급 → 발송 (정상 흐름)

```mermaid
sequenceDiagram
  autonumber
  actor B as 구매자
  participant W as shop(웹)
  participant A as api
  participant DB as PostgreSQL
  participant T as 토스페이먼츠
  participant K as worker
  participant V as 쿠폰 벤더
  participant S as 솔라피
  actor R as 받는 분

  B->>W: 받는 분·카드 입력, [결제하기]
  W->>A: POST /orders (Idempotency-Key)
  A->>DB: 주문·받는 분·카드·약관동의 저장, 직접상품 재고 차감 (1 tx)
  A-->>W: orderNo, total, toss 파라미터
  W->>T: 결제창 호출 (orderId=orderNo, amount)
  T-->>W: successUrl?paymentKey&orderId&amount
  W->>A: POST /payments/toss/confirm (Idempotency-Key)
  A->>DB: 주문 조회 — amount == total ? (BR-03)
  A->>T: POST /v1/payments/confirm (Idempotency-Key=orderNo)
  T-->>A: 승인 완료
  rect rgb(235, 245, 235)
  note over A,DB: 하나의 트랜잭션 (BR-20)
  A->>DB: payments=approved, orders=paid
  A->>DB: coupons N장 insert (status=issuing, link_token_hash)
  A->>DB: outbox insert (coupon.issue × N)
  end
  A-->>W: paid + 쿠폰별 issuing
  W-->>B: 결제 완료 화면 (발송 상태 폴링)

  K->>DB: outbox 가져오기 (FOR UPDATE SKIP LOCKED)
  alt 벤더 상품
    K->>V: 발급 요청 (tr_id = coupon id 기반, BR-21)
    V-->>K: 쿠폰번호(PIN)
  else 직접 계약 상품
    K->>K: 12자리 번호 생성 (BR-23)
  end
  K->>DB: coupons=active, code_enc/hash, outbox(notification.send) insert (1 tx)
  K->>S: 알림톡 발송 (실패 시 LMS 대체, BR-25)
  S-->>K: 접수 (messageId)
  K->>DB: notifications=accepted
  S-->>R: 알림톡 / LMS
  S->>A: 웹훅: 도달 결과
  A->>DB: notifications=delivered
```

> 링크 토큰 원문은 쿠폰 행을 만들 때 생성하고, 해시만 DB에 저장한다. 원문은 `notification.send` 작업의 payload(outbox)에만 담겨 문자에 들어간다. 발송이 끝나면 payload에서 토큰을 지운다. 재발송할 때는 새 토큰을 만들고 해시를 교체한다. 이전 링크는 무효가 된다.

## S2. 발급 실패 → 자동 보상 (BR-22)

```mermaid
sequenceDiagram
  participant K as worker
  participant V as 쿠폰 벤더
  participant DB as PostgreSQL
  participant T as 토스페이먼츠
  participant S as 솔라피
  loop 최대 8회, 지수 백오프 (약 1시간)
    K->>V: 발급 요청 (같은 tr_id)
    V-->>K: 오류 / 타임아웃
    K->>DB: outbox attempts+1, next_run_at 연기
  end
  K->>DB: coupon=issue_failed, outbox(payment.cancel) insert (1 tx)
  K->>T: 부분취소 (금액=paid_amount, Idempotency-Key=cancel id)
  T-->>K: 취소 완료
  K->>DB: payment_cancellations=succeeded, orders.refunded_total 증가, 상태 갱신
  K->>S: 구매자에게 "발급 실패로 자동 환불" 안내 (M-08)
```

> 벤더가 타임아웃을 냈지만 실제로는 발급이 된 경우가 있을 수 있다. 그래서 같은 `tr_id`로 **발급 여부를 먼저 조회**한 뒤 재시도한다. 이렇게 하면 쿠폰이 두 번 발급되지 않는다.

## S3. 발송 결과 확인과 대체 발송 (BR-27, BR-28)

```mermaid
sequenceDiagram
  participant K as worker
  participant S as 솔라피
  participant A as api(웹훅)
  participant DB as PostgreSQL
  K->>S: 알림톡 (disableSms=false, 대체 LMS 문구 포함)
  S-->>K: 접수 messageId
  alt 웹훅 수신
    S->>A: 결과 (알림톡 성공 또는 LMS 대체 성공/실패)
    A->>DB: delivered / failed, channel_used 기록
  else 10분이 지나도 웹훅 없음
    K->>S: 결과 조회 (notifications.reconcile)
    S-->>K: 결과
    K->>DB: 상태 갱신
  end
  opt 최종 실패
    K->>DB: 운영자 실패 대기열 (F-802), 쿠폰 페이지에 "재발송" 안내
  end
```

## S4. 7일 청약철회 (BR-40)

```mermaid
sequenceDiagram
  actor B as 구매자
  participant A as api
  participant DB as PostgreSQL
  participant K as worker
  participant V as 쿠폰 벤더
  participant T as 토스페이먼츠
  B->>A: POST …/withdraw (Idempotency-Key)
  A->>DB: 조건 확인: 구매자 본인, active, 발급 후 7일 이내
  A->>DB: coupon=refund_pending (조건부 UPDATE), outbox(vendor.cancel → payment.cancel)
  A-->>B: 접수됨 (보통 수 초 안에 완료)
  K->>V: 벤더 쿠폰 취소 (직접 상품이면 생략)
  V-->>K: 취소 성공 (이미 사용된 쿠폰이면 실패 → 쿠폰을 used로 바꾸고 철회 불가 안내)
  K->>T: 부분취소 paid_amount
  K->>DB: coupon=cancelled, 직접 상품 재고 복원, 결제·주문 금액 갱신
  K->>B: 취소 완료 알림 (M-08)
```

## S5. 만료 통지와 만료 처리 (BR-50, BR-51)

```mermaid
sequenceDiagram
  participant K as worker(스케줄)
  participant DB as PostgreSQL
  participant S as 솔라피
  Note over K: 매일 10:00 KST
  K->>DB: active 쿠폰 중 valid_until - today ∈ {30, 7, 1}
  K->>DB: expiry_notices insert ON CONFLICT DO NOTHING (구매자, 받는 분)
  K->>DB: 새로 들어간 행마다 outbox(notification.send M-04~06)
  K->>S: 발송 (만료일, 연장 방법, 환불 기준 포함)
  Note over K: 매일 00:05 KST
  K->>DB: UPDATE coupons SET status='expired' WHERE status='active' AND valid_until < today
  K->>DB: coupon_events 기록
```

## S6. 만료 후 환불 (BR-42)

```mermaid
sequenceDiagram
  actor R as 받는 분 또는 구매자
  participant A as api
  participant DB as PostgreSQL
  actor O as 운영자(finance)
  R->>A: OTP 인증 (purpose=refund) → guest 토큰
  R->>A: POST /g/{token}/refund-requests {계좌}
  A->>DB: 신청자 번호 해시가 구매자 또는 받는 분과 일치하는지 확인
  A->>DB: 환불율 계산 (≤5만원 90%, >5만원 95%), refund_requests insert, coupon=refund_pending
  A-->>R: 환불 예정 금액, 지급 예정일
  O->>A: 승인 → 계좌 이체(은행 시스템) → [지급 완료] 기록
  A->>DB: refund_requests=paid, coupon=refunded, account_enc 파기 예약
  A->>R: 환불 완료 알림 (M-08)
```

## S7. 가맹점 사용 처리 — 직원 확인 (BR-45)

```mermaid
sequenceDiagram
  actor R as 받는 분
  actor M as 가맹점 직원
  participant A as api
  participant DB as PostgreSQL
  R->>M: 쿠폰 화면 제시
  alt 받는 분 화면에서 직원 확인
    M->>A: POST /g/{token}/staff-redeem {pin}
    A->>DB: 잠금 상태 확인 → 해당 상품 가맹점의 PIN 검증
  else 가맹점 앱에서 처리
    M->>A: GET /partner/v1/coupons/lookup?code= → POST …/redeem
  end
  A->>DB: UPDATE coupons SET status='used', used_at, used_merchant_id WHERE id=? AND status='active'
  A-->>M: 사용 완료 (이미 사용된 쿠폰이면 409와 사용 시각 표시)
```

## S8. B2B 대행 발송 (BR-70~72)

```mermaid
sequenceDiagram
  actor O as 운영자(ops)
  participant A as api
  participant DB as PostgreSQL
  participant K as worker
  O->>A: 캠페인 생성 (고객사, 상품)
  O->>A: CSV 업로드
  A-->>O: 검증 결과 (정상 n, 형식오류·중복 m)
  O->>A: 결제 확인 (선결제 입금 확인 또는 후불 한도 체크)
  A->>DB: orders(channel=b2b, paid) + recipients + coupons(issuing) + outbox (1,000건 단위 트랜잭션)
  K->>K: S1과 같은 발급·발송 (템플릿 M-10)
  O->>A: 진행 현황 / 결과 리포트 CSV
```
