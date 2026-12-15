-- =====================================================================
-- 쿠폰 선물 채널 — 데이터베이스 스키마 설계안 (PostgreSQL 16+)
-- 설계 문서: docs/02-design/04-data-model.md
-- 개발 단계에서 server/migrations/ 로 옮겨 sqlx migrate 로 적용한다.
--
-- 공통 규칙
--  * PK: uuid (애플리케이션에서 UUIDv7 생성 → 시간순 정렬)
--  * 금액: BIGINT 원 단위, CHECK (>= 0)
--  * 시각: timestamptz (UTC 저장, 화면에서 KST 표시)
--  * 개인정보(휴대폰·계좌): 앱에서 AES-256-GCM 암호화(*_enc) + 검색용 HMAC(*_hash) + 표시용 마스킹(*_masked)
--  * 상태값: text + CHECK (Rust enum 과 1:1)
-- =====================================================================

CREATE EXTENSION IF NOT EXISTS btree_gist;   -- 2단계 예약 중복 방지(EXCLUDE)용
CREATE EXTENSION IF NOT EXISTS citext;

-- ---------------------------------------------------------------------
-- 0. 공통
-- ---------------------------------------------------------------------
CREATE OR REPLACE FUNCTION set_updated_at() RETURNS trigger AS $$
BEGIN NEW.updated_at := now(); RETURN NEW; END $$ LANGUAGE plpgsql;

-- ---------------------------------------------------------------------
-- 1. 회원 · 인증
-- ---------------------------------------------------------------------
CREATE TABLE users (
  id              uuid PRIMARY KEY,
  kakao_id        text UNIQUE,                         -- 카카오 로그인
  name            text,
  phone_enc       bytea,
  phone_hash      bytea,                               -- 비회원 주문 연결·조회용
  phone_masked    text,
  status          text NOT NULL DEFAULT 'active' CHECK (status IN ('active','withdrawn')),
  withdrawn_at    timestamptz,
  created_at      timestamptz NOT NULL DEFAULT now(),
  updated_at      timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX users_phone_hash_idx ON users (phone_hash);
CREATE TRIGGER users_updated BEFORE UPDATE ON users FOR EACH ROW EXECUTE FUNCTION set_updated_at();

-- 휴대폰 OTP (비회원 구매·조회, 환불 본인확인)
CREATE TABLE phone_verifications (
  id              uuid PRIMARY KEY,
  phone_hash      bytea NOT NULL,
  purpose         text NOT NULL CHECK (purpose IN ('purchase','order_lookup','refund','recipient_change')),
  code_hash       bytea NOT NULL,                      -- 6자리 코드의 해시
  attempts        int  NOT NULL DEFAULT 0 CHECK (attempts <= 5),
  expires_at      timestamptz NOT NULL,                -- 발송 후 3분
  verified_at     timestamptz,
  created_at      timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX phone_verifications_lookup_idx ON phone_verifications (phone_hash, created_at DESC);

-- 약관 · 동의 기록 (F-207)
CREATE TABLE terms (
  id              uuid PRIMARY KEY,
  kind            text NOT NULL CHECK (kind IN ('service','privacy','privacy_third_party','refund','marketing')),
  version         text NOT NULL,
  required        boolean NOT NULL,
  body_url        text NOT NULL,
  effective_at    timestamptz NOT NULL,
  UNIQUE (kind, version)
);
CREATE TABLE term_agreements (
  id              uuid PRIMARY KEY,
  term_id         uuid NOT NULL REFERENCES terms(id),
  user_id         uuid REFERENCES users(id),
  phone_hash      bytea,                               -- 비회원 동의
  order_id        uuid,                                -- FK는 orders 생성 후 추가
  agreed_at       timestamptz NOT NULL DEFAULT now(),
  ip              inet,
  CHECK (user_id IS NOT NULL OR phone_hash IS NOT NULL)
);

-- ---------------------------------------------------------------------
-- 2. 공급자 · 가맹점 · 상품
-- ---------------------------------------------------------------------
CREATE TABLE vendors (                                 -- 쿠폰 벤더 (기프티쇼 비즈 등)
  id              uuid PRIMARY KEY,
  code            text NOT NULL UNIQUE,                -- 'giftishow'
  name            text NOT NULL,
  active          boolean NOT NULL DEFAULT true,
  created_at      timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE regions (                                 -- 권역 (직접 계약 1개 권역부터)
  id              uuid PRIMARY KEY,
  code            text NOT NULL UNIQUE,                -- 'gangwon-sokcho'
  name            text NOT NULL,
  parent_id       uuid REFERENCES regions(id)
);

CREATE TABLE merchants (                               -- 직접 계약 가맹점
  id              uuid PRIMARY KEY,
  name            text NOT NULL,
  business_no     text NOT NULL UNIQUE,                -- 사업자등록번호
  region_id       uuid REFERENCES regions(id),
  address         text NOT NULL,
  lat             double precision,
  lng             double precision,
  phone           text,
  commission_bps  int  NOT NULL CHECK (commission_bps BETWEEN 0 AND 10000), -- 수수료율(1bp=0.01%)
  settle_bank_enc bytea,                               -- 정산 계좌 (암호화)
  redeem_pin_hash text,                                -- '직원 확인'용 가맹점 PIN 4~6자리 (argon2id)
  status          text NOT NULL DEFAULT 'active' CHECK (status IN ('active','suspended','terminated')),
  created_at      timestamptz NOT NULL DEFAULT now(),
  updated_at      timestamptz NOT NULL DEFAULT now()
);
CREATE TRIGGER merchants_updated BEFORE UPDATE ON merchants FOR EACH ROW EXECUTE FUNCTION set_updated_at();

CREATE TABLE merchant_users (                          -- 가맹점 직원 계정 (F-701)
  id              uuid PRIMARY KEY,
  merchant_id     uuid NOT NULL REFERENCES merchants(id),
  login_id        citext NOT NULL UNIQUE,
  password_hash   text NOT NULL,                       -- argon2id
  name            text NOT NULL,
  active          boolean NOT NULL DEFAULT true,
  last_login_at   timestamptz,
  created_at      timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE categories (
  id              uuid PRIMARY KEY,
  code            text NOT NULL UNIQUE,                -- 'leisure','dining','cafe','culture'
  name            text NOT NULL,
  sort_order      int  NOT NULL DEFAULT 0
);

CREATE TABLE products (
  id              uuid PRIMARY KEY,
  source          text NOT NULL CHECK (source IN ('vendor','direct')),
  vendor_id       uuid REFERENCES vendors(id),
  vendor_goods_code text,                              -- 벤더 상품코드
  merchant_id     uuid REFERENCES merchants(id),       -- direct 상품의 가맹점
  -- direct 상품은 '이용권'만 허용 (금액권 자체 발행 금지 — 토론 결론)
  kind            text NOT NULL CHECK (kind IN ('exchange','voucher')), -- exchange=교환권(벤더), voucher=이용권(직접)
  category_id     uuid NOT NULL REFERENCES categories(id),
  region_id       uuid REFERENCES regions(id),
  brand           text NOT NULL,
  name            text NOT NULL,
  description     text NOT NULL DEFAULT '',
  usage_guide     text NOT NULL DEFAULT '',            -- 사용 방법·사용처 안내
  refund_policy   text NOT NULL DEFAULT '',            -- 상세에 결제 전 노출 (F-106)
  list_price      bigint NOT NULL CHECK (list_price >= 0),   -- 정가
  sale_price      bigint NOT NULL CHECK (sale_price >= 0),   -- 판매가(총액)
  cost_price      bigint CHECK (cost_price >= 0),            -- 매입가(벤더) / 가맹점 정산 기준가
  valid_days      int  NOT NULL CHECK (valid_days >= 90),    -- 표준약관: 1년 원칙, 예외 3개월 이상
  stock           int  CHECK (stock >= 0),                   -- direct 재고 (NULL = 무제한/벤더)
  requires_mms    boolean NOT NULL DEFAULT false,            -- 바코드 이미지 필수 가맹점 (F-307)
  status          text NOT NULL DEFAULT 'draft' CHECK (status IN ('draft','on_sale','paused','ended')),
  image_url       text,
  synced_at       timestamptz,                               -- 벤더 카탈로그 동기화 시각
  created_at      timestamptz NOT NULL DEFAULT now(),
  updated_at      timestamptz NOT NULL DEFAULT now(),
  CHECK (sale_price <= list_price),
  CHECK ((source = 'vendor' AND vendor_id IS NOT NULL AND vendor_goods_code IS NOT NULL AND kind = 'exchange')
      OR (source = 'direct' AND merchant_id IS NOT NULL AND kind = 'voucher')),
  UNIQUE (vendor_id, vendor_goods_code)
);
CREATE INDEX products_listing_idx ON products (status, category_id, region_id);
CREATE TRIGGER products_updated BEFORE UPDATE ON products FOR EACH ROW EXECUTE FUNCTION set_updated_at();

CREATE TABLE curations (                               -- 상황별 큐레이션 (F-103)
  id              uuid PRIMARY KEY,
  code            text NOT NULL UNIQUE,                -- 'birthday','thanks','travel'
  title           text NOT NULL,
  sort_order      int  NOT NULL DEFAULT 0,
  visible_from    timestamptz,
  visible_until   timestamptz,
  active          boolean NOT NULL DEFAULT true
);
CREATE TABLE curation_items (
  curation_id     uuid NOT NULL REFERENCES curations(id) ON DELETE CASCADE,
  product_id      uuid NOT NULL REFERENCES products(id),
  sort_order      int  NOT NULL DEFAULT 0,
  PRIMARY KEY (curation_id, product_id)
);

-- ---------------------------------------------------------------------
-- 3. B2B 고객 (운영자 대행 파일럿, F-806)
-- ---------------------------------------------------------------------
CREATE TABLE b2b_clients (
  id              uuid PRIMARY KEY,
  name            text NOT NULL,
  business_no     text NOT NULL UNIQUE,
  contact_name    text NOT NULL,
  contact_email   citext NOT NULL,
  payment_terms   text NOT NULL CHECK (payment_terms IN ('prepay_per_order','postpay_limited')),
  credit_limit    bigint NOT NULL DEFAULT 0 CHECK (credit_limit >= 0), -- 후불 한도 (예치금 아님)
  contract_signed_at timestamptz NOT NULL,             -- 수신번호 적법수집 보증·위탁 조항 포함 계약
  created_at      timestamptz NOT NULL DEFAULT now()
);

-- ---------------------------------------------------------------------
-- 4. 주문 · 결제
-- ---------------------------------------------------------------------
CREATE TABLE orders (
  id              uuid PRIMARY KEY,
  order_no        text NOT NULL UNIQUE,                -- 'O2612151234AB' 사람이 읽는 번호, PG orderId 로 사용
  channel         text NOT NULL CHECK (channel IN ('b2c','b2b')),
  user_id         uuid REFERENCES users(id),           -- 회원 주문
  buyer_name      text NOT NULL,
  buyer_phone_enc bytea NOT NULL,
  buyer_phone_hash bytea NOT NULL,                     -- 비회원 조회
  buyer_phone_masked text NOT NULL,
  b2b_client_id   uuid REFERENCES b2b_clients(id),
  purpose         text NOT NULL CHECK (purpose IN ('self','gift')),
  subtotal        bigint NOT NULL CHECK (subtotal >= 0),
  discount        bigint NOT NULL DEFAULT 0 CHECK (discount >= 0),
  total           bigint NOT NULL CHECK (total >= 0),
  refunded_total  bigint NOT NULL DEFAULT 0 CHECK (refunded_total >= 0),
  status          text NOT NULL CHECK (status IN
                    ('pending_payment','paid','partially_refunded','refunded','payment_failed','expired')),
  payment_due_at  timestamptz NOT NULL,                -- 미결제 주문 만료(30분) → 직접상품 재고 복원
  paid_at         timestamptz,
  created_at      timestamptz NOT NULL DEFAULT now(),
  updated_at      timestamptz NOT NULL DEFAULT now(),
  CHECK (total = subtotal - discount),
  CHECK (refunded_total <= total),
  CHECK ((channel = 'b2b') = (b2b_client_id IS NOT NULL))
);
CREATE INDEX orders_buyer_idx ON orders (buyer_phone_hash, created_at DESC);
CREATE INDEX orders_user_idx ON orders (user_id, created_at DESC);
CREATE INDEX orders_pending_idx ON orders (payment_due_at) WHERE status = 'pending_payment';
CREATE TRIGGER orders_updated BEFORE UPDATE ON orders FOR EACH ROW EXECUTE FUNCTION set_updated_at();

ALTER TABLE term_agreements ADD CONSTRAINT term_agreements_order_fk FOREIGN KEY (order_id) REFERENCES orders(id);

CREATE TABLE order_items (
  id              uuid PRIMARY KEY,
  order_id        uuid NOT NULL REFERENCES orders(id),
  product_id      uuid NOT NULL REFERENCES products(id),
  unit_price      bigint NOT NULL CHECK (unit_price >= 0), -- 주문 시점 판매가 스냅샷
  quantity        int  NOT NULL CHECK (quantity BETWEEN 1 AND 10000),
  product_name    text NOT NULL,                        -- 스냅샷
  valid_days      int  NOT NULL                         -- 스냅샷
);
CREATE INDEX order_items_order_idx ON order_items (order_id);

-- 메시지 카드 (F-203) — 주문당 1장, 받는 분 전원에게 복제
CREATE TABLE message_cards (
  id              uuid PRIMARY KEY,
  order_id        uuid NOT NULL UNIQUE REFERENCES orders(id),
  template_code   text NOT NULL,                        -- 'birthday_01'
  sender_name     text NOT NULL CHECK (char_length(sender_name) <= 20),
  message         text NOT NULL CHECK (char_length(message) <= 200)
);

-- 받는 분 (선물: 1~50명 / 나에게: 구매자 1명 / B2B: CSV)
CREATE TABLE order_recipients (
  id              uuid PRIMARY KEY,
  order_id        uuid NOT NULL REFERENCES orders(id),
  name            text,
  phone_enc       bytea,                                -- 파기 배치 후 NULL (F-602)
  phone_hash      bytea NOT NULL,
  phone_masked    text NOT NULL,
  pii_purged_at   timestamptz,
  UNIQUE (order_id, phone_hash)                         -- 같은 주문 내 중복 번호 금지
);

CREATE TABLE payments (
  id              uuid PRIMARY KEY,
  order_id        uuid NOT NULL UNIQUE REFERENCES orders(id),
  provider        text NOT NULL CHECK (provider IN ('tosspayments','bank_transfer','postpay')),
  payment_key     text UNIQUE,                          -- 토스 paymentKey
  method          text,                                 -- 카드/간편결제/계좌이체
  amount          bigint NOT NULL CHECK (amount >= 0),
  cancelled_amount bigint NOT NULL DEFAULT 0 CHECK (cancelled_amount >= 0),
  status          text NOT NULL CHECK (status IN ('ready','approved','partially_cancelled','cancelled','failed')),
  approved_at     timestamptz,
  raw_response    jsonb,                                -- PG 원문 (감사용)
  created_at      timestamptz NOT NULL DEFAULT now(),
  updated_at      timestamptz NOT NULL DEFAULT now(),
  CHECK (cancelled_amount <= amount)
);
CREATE TRIGGER payments_updated BEFORE UPDATE ON payments FOR EACH ROW EXECUTE FUNCTION set_updated_at();

-- PG 취소 이력 (청약철회·발급실패 보상·만료환불 중 카드취소분)
CREATE TABLE payment_cancellations (
  id              uuid PRIMARY KEY,
  payment_id      uuid NOT NULL REFERENCES payments(id),
  amount          bigint NOT NULL CHECK (amount > 0),
  reason          text NOT NULL CHECK (reason IN ('withdrawal_7d','issue_failed','admin','merchant_cancel')),
  idempotency_key text NOT NULL UNIQUE,                 -- PG Idempotency-Key
  status          text NOT NULL CHECK (status IN ('requested','succeeded','failed')),
  pg_transaction_key text,
  requested_at    timestamptz NOT NULL DEFAULT now(),
  completed_at    timestamptz
);

-- PG 웹훅 수신 이력 (중복 수신 방지)
CREATE TABLE payment_webhook_events (
  id              uuid PRIMARY KEY,
  provider        text NOT NULL,
  event_key       text NOT NULL,                        -- PG 이벤트/트랜잭션 식별자
  payload         jsonb NOT NULL,
  processed_at    timestamptz,
  received_at     timestamptz NOT NULL DEFAULT now(),
  UNIQUE (provider, event_key)
);

-- ---------------------------------------------------------------------
-- 5. 쿠폰
-- ---------------------------------------------------------------------
CREATE TABLE coupons (
  id              uuid PRIMARY KEY,
  order_item_id   uuid NOT NULL REFERENCES order_items(id),
  recipient_id    uuid NOT NULL REFERENCES order_recipients(id),
  product_id      uuid NOT NULL REFERENCES products(id),
  source          text NOT NULL CHECK (source IN ('vendor','direct')),
  paid_amount     bigint NOT NULL CHECK (paid_amount >= 0), -- 쿠폰 1장의 결제금액 (환불 기준)
  -- 쿠폰번호: 벤더 발급 PIN 또는 자체 생성(12자리+체크디지트). 화면 표시를 위해 암호화 보관 + 조회용 해시
  code_enc        bytea,
  code_hash       bytea UNIQUE,
  vendor_tr_id    text UNIQUE,                          -- 벤더 발급 요청 멱등키 (= coupon id 기반)
  link_token_hash bytea NOT NULL UNIQUE,                -- 쿠폰 페이지 URL 토큰의 SHA-256 (F-401)
  status          text NOT NULL CHECK (status IN
                    ('issuing','active','used','expired','cancelled','refund_pending','refunded','issue_failed')),
  valid_until     date NOT NULL,                        -- KST 기준 해당일 23:59:59 까지
  extension_count int  NOT NULL DEFAULT 0 CHECK (extension_count >= 0),
  issued_at       timestamptz,
  used_at         timestamptz,
  used_merchant_id uuid REFERENCES merchants(id),
  used_by_merchant_user_id uuid REFERENCES merchant_users(id),
  resend_count    int  NOT NULL DEFAULT 0 CHECK (resend_count <= 5), -- 누적 5회 (F-305)
  staff_pin_failures int NOT NULL DEFAULT 0,            -- 직원 확인 PIN 실패 횟수 (5회 → 잠금)
  staff_pin_locked_until timestamptz,
  vendor_status_checked_at timestamptz,                 -- 벤더 쿠폰 사용여부 동기화 시각
  created_at      timestamptz NOT NULL DEFAULT now(),
  updated_at      timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX coupons_recipient_idx ON coupons (recipient_id);
CREATE INDEX coupons_order_item_idx ON coupons (order_item_id);
CREATE INDEX coupons_expiry_idx ON coupons (valid_until) WHERE status = 'active';
CREATE TRIGGER coupons_updated BEFORE UPDATE ON coupons FOR EACH ROW EXECUTE FUNCTION set_updated_at();

-- 쿠폰 상태 변경 이력 (감사·CS)
CREATE TABLE coupon_events (
  id              bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
  coupon_id       uuid NOT NULL REFERENCES coupons(id),
  from_status     text,
  to_status       text NOT NULL,
  actor_type      text NOT NULL CHECK (actor_type IN ('system','buyer','recipient','merchant','admin','vendor')),
  actor_id        uuid,
  reason          text,
  data            jsonb,
  created_at      timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX coupon_events_coupon_idx ON coupon_events (coupon_id, created_at);

-- 유효기간 연장 (F-504, 3개월 단위)
CREATE TABLE coupon_extensions (
  id              uuid PRIMARY KEY,
  coupon_id       uuid NOT NULL REFERENCES coupons(id),
  requested_by    text NOT NULL CHECK (requested_by IN ('buyer','recipient','admin')),
  old_valid_until date NOT NULL,
  new_valid_until date NOT NULL,
  vendor_synced   boolean NOT NULL DEFAULT false,       -- 벤더 상품은 벤더 연장 API 성공 시 true
  created_at      timestamptz NOT NULL DEFAULT now(),
  CHECK (new_valid_until > old_valid_until)
);

-- 만료 통지 (F-601) — 쿠폰·회차·수신자별 1회 보장
CREATE TABLE expiry_notices (
  coupon_id       uuid NOT NULL REFERENCES coupons(id),
  seq             smallint NOT NULL CHECK (seq BETWEEN 1 AND 3),
  audience        text NOT NULL CHECK (audience IN ('buyer','recipient')),
  valid_until     date NOT NULL,                        -- 통지 당시 만료일 (연장되면 새 회차 세트)
  scheduled_for   date NOT NULL,
  notification_id uuid,
  PRIMARY KEY (coupon_id, valid_until, seq, audience)
);

-- 환불 신청 (만료 후 90/95%, 탈퇴·양수인 잔액 환불) — 계좌 지급 (F-505, F-506)
CREATE TABLE refund_requests (
  id              uuid PRIMARY KEY,
  coupon_id       uuid NOT NULL REFERENCES coupons(id),
  kind            text NOT NULL CHECK (kind IN ('after_expiry','withdrawal_member','transferee')),
  requester_type  text NOT NULL CHECK (requester_type IN ('buyer','recipient')),
  requester_phone_hash bytea NOT NULL,                  -- OTP 본인확인된 번호
  base_amount     bigint NOT NULL CHECK (base_amount >= 0),     -- 쿠폰 결제금액
  refund_rate_bps int  NOT NULL CHECK (refund_rate_bps BETWEEN 0 AND 10000), -- 9000 / 9500 / 10000
  refund_amount   bigint NOT NULL CHECK (refund_amount >= 0),
  bank_code       text NOT NULL,
  account_enc     bytea NOT NULL,                        -- 계좌번호 (암호화, 지급 후 파기)
  account_holder  text NOT NULL,
  status          text NOT NULL CHECK (status IN ('requested','approved','paid','rejected')),
  reviewed_by     uuid,
  paid_at         timestamptz,
  reject_reason   text,
  created_at      timestamptz NOT NULL DEFAULT now(),
  CHECK (refund_amount <= base_amount)
);
-- 쿠폰당 진행 중인 환불은 하나만
CREATE UNIQUE INDEX refund_requests_open_uidx ON refund_requests (coupon_id) WHERE status IN ('requested','approved');

-- ---------------------------------------------------------------------
-- 6. 메시지 발송
-- ---------------------------------------------------------------------
CREATE TABLE message_templates (                       -- 알림톡 심사 템플릿 (M-01 ~ M-10)
  code            text PRIMARY KEY,                     -- 'M01_COUPON_GIFT'
  version         int  NOT NULL,
  channel         text NOT NULL CHECK (channel IN ('alimtalk','sms')),
  kakao_template_id text,                               -- 심사 승인된 템플릿 ID
  body            text NOT NULL,                        -- 변수: #{보낸분} 등
  fallback_body   text NOT NULL,                        -- LMS 대체 문구
  approved_by_legal_at timestamptz NOT NULL,            -- 법무 승인 (광고 문구 금지, F-604)
  active          boolean NOT NULL DEFAULT true
);

CREATE TABLE notifications (
  id              uuid PRIMARY KEY,
  template_code   text NOT NULL REFERENCES message_templates(code),
  coupon_id       uuid REFERENCES coupons(id),
  order_id        uuid REFERENCES orders(id),
  to_phone_enc    bytea,                                -- 파기 배치 대상
  to_phone_masked text NOT NULL,
  variables       jsonb NOT NULL DEFAULT '{}',
  dedupe_key      text NOT NULL UNIQUE,                 -- 중복 발송 방지: 'M01:{coupon_id}:{seq}'
  channel_used    text CHECK (channel_used IN ('alimtalk','lms','sms','mms')),
  provider        text NOT NULL DEFAULT 'solapi',
  provider_msg_id text,
  status          text NOT NULL CHECK (status IN ('queued','accepted','delivered','failed')),
  fail_code       text,
  attempts        int  NOT NULL DEFAULT 0,
  accepted_at     timestamptz,                          -- 발송사 접수
  delivered_at    timestamptz,                          -- 웹훅/폴링으로 확인된 도달
  created_at      timestamptz NOT NULL DEFAULT now(),
  updated_at      timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX notifications_coupon_idx ON notifications (coupon_id);
CREATE INDEX notifications_unresolved_idx ON notifications (accepted_at) WHERE status = 'accepted';
CREATE INDEX notifications_provider_msg_idx ON notifications (provider_msg_id);
CREATE TRIGGER notifications_updated BEFORE UPDATE ON notifications FOR EACH ROW EXECUTE FUNCTION set_updated_at();
ALTER TABLE expiry_notices ADD CONSTRAINT expiry_notices_notification_fk FOREIGN KEY (notification_id) REFERENCES notifications(id);

-- ---------------------------------------------------------------------
-- 7. 비동기 작업 (트랜잭셔널 아웃박스 + 작업 큐)
-- ---------------------------------------------------------------------
CREATE TABLE outbox (
  id              bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
  topic           text NOT NULL,                        -- 'coupon.issue', 'notification.send', 'payment.cancel' ...
  aggregate_id    uuid NOT NULL,
  payload         jsonb NOT NULL,
  status          text NOT NULL DEFAULT 'pending' CHECK (status IN ('pending','running','done','dead')),
  attempts        int  NOT NULL DEFAULT 0,
  max_attempts    int  NOT NULL DEFAULT 8,
  next_run_at     timestamptz NOT NULL DEFAULT now(),
  locked_until    timestamptz,                          -- 워커 장애 시 재처리
  last_error      text,
  created_at      timestamptz NOT NULL DEFAULT now(),
  done_at         timestamptz
);
-- 워커: SELECT ... WHERE status='pending' AND next_run_at<=now() ORDER BY id FOR UPDATE SKIP LOCKED LIMIT 50
CREATE INDEX outbox_ready_idx ON outbox (next_run_at, id) WHERE status = 'pending';
CREATE INDEX outbox_dead_idx ON outbox (created_at) WHERE status = 'dead'; -- 운영자 처리 큐 (F-802)

-- API 멱등성 (주문 생성·결제 승인·환불 신청)
CREATE TABLE idempotency_keys (
  scope           text NOT NULL,                        -- 'orders.create' 등
  key             text NOT NULL,
  request_hash    bytea NOT NULL,
  response_status int,
  response_body   jsonb,
  locked_at       timestamptz NOT NULL DEFAULT now(),
  completed_at    timestamptz,
  expires_at      timestamptz NOT NULL,                 -- 24시간
  PRIMARY KEY (scope, key)
);

-- ---------------------------------------------------------------------
-- 8. 정산
-- ---------------------------------------------------------------------
CREATE TABLE merchant_settlements (                    -- 사용 확인분만 정산 (F-807)
  id              uuid PRIMARY KEY,
  merchant_id     uuid NOT NULL REFERENCES merchants(id),
  period_start    date NOT NULL,
  period_end      date NOT NULL,
  used_count      int  NOT NULL,
  gross_amount    bigint NOT NULL CHECK (gross_amount >= 0),
  commission      bigint NOT NULL CHECK (commission >= 0),
  payout_amount   bigint NOT NULL CHECK (payout_amount >= 0),
  status          text NOT NULL CHECK (status IN ('draft','confirmed','paid')),
  paid_at         timestamptz,
  created_at      timestamptz NOT NULL DEFAULT now(),
  CHECK (payout_amount = gross_amount - commission),
  CHECK (period_end >= period_start),
  EXCLUDE USING gist (merchant_id WITH =, daterange(period_start, period_end, '[]') WITH &&) -- 기간 중복 정산 방지
);
CREATE TABLE merchant_settlement_items (
  settlement_id   uuid NOT NULL REFERENCES merchant_settlements(id),
  coupon_id       uuid NOT NULL UNIQUE REFERENCES coupons(id), -- 쿠폰은 한 번만 정산
  amount          bigint NOT NULL,
  PRIMARY KEY (settlement_id, coupon_id)
);

-- ---------------------------------------------------------------------
-- 9. 운영 · 감사 · 지표
-- ---------------------------------------------------------------------
CREATE TABLE admin_users (
  id              uuid PRIMARY KEY,
  email           citext NOT NULL UNIQUE,
  password_hash   text NOT NULL,
  totp_secret_enc bytea NOT NULL,                       -- 2단계 인증 필수
  role            text NOT NULL CHECK (role IN ('super','ops','cs','finance','viewer')),
  active          boolean NOT NULL DEFAULT true,
  created_at      timestamptz NOT NULL DEFAULT now()
);
CREATE TABLE admin_audit_logs (                        -- F-808, 개인정보 열람 포함
  id              bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
  admin_user_id   uuid NOT NULL REFERENCES admin_users(id),
  action          text NOT NULL,                        -- 'coupon.view_code', 'refund.pay' ...
  target_type     text NOT NULL,
  target_id       text NOT NULL,
  detail          jsonb,
  ip              inet,
  created_at      timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX admin_audit_logs_target_idx ON admin_audit_logs (target_type, target_id);

CREATE TABLE affiliate_clicks (                        -- F-902 수요 검증
  id              bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
  partner         text NOT NULL,                        -- 'agoda','rentalcars'
  placement       text NOT NULL CHECK (placement IN ('order_complete','coupon_page')),
  region_id       uuid REFERENCES regions(id),
  order_id        uuid REFERENCES orders(id),
  session_id      text,
  created_at      timestamptz NOT NULL DEFAULT now()
);
