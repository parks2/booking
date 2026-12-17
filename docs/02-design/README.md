# ② 설계·분석 (v1.3)

> **v1.3 (2026-12-17)**: 쿠폰 발송 방식 3가지(D8) — 쿠폰 페이지 링크 / 바코드 이미지 / 문자 쿠폰번호를 상품별로 선택, SMS는 쿠폰번호. 상품 등록·상세페이지 어드민(F-813, BR-75~79). 바코드는 직접 생성하고 바코드 이미지 생성기(F-812)로 꾸민다. BR-25a~g, 스키마 v1.3(테이블 44개, 제약 68/68), 어드민 API.
> **v1.2 (2026-12-17)**: 예약(숙소·렌터카) 1단계 포함(D6), 하단 5탭(D7). 예약 설계를 [07-booking.md](07-booking.md)로 신설하고 스키마를 v1.2(테이블 42개, 제약 39/39)로 올렸다.

> v1.0 초안(2026-12-15) → 설계 검토(CTO·법무·디자이너) → **v1.1**(2026-12-16). 검토 결함 45건을 R-01~R-30으로 묶어 모두 반영했다. 자세한 내용은 [검토 조치 결과](reviews/00-review-resolution.md).

| # | 문서 | 내용 |
|---|---|---|
| 01 | [요구사항 명세](01-requirements.md) | 업무 규칙 BR-01~72, 상태 머신(쿠폰·주문·결제·메시지·환불), 권한표 |
| 02 | [정보구조·화면 흐름](02-ia-flows.md) | 앱 3종(shop·partner·admin), 사이트맵, 여정 J1~J5, UX 원칙, 상태 × 보는 사람 매트릭스, 앱·접근성 → **디자인 입력** |
| 03 | [시스템 아키텍처](03-architecture.md) | 구성도, worker 작업·토픽 정책, 결제 복구 함수, 저장소 구조, ADR-01~11, 배포·관측성 |
| 04 | [데이터 모델](04-data-model.md) | ERD, DB 제약 25개 검증 결과, 개인정보 보존·파기 매트릭스 |
| 05 | [API 명세](05-api.md) | shop·partner·admin·webhook 엔드포인트, 오류 코드, 외부 연동 트레이트 |
| 06 | [시퀀스](06-sequences.md) | S1 결제→발급→발송, S2 발급 실패 보상, S3 발송 결과, S4 청약철회, S5 만료, S6 환불, S7 사용 처리, S8 B2B, S9 결제 복구 |
| 07 | [예약](07-booking.md) | 숙소·렌터카·항공 범위, BR-80~95, 예약 상태, S10~S12, 예약 API, 어댑터, 테이블 |
| 08 | [가맹점 어드민](08-partner-admin.md) | 가맹점 어드민, 직접 계약 숙소(승인형 예약·재고 캘린더), 상담원 대리 예약, 가맹점 예약 안내(문자·팝업, 실시간 SSE) — BR-100~115, S13·S14 |
| – | [schema.sql](schema.sql) | DDL v1.3, 테이블 49개 (PostgreSQL 16 적용 검증 완료) |
| – | [schema_checks.sql](schema_checks.sql) | DB 제약 시나리오 68개 (68/68 통과) |
| – | [reviews/](reviews/) | 설계 검토 원문 3건과 조치 결과 |

## 기능 → 설계 추적표 (핵심)

| 기능 | 업무 규칙 | API | 시퀀스 | 테이블 |
|---|---|---|---|---|
| F-206 결제 | BR-03~09 | `POST /orders`, `POST /payments/toss/confirm` | S1, S9 | orders, payments, ledger_entries, idempotency_keys |
| F-301 발급 | BR-20~23 | (worker) | S1, S2 | coupons, outbox |
| F-302~309 발송 (방식 3가지) | BR-25~30, BR-25a~g | `POST /g/{token}/resend` | S1, S3 | notifications, message_templates, coupons.delivery_mode |
| F-704~711, F-1013~1018 가맹점 어드민·어드민 예약 | BR-100~115 | `/api/partner/v1/*`, `/admin/bookings`, `/assisted/*`, `/direct-stays/*` | S13, S14 | room_types, room_rates, partner_* |
| F-813 상품 등록·상세페이지 | BR-75~79 | `/products/*` (basic·detail·delivery·status) | – | products |
| F-812 바코드 이미지 생성기 | BR-25b, BR-25e, BR-25g | `/mms-templates/*` | – | mms_image_templates, mms_image_template_versions |
| F-809~811 어드민 발송 방식 | BR-25b~d | `/products/{id}/mms-*`, `PUT /vendors/{code}/delivery-mode` | – | products.delivery_mode·mms_image_key |
| F-401~406 쿠폰 페이지 | BR-24, 41, 45, 47 | `/g/{token}/*` | S7 | coupons |
| F-503 청약철회 | BR-40 | `POST …/withdraw` (202) | S4 | refunds, ledger_entries |
| F-504 연장 | BR-41 | `POST /g/{token}/extend` (202) | – | coupon_extensions |
| F-505·506 환불 | BR-42~44, 43a | `GET …/refund-preview`, `POST /g/{token}/refund-requests` | S6 | refunds, ledger_entries |
| F-601 만료 통지 | BR-50·51 | (worker) | S5 | expiry_notices |
| F-602·603 개인정보 | BR-52~55 | (worker) | – | *_enc 컬럼, *_purged_at |
| F-702 가맹점 | BR-45·46 | `/api/partner/v1/*` | S7 | coupons, merchant_users, merchant_access_logs |
| F-806 B2B | BR-70~72 | `/api/admin/v1/b2b/*` | S8 | b2b_clients, b2b_campaigns, b2b_campaign_rows, orders |
| F-807 정산 | BR-60·61 | `/api/admin/v1/settlements/*` | – | merchant_settlements |
| F-1001~1003 검색·숙소 | BR-80·81 | `GET /search`, `/stays*` | S10 | (공급사 API, 캐시) |
| F-1005~1007 견적·예약 | BR-82~84, 89, 94 | `POST /booking-quotes`, `POST /orders` | S10 | booking_quotes, bookings, ledger_entries |
| F-1008 내 이용권 | BR-92 | `GET /me/trips` | – | bookings, coupons |
| F-1009·1010 예약 취소 | BR-85~87 | `/bookings/{no}/cancel*` | S11, S12 | refunds, booking_events |
| F-903 항공 연결 | BR-95 | `GET /flights/handoff` | – | affiliate_clicks |

## 설계 단계 남은 일

- [ ] 디자인: 브리프 접수 → 디자인 시스템 → 와이어프레임(02 문서 기준)
- [ ] ⚖️ 법률 의견서 결과 반영: BR-09(비회원 한도), BR-40(철회 기산일), BR-41(만료 후 연장), BR-42(원 미만 처리), BR-43(만료 전 환불율), BR-50(통지 시점), BR-52(파기 기간), O-7(신탁·보증), O-8(세무)
- [ ] 벤더 API 문서 확보 → `CouponVendor` 트레이트 세부 확정 (그 전까지 mock)
- [ ] 솔라피의 요청 ID 기반 처리 여부 조회 지원 확인 (BR-28)
- [x] 설계 리뷰 (CTO·법무·디자이너) → v1.1 반영
- [ ] 사용자 확정 → ③ 개발
