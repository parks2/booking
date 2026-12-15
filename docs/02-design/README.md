# ② 설계·분석

| # | 문서 | 내용 |
|---|---|---|
| 01 | [요구사항 명세](01-requirements.md) | 업무 규칙 BR-01~72, 상태 머신(쿠폰·주문·메시지·환불), 권한표 |
| 02 | [정보구조·화면 흐름](02-ia-flows.md) | 앱 3종(shop·partner·admin), 사이트맵, 여정 J1~J5, UX 원칙 → **디자인 입력** |
| 03 | [시스템 아키텍처](03-architecture.md) | 구성도, worker 작업 목록, 저장소 구조, ADR-01~11, 배포·관측성 |
| 04 | [데이터 모델](04-data-model.md) | ERD, DB 제약으로 보장하는 규칙, 개인정보 저장 방식 |
| 05 | [API 명세](05-api.md) | shop·partner·admin·webhook 엔드포인트, 오류 코드, 외부 연동 트레이트 |
| 06 | [시퀀스](06-sequences.md) | S1 결제→발급→발송, S2 발급 실패 보상, S3 발송 결과, S4 청약철회, S5 만료, S6 환불, S7 사용 처리, S8 B2B |
| – | [schema.sql](schema.sql) | DDL (PostgreSQL 16 적용 검증 완료) |

## 기능 → 설계 추적표 (핵심)

| 기능 | 업무 규칙 | API | 시퀀스 | 테이블 |
|---|---|---|---|---|
| F-206 결제 | BR-03·04·05 | `POST /orders`, `POST /payments/toss/confirm` | S1 | orders, payments, idempotency_keys |
| F-301 발급 | BR-20~23 | (worker) | S1, S2 | coupons, outbox |
| F-302~305 발송 | BR-25~30 | `POST /g/{token}/resend` | S1, S3 | notifications, message_templates |
| F-401~406 쿠폰 페이지 | BR-24, 41, 45, 47 | `/g/{token}/*` | S7 | coupons |
| F-503 청약철회 | BR-40 | `POST …/withdraw` | S4 | payment_cancellations |
| F-504 연장 | BR-41 | `POST /g/{token}/extend` | – | coupon_extensions |
| F-505·506 환불 | BR-42~44 | `POST /g/{token}/refund-requests` | S6 | refund_requests |
| F-601 만료 통지 | BR-50·51 | (worker) | S5 | expiry_notices |
| F-602·603 개인정보 | BR-52·53 | (worker) | – | *_enc 컬럼 |
| F-702 가맹점 | BR-45·46 | `/api/partner/v1/*` | S7 | coupons, merchant_users |
| F-806 B2B | BR-70~72 | `/api/admin/v1/b2b/*` | S8 | b2b_clients, orders |
| F-807 정산 | BR-60·61 | `/api/admin/v1/settlements/*` | – | merchant_settlements |

## 설계 단계 남은 일

- [ ] 디자인: 브리프 접수 → 디자인 시스템 → 와이어프레임(02 문서 기준)
- [ ] ⚖️ 법률 의견서 결과 반영: BR-41(만료 후 연장 가능 여부), BR-42(원 미만 처리), BR-43(만료 전 환불율), BR-50(통지 시점), BR-52(파기 기간)
- [ ] 벤더 API 문서 확보 → `CouponVendor` 트레이트 세부 확정
- [ ] 설계 리뷰 (CTO·법무 관점) → 확정 후 ③ 개발
