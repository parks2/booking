# 06. 주요 처리 흐름 (시퀀스)

> **v1.1**: S1에 `confirming` 단계 추가, S9 결제 복구 신설(R-01), S4 벤더 취소 → PG 취소 체인(R-03), S5 범위 조회(R-11), S6 벤더 재조회·예금주 확인·2인 지급(R-04·21), S8 선결제·청크 재개(R-08).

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
  A->>DB: payments=confirming 커밋 (BR-07)
  A->>T: POST /v1/payments/confirm (Idempotency-Key=orderNo)
  alt 승인 응답 수신
    T-->>A: 승인 완료
    rect rgb(235, 245, 235)
    note over A,DB: 하나의 트랜잭션 (BR-20), 주문 FOR UPDATE
    A->>DB: payments=approved, orders=paid
    A->>DB: coupons N장 insert (status=issuing, paid_amount 배분, BR-08)
    A->>DB: ledger_entries(sale), outbox insert (coupon.issue × N)
    end
    A-->>W: 200 paid + orderAccessToken
  else 타임아웃·5xx
    A-->>W: 202 confirming → 결제 확인 중 화면 (S9가 마무리)
  end
  W-->>B: 결제 완료 화면 (발송 상태 폴링)

  K->>DB: outbox 가져오기 (FOR UPDATE SKIP LOCKED)
  alt 벤더 상품
    K->>V: 발급 요청 (tr_id = coupon id 기반, BR-21)
    V-->>K: 쿠폰번호(PIN)
  else 직접 계약 상품
    K->>K: 12자리 번호 생성 (BR-23)
  end
  K->>DB: coupons=active, code_enc/hash, outbox(notification.send) insert (1 tx, 완료는 attempts 펜싱)
  K->>DB: notifications=sending, provider_request_id 커밋 (BR-28)
  K->>K: 링크 토큰 계산 = HMAC(coupon_id, token_version) (BR-24)
  K->>S: 알림톡 발송 (실패 시 LMS 대체, BR-25)
  S-->>K: 접수 (messageId)
  K->>DB: notifications=accepted
  S-->>R: 알림톡 / LMS
  S->>A: 웹훅: 도달 결과
  A->>DB: notifications=delivered, coupons.delivered_at
```

> 링크 토큰은 저장하지 않는다. 발송할 때마다 `coupon_id`와 `token_version`으로 HMAC을 계산해 문자에 넣는다. 그래서 재발송과 만료 통지가 **같은 링크**를 쓴다. outbox payload에는 쿠폰 ID만 있다. 운영자가 링크를 재발급하면 `token_version`이 올라가 이전 링크는 `410 reissued`가 된다.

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
  K->>DB: on_dead: coupon=issue_failed, refunds(kind=issue_failed, pg_cancel) + outbox(payment.cancel) (1 tx)
  K->>DB: payments FOR UPDATE
  K->>T: 부분취소 (금액=paid_amount, Idempotency-Key=refunds.pg_idempotency_key)
  T-->>K: 취소 완료
  K->>DB: refunds=completed, ledger(pg_cancel), orders.refunded_total 증가, 상태 갱신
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
  K->>DB: notifications=sending + provider_request_id 커밋
  K->>S: 알림톡 (disableSms=false, 대체 LMS 문구 포함)
  alt 응답 유실 후 재시도
    K->>S: provider_request_id로 처리 여부 조회 → 이미 접수됐으면 재발송 안 함
  end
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
  actor R as 받는 분
  B->>A: POST …/withdraw (Idempotency-Key)
  A->>DB: 조건 확인: 구매자 본인, active, delivered_at(없으면 발급일) + 7일 이내
  A->>DB: refunds(withdrawal_7d, pg_cancel) + coupon=refund_pending (조건부 UPDATE) + outbox (1 tx)
  A-->>B: 202 접수됨 (보통 수 초 안에 완료)
  alt 벤더 상품
    K->>V: vendor.cancel
    alt 취소 성공
      K->>DB: refunds.vendor_cancel=succeeded, status=approved, outbox(payment.cancel) (1 tx)
    else 이미 사용됨
      K->>DB: refunds=rejected(failed_used), coupon=used
      K->>B: "이미 사용된 쿠폰이라 취소할 수 없어요"
    else 기술 오류 (재시도 소진)
      K->>DB: refunds=needs_review(failed_error) → 운영자 판단
    end
  else 직접 상품
    A->>DB: (접수 tx에서) refunds=approved, outbox(payment.cancel)
  end
  K->>DB: payments FOR UPDATE (같은 결제의 취소를 한 번에 하나씩)
  K->>T: 부분취소 paid_amount (Idempotency-Key=refunds.pg_idempotency_key)
  K->>DB: refunds=completed, coupon=cancelled, ledger(pg_cancel), 재고 복원, 금액 갱신 (1 tx)
  K->>B: 취소 완료 알림 (M-08)
  K->>R: "선물이 취소되었어요" (M-11)
  Note over K,DB: 접수 후 2영업일이 지나도 completed가 아니면 refunds.sla_alert가 운영자에게 경보
```

## S5. 만료 통지와 만료 처리 (BR-50, BR-51)

```mermaid
sequenceDiagram
  participant K as worker(스케줄)
  participant DB as PostgreSQL
  participant S as 솔라피
  Note over K: 매일 10:00 KST (+15:00 재시도)
  K->>DB: active 쿠폰 중 valid_until - 회차일수 ≤ today(KST)이고 아직 없는 회차 (범위 조회로 밀린 회차 따라잡기)
  K->>DB: expiry_notices insert ON CONFLICT DO NOTHING
  Note right of DB: 받는 분: 쿠폰 단위 / 구매자: 주문 단위로 묶음, 같은 phone_hash·회차는 1건
  K->>DB: 새로 들어간 행마다 outbox(notification.send M-04~06), not_before = 08~21시 창
  K->>S: 발송 (만료일, 연장 방법, 환불 기준, 같은 쿠폰 링크)
  S-->>K: 도달 결과 → expiry_notices.status 갱신, 실패면 다음 실행에서 재발송
  Note over K: 매일 00:05 KST
  K->>DB: UPDATE coupons SET status='expired' WHERE status='active' AND valid_until < today(KST)
  K->>DB: coupon_events 기록 (append-only)
```

## S6. 만료 후 환불 (BR-42)

```mermaid
sequenceDiagram
  actor R as 받는 분 또는 구매자
  participant A as api
  participant DB as PostgreSQL
  participant V as 쿠폰 벤더
  actor O1 as 운영자 A (승인)
  actor O2 as 운영자 B (지급)
  R->>A: GET /g/{token}/refund-preview → 환불율·금액·지급 예정일
  R->>A: OTP 인증 (purpose=refund) → guest 토큰
  R->>A: POST /g/{token}/refund-requests {계좌, 수집 동의}
  A->>DB: 신청자 번호 해시가 구매자 또는 받는 분과 일치하는지 확인
  A->>V: 벤더 상태 동기 조회 (사용됨이면 409 ALREADY_USED)
  A->>DB: 환불율 계산 (≤5만원 90%, >5만원 95%), refunds(after_expiry, bank_transfer) insert, coupon=refund_pending, 동의 기록
  A-->>R: 202 환불 예정 금액, 지급 예정일
  A->>A: 예금주 조회 API → holder_verified_at (불일치면 계좌 재입력 요청)
  O1->>A: 승인 → 벤더 상태 재조회 → refunds=approved (approved_by)
  O2->>A: 계좌 이체(은행 시스템) 후 [지급 완료] (10만원↑이면 O1과 달라야 함, DB CHECK)
  A->>DB: refunds=completed, coupon=refunded, ledger(bank_refund), orders.refunded_total, account_enc 파기 (1 tx)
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
    A->>DB: 쿠폰 잠금·가맹점 잠금 확인 → 그 가맹점 직원들의 PIN 중 일치 검증 (실패 시 카운트 증가)
  else 가맹점 앱에서 처리 (권장)
    M->>A: GET /partner/v1/coupons/lookup?code= (QR 스캔 또는 입력) → POST …/redeem {pin}
    A->>DB: merchant_access_logs 기록 → 처리한 직원 본인의 PIN 검증 (쿠폰·가맹점 두 단위 실패 횟수)
  end
  A->>DB: UPDATE coupons SET status='used', used_at, used_merchant_id WHERE id=? AND status='active'
  A->>DB: coupon_events(active→used, actor=merchant). 정산은 사용 확인된 쿠폰으로 월 정산 때 만든다(BR-60)
  A-->>M: 사용 완료 (이미 사용된 쿠폰이면 409와 사용 시각 표시)
  Note over R: 사용 완료 화면에 실시간 시계·애니메이션 (캡처 위조 방지)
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
  A->>DB: b2b_campaign_rows (검증된 행만, CSV 원본은 저장 안 함)
  O->>A: 선결제 입금 확인 (후불은 Phase 2)
  O->>A: 발송 실행 (08~21시 밖이면 예약)
  loop 1,000건 청크마다
    A->>DB: orders/recipients/coupons(issuing)/outbox + b2b_campaigns.issued_rows 갱신 (1 tx)
  end
  Note over A,DB: 중간에 끊기면 issued_rows부터 이어서 (resume)
  K->>K: S1과 같은 발급·발송 (템플릿 M-10)
  O->>A: 진행 현황 / 결과 리포트 CSV
```

<a id="s9"></a>
## S9. 결제 승인 복구 (BR-07, R-01)

승인 응답을 받지 못했거나, 사용자가 결제 후 창을 닫았거나, 서버가 승인 직후 죽은 경우를 하나의 함수로 맞춘다.

```mermaid
sequenceDiagram
  participant C as 호출자<br/>(confirm 재시도 · 토스 웹훅 · 1분 배치)
  participant A as recover_payment
  participant DB as PostgreSQL
  participant T as 토스페이먼츠
  C->>A: recover_payment(orderNo)
  A->>DB: BEGIN, orders FOR UPDATE
  alt payments.status ≠ confirming
    A-->>C: 이미 처리됨 (끝)
  else confirming
    A->>T: GET /v1/payments/orders/{orderNo}
    alt DONE (승인됨)
      A->>DB: payments=approved, orders=paid, coupons(issuing)·ledger(sale)·outbox — S1과 같은 코드
    else 미승인·취소·만료
      A->>DB: payments=failed, orders=payment_failed, 재고 복원
    else 조회 실패
      A->>DB: 그대로 둠 (다음 주기 재시도, 30분 넘으면 운영자 경보)
    end
    A->>DB: COMMIT
  end
```

> `orders.expire_pending` 배치도 `confirming` 결제가 있는 주문은 바로 만료시키지 않고 이 함수를 먼저 부른다. 돈은 받았는데 주문이 만료되는 일을 막기 위해서다.
