-- =====================================================================
-- 쿠폰 선물 채널 — 데이터베이스 스키마 설계안 v1.1 (PostgreSQL 16+)
-- 설계 문서: docs/02-design/04-data-model.md
-- v1.1 변경: 설계 검토 조치 (docs/02-design/reviews/00-review-resolution.md, R-xx 표기)
-- 개발 단계에서 server/migrations/ 로 옮겨 sqlx migrate 로 적용한다.
--
-- 공통 규칙
--  * PK: uuid (애플리케이션에서 UUIDv7 생성)
--  * 금액: BIGINT 원 단위. 비율은 bps(1/10000) 정수
--  * 시각: timestamptz(UTC). 업무 날짜(만료일 등)는 KST 기준 date
--  * 개인정보: 앱에서 AES-256-GCM 암호화(*_enc, NULL 허용 → 파기 시 NULL) + 검색용 HMAC(*_hash) + 표시용 마스킹(*_masked)
--    outbox·알림 변수·멱등 응답에는 휴대폰 번호, 쿠폰번호, 링크 토큰 원문을 저장하지 않는다 (R-05)
--  * 상태값: text + CHECK (Rust enum 과 1:1)
--  * 이력·원장·감사 테이블은 추가만 가능 (append-only 트리거, R-23)
-- =====================================================================

CREATE EXTENSION IF NOT EXISTS btree_gist;
CREATE EXTENSION IF NOT EXISTS citext;

-- ---------------------------------------------------------------------
-- 0. 공통 함수
-- ---------------------------------------------------------------------
CREATE OR REPLACE FUNCTION set_updated_at() RETURNS trigger AS $$
BEGIN NEW.updated_at := now(); RETURN NEW; END $$ LANGUAGE plpgsql;

CREATE OR REPLACE FUNCTION forbid_mutation() RETURNS trigger AS $$
BEGIN RAISE EXCEPTION '% 테이블은 추가만 가능합니다 (append-only)', TG_TABLE_NAME; END $$ LANGUAGE plpgsql;

-- ---------------------------------------------------------------------
-- 1. 회원 · 인증 · 약관
-- ---------------------------------------------------------------------
CREATE TABLE users (
  id              uuid PRIMARY KEY,
  kakao_id        text UNIQUE,                  -- 탈퇴 시 NULL (익명화, R-19)
  name            text,
  phone_enc       bytea,
  phone_hash      bytea,                        -- 최초 1회 휴대폰 인증 필수 (R-29)
  phone_masked    text,
  phone_verified_at timestamptz,
  status          text NOT NULL DEFAULT 'active' CHECK (status IN ('active','withdrawn')),
  withdrawn_at    timestamptz,                  -- 행은 지우지 않고 개인정보 컬럼만 NULL 로 익명화
  created_at      timestamptz NOT NULL DEFAULT now(),
  updated_at      timestamptz NOT NULL DEFAULT now(),
  CHECK (status = 'active' OR (kakao_id IS NULL AND phone_enc IS NULL AND name IS NULL))
);
CREATE INDEX users_phone_hash_idx ON users (phone_hash);
CREATE TRIGGER users_updated BEFORE UPDATE ON users FOR EACH ROW EXECUTE FUNCTION set_updated_at();

CREATE TABLE phone_verifications (
  id              uuid PRIMARY KEY,
  phone_hash      bytea NOT NULL,
  purpose         text NOT NULL CHECK (purpose IN ('purchase','order_lookup','refund','member_phone')),
  code_hash       bytea NOT NULL,
  attempts        int  NOT NULL DEFAULT 0 CHECK (attempts <= 5),
  expires_at      timestamptz NOT NULL,
  verified_at     timestamptz,
  created_at      timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX phone_verifications_lookup_idx ON phone_verifications (phone_hash, created_at DESC);

CREATE TABLE terms (
  id              uuid PRIMARY KEY,
  kind            text NOT NULL CHECK (kind IN ('service','privacy','privacy_recipient_refund','refund','minor_notice','marketing')),
  version         text NOT NULL,
  required        boolean NOT NULL,
  body_url        text NOT NULL,
  body_sha256     text NOT NULL,                -- 동의 당시 원문 증빙 (R-25)
  effective_at    timestamptz NOT NULL,
  UNIQUE (kind, version)
);
CREATE TABLE term_agreements (
  id              uuid PRIMARY KEY,
  term_id         uuid NOT NULL REFERENCES terms(id),
  user_id         uuid REFERENCES users(id),
  phone_hash      bytea,
  order_id        uuid,
  refund_id       uuid,                         -- 받는 분 환불 신청 시 계좌 수집 동의 (R-25)
  agreed_at       timestamptz NOT NULL DEFAULT now(),
  ip              inet,
  CHECK (user_id IS NOT NULL OR phone_hash IS NOT NULL)
);

-- ---------------------------------------------------------------------
-- 2. 공급자 · 가맹점 · 상품
-- ---------------------------------------------------------------------
CREATE TABLE vendors (
  id              uuid PRIMARY KEY,
  code            text NOT NULL UNIQUE,
  name            text NOT NULL,
  active          boolean NOT NULL DEFAULT true,   -- 장애 시 판매 중지 스위치
  created_at      timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE regions (
  id              uuid PRIMARY KEY,
  code            text NOT NULL UNIQUE,
  name            text NOT NULL,
  parent_id       uuid REFERENCES regions(id)
);

CREATE TABLE merchants (
  id              uuid PRIMARY KEY,
  name            text NOT NULL,
  business_no     text NOT NULL UNIQUE,
  region_id       uuid REFERENCES regions(id),
  address         text NOT NULL,
  lat             double precision,
  lng             double precision,
  phone           text,
  business_hours  text,
  commission_bps  int  NOT NULL CHECK (commission_bps BETWEEN 0 AND 10000),
  settle_bank_enc bytea,
  pin_failures    int  NOT NULL DEFAULT 0,       -- 가맹점 단위 PIN 잠금 (R-16)
  pin_locked_until timestamptz,
  status          text NOT NULL DEFAULT 'active' CHECK (status IN ('active','suspended','terminated')),
  created_at      timestamptz NOT NULL DEFAULT now(),
  updated_at      timestamptz NOT NULL DEFAULT now()
);
CREATE TRIGGER merchants_updated BEFORE UPDATE ON merchants FOR EACH ROW EXECUTE FUNCTION set_updated_at();

CREATE TABLE merchant_users (
  id              uuid PRIMARY KEY,
  merchant_id     uuid NOT NULL REFERENCES merchants(id),
  login_id        citext NOT NULL UNIQUE,
  password_hash   text NOT NULL,
  staff_pin_hash  text,                          -- 직원별 '직원 확인' PIN (R-16)
  pin_rotated_at  timestamptz,
  name            text NOT NULL,
  active          boolean NOT NULL DEFAULT true,
  last_login_at   timestamptz,
  created_at      timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE categories (
  id              uuid PRIMARY KEY,
  code            text NOT NULL UNIQUE,
  name            text NOT NULL,
  sort_order      int  NOT NULL DEFAULT 0
);

CREATE TABLE products (
  id              uuid PRIMARY KEY,
  source          text NOT NULL CHECK (source IN ('vendor','direct')),
  vendor_id       uuid REFERENCES vendors(id),
  vendor_goods_code text,
  merchant_id     uuid REFERENCES merchants(id),
  kind            text NOT NULL CHECK (kind IN ('exchange','voucher')), -- direct 는 이용권만 (금액권 자체 발행 금지)
  category_id     uuid NOT NULL REFERENCES categories(id),
  region_id       uuid REFERENCES regions(id),
  brand           text NOT NULL,
  name            text NOT NULL,
  description     text NOT NULL DEFAULT '',
  usage_guide     text NOT NULL DEFAULT '',
  notices         text NOT NULL DEFAULT '',      -- 유의사항 (R-27)
  refund_policy   text NOT NULL DEFAULT '',
  list_price      bigint NOT NULL CHECK (list_price >= 0),
  sale_price      bigint NOT NULL CHECK (sale_price >= 0),
  cost_price      bigint CHECK (cost_price >= 0),
  valid_days      int  NOT NULL CHECK (valid_days >= 90),
  stock           int  CHECK (stock >= 0),
  status          text NOT NULL DEFAULT 'draft' CHECK (status IN ('draft','on_sale','paused','ended')),
  image_url       text,
  synced_at       timestamptz,
  created_at      timestamptz NOT NULL DEFAULT now(),
  updated_at      timestamptz NOT NULL DEFAULT now(),
  CHECK (sale_price <= list_price),
  CHECK ((source = 'vendor' AND vendor_id IS NOT NULL AND vendor_goods_code IS NOT NULL AND kind = 'exchange')
      OR (source = 'direct' AND merchant_id IS NOT NULL AND kind = 'voucher')),
  UNIQUE (vendor_id, vendor_goods_code)
);
CREATE INDEX products_listing_idx ON products (status, category_id, region_id);
CREATE TRIGGER products_updated BEFORE UPDATE ON products FOR EACH ROW EXECUTE FUNCTION set_updated_at();

CREATE TABLE curations (
  id              uuid PRIMARY KEY,
  code            text NOT NULL UNIQUE,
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
-- 3. B2B (1차: 운영자 대행 + 선결제만, R-08)
-- ---------------------------------------------------------------------
CREATE TABLE b2b_clients (
  id              uuid PRIMARY KEY,
  name            text NOT NULL,
  business_no     text NOT NULL UNIQUE,
  contact_name    text NOT NULL,
  contact_email   citext NOT NULL,
  payment_terms   text NOT NULL DEFAULT 'prepay' CHECK (payment_terms IN ('prepay')), -- 후불은 2단계 (b2b_invoices 와 함께)
  contract_signed_at timestamptz NOT NULL,
  created_at      timestamptz NOT NULL DEFAULT now()
);

-- ---------------------------------------------------------------------
-- 4. 주문 · 결제
-- ---------------------------------------------------------------------
CREATE TABLE orders (
  id              uuid PRIMARY KEY,
  order_no        text NOT NULL UNIQUE,
  channel         text NOT NULL CHECK (channel IN ('b2c','b2b')),
  user_id         uuid REFERENCES users(id),
  buyer_name      text,                          -- 5년 경과 파기 시 NULL
  buyer_phone_enc bytea,                         -- 파기 가능 (R-05)
  buyer_phone_hash bytea NOT NULL,
  buyer_phone_masked text NOT NULL,
  buyer_pii_purged_at timestamptz,
  b2b_client_id   uuid REFERENCES b2b_clients(id),
  purpose         text NOT NULL CHECK (purpose IN ('self','gift')),
  subtotal        bigint NOT NULL CHECK (subtotal >= 0),
  discount        bigint NOT NULL DEFAULT 0 CHECK (discount >= 0),
  total           bigint NOT NULL CHECK (total >= 0),
  refunded_total  bigint NOT NULL DEFAULT 0 CHECK (refunded_total >= 0), -- PG 취소 + 계좌 환불 합계 (R-06)
  status          text NOT NULL CHECK (status IN
                    ('pending_payment','paid','partially_refunded','refunded','payment_failed','expired')),
  payment_due_at  timestamptz NOT NULL,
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
  unit_price      bigint NOT NULL CHECK (unit_price >= 0),
  quantity        int  NOT NULL CHECK (quantity BETWEEN 1 AND 10000),
  product_name    text NOT NULL,
  valid_days      int  NOT NULL
);
CREATE INDEX order_items_order_idx ON order_items (order_id);

CREATE TABLE message_cards (
  id              uuid PRIMARY KEY,
  order_id        uuid NOT NULL UNIQUE REFERENCES orders(id),
  template_code   text NOT NULL,
  sender_name     text NOT NULL CHECK (char_length(sender_name) <= 20),
  message         text NOT NULL CHECK (char_length(message) <= 200)
);

CREATE TABLE order_recipients (
  id              uuid PRIMARY KEY,
  order_id        uuid NOT NULL REFERENCES orders(id),
  name            text,
  phone_enc       bytea,
  phone_hash      bytea NOT NULL,
  phone_masked    text NOT NULL,
  pii_purged_at   timestamptz,
  UNIQUE (order_id, phone_hash)
);

CREATE TABLE b2b_campaigns (                     -- R-08: 청크 단위 재개 가능
  id              uuid PRIMARY KEY,
  b2b_client_id   uuid NOT NULL REFERENCES b2b_clients(id),
  product_id      uuid NOT NULL REFERENCES products(id),
  order_id        uuid UNIQUE REFERENCES orders(id), -- 결제 확인 시 생성
  status          text NOT NULL CHECK (status IN ('draft','validated','awaiting_payment','paid','issuing','completed','failed')),
  total_rows      int  NOT NULL DEFAULT 0,
  valid_rows      int  NOT NULL DEFAULT 0,
  invalid_rows    int  NOT NULL DEFAULT 0,
  issued_rows     int  NOT NULL DEFAULT 0,      -- 처리된 행 수 (재개 지점)
  deposit_confirmed_by uuid,                     -- 입금 확인 운영자
  created_by      uuid NOT NULL,
  created_at      timestamptz NOT NULL DEFAULT now(),
  updated_at      timestamptz NOT NULL DEFAULT now(),
  CHECK (issued_rows <= valid_rows)
);
CREATE TRIGGER b2b_campaigns_updated BEFORE UPDATE ON b2b_campaigns FOR EACH ROW EXECUTE FUNCTION set_updated_at();
-- CSV 원본 파일은 저장하지 않는다. 파싱 결과만 보관하고 발송 완료 후 파기 (R-05)
CREATE TABLE b2b_campaign_rows (
  campaign_id     uuid NOT NULL REFERENCES b2b_campaigns(id),
  row_no          int  NOT NULL,
  name            text,
  phone_enc       bytea,
  phone_hash      bytea,
  phone_masked    text,
  error           text,                          -- 'invalid_format' | 'duplicate'
  recipient_id    uuid,                          -- 처리 완료 시 order_recipients.id
  PRIMARY KEY (campaign_id, row_no)
);

CREATE TABLE payments (
  id              uuid PRIMARY KEY,
  order_id        uuid NOT NULL UNIQUE REFERENCES orders(id),
  provider        text NOT NULL CHECK (provider IN ('tosspayments','bank_transfer')),
  payment_key     text UNIQUE,
  method          text,
  amount          bigint NOT NULL CHECK (amount >= 0),
  cancelled_amount bigint NOT NULL DEFAULT 0 CHECK (cancelled_amount >= 0),
  -- confirming: PG 승인 호출 직전에 먼저 커밋 → 승인 후 커밋 실패 시 복구 기준 (R-01)
  status          text NOT NULL CHECK (status IN ('confirming','approved','partially_cancelled','cancelled','failed')),
  approved_at     timestamptz,
  raw_response    jsonb,                          -- PG 원문 (카드번호 마스킹 상태). 거래기록으로 5년 보존
  created_at      timestamptz NOT NULL DEFAULT now(),
  updated_at      timestamptz NOT NULL DEFAULT now(),
  CHECK (cancelled_amount <= amount)
);
CREATE INDEX payments_confirming_idx ON payments (created_at) WHERE status = 'confirming';
CREATE TRIGGER payments_updated BEFORE UPDATE ON payments FOR EACH ROW EXECUTE FUNCTION set_updated_at();

CREATE TABLE payment_webhook_events (
  id              uuid PRIMARY KEY,
  provider        text NOT NULL,
  event_key       text NOT NULL,
  payload         jsonb NOT NULL,                 -- 1년 후 파기 (보존 매트릭스)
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
  issuer_key      text NOT NULL,                  -- 'vendor:giftishow' | 'direct' (R-14)
  paid_amount     bigint NOT NULL CHECK (paid_amount >= 0),  -- 배분 규칙 BR-08
  code_enc        bytea,
  code_hash       bytea,
  vendor_tr_id    text UNIQUE,
  -- 링크 토큰 = base64url(coupon_id ‖ token_version ‖ HMAC). 저장하지 않고 발송 시 계산 (R-02)
  token_version   smallint NOT NULL DEFAULT 1 CHECK (token_version >= 1),
  token_revoked_reason text CHECK (token_revoked_reason IN ('reissued','leak_suspected')),
  status          text NOT NULL CHECK (status IN
                    ('issuing','active','used','expired','cancelled','refund_pending','refunded','issue_failed')),
  valid_until     date NOT NULL,                  -- 벤더 쿠폰은 벤더 응답값 (R-14)
  extension_count int  NOT NULL DEFAULT 0 CHECK (extension_count >= 0),
  issued_at       timestamptz,
  delivered_at    timestamptz,                    -- 최초 도달 시각: 청약철회 기산일 (R-22)
  used_at         timestamptz,
  used_merchant_id uuid REFERENCES merchants(id),
  used_by_merchant_user_id uuid REFERENCES merchant_users(id),
  resend_count    int  NOT NULL DEFAULT 0 CHECK (resend_count <= 5),
  staff_pin_failures int NOT NULL DEFAULT 0,
  staff_pin_locked_until timestamptz,
  vendor_status_checked_at timestamptz,           -- 5분 TTL 캐시 기준 (R-15)
  created_at      timestamptz NOT NULL DEFAULT now(),
  updated_at      timestamptz NOT NULL DEFAULT now(),
  UNIQUE (issuer_key, code_hash),
  CHECK (status IN ('issuing','issue_failed') OR code_hash IS NOT NULL)
);
CREATE INDEX coupons_recipient_idx ON coupons (recipient_id);
CREATE INDEX coupons_order_item_idx ON coupons (order_item_id);
CREATE INDEX coupons_expiry_idx ON coupons (valid_until) WHERE status = 'active';
CREATE INDEX coupons_vendor_sync_idx ON coupons (vendor_status_checked_at)
  WHERE source = 'vendor' AND status IN ('active','expired','refund_pending');   -- R-04
CREATE TRIGGER coupons_updated BEFORE UPDATE ON coupons FOR EACH ROW EXECUTE FUNCTION set_updated_at();

-- 쿠폰 결제금액 합계는 주문 총액을 넘을 수 없다 (BR-08). B2B 청크 발급을 고려해 '이하'로 검사, 일치는 대사에서 확인
CREATE OR REPLACE FUNCTION check_coupon_amounts() RETURNS trigger AS $$
DECLARE v_order uuid; v_total bigint; v_sum bigint;
BEGIN
  SELECT oi.order_id, o.total INTO v_order, v_total
    FROM order_items oi JOIN orders o ON o.id = oi.order_id WHERE oi.id = NEW.order_item_id;
  SELECT COALESCE(SUM(c.paid_amount), 0) INTO v_sum
    FROM coupons c JOIN order_items oi ON oi.id = c.order_item_id WHERE oi.order_id = v_order;
  IF v_sum > v_total THEN
    RAISE EXCEPTION '쿠폰 금액 합계(%)가 주문 총액(%)을 초과합니다', v_sum, v_total;
  END IF;
  RETURN NULL;
END $$ LANGUAGE plpgsql;
CREATE CONSTRAINT TRIGGER coupons_amount_check AFTER INSERT OR UPDATE OF paid_amount ON coupons
  DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION check_coupon_amounts();

CREATE TABLE coupon_events (
  id              bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
  coupon_id       uuid NOT NULL REFERENCES coupons(id),
  from_status     text,
  to_status       text NOT NULL,
  actor_type      text NOT NULL CHECK (actor_type IN ('system','buyer','recipient','merchant','admin','vendor')),
  actor_id        uuid,
  reason          text,
  data            jsonb,                          -- 개인정보 금지
  created_at      timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX coupon_events_coupon_idx ON coupon_events (coupon_id, created_at);
CREATE TRIGGER coupon_events_append_only BEFORE UPDATE OR DELETE ON coupon_events FOR EACH ROW EXECUTE FUNCTION forbid_mutation();

CREATE TABLE coupon_extensions (
  id              uuid PRIMARY KEY,
  coupon_id       uuid NOT NULL REFERENCES coupons(id),
  requested_by    text NOT NULL CHECK (requested_by IN ('buyer','recipient','admin')),
  old_valid_until date NOT NULL,
  new_valid_until date NOT NULL,
  status          text NOT NULL CHECK (status IN ('pending_vendor','applied','rejected')), -- R-13: 벤더 성공 후 반영
  reject_reason   text,
  created_at      timestamptz NOT NULL DEFAULT now(),
  CHECK (new_valid_until > old_valid_until)
);
CREATE UNIQUE INDEX coupon_extensions_pending_uidx ON coupon_extensions (coupon_id) WHERE status = 'pending_vendor';

-- ---------------------------------------------------------------------
-- 6. 환불 (청약철회 · 발급실패 · 만료 후 · 탈퇴/양수인 · 사용불능) — 단일 테이블 (R-03, R-06, R-18)
-- ---------------------------------------------------------------------
CREATE TABLE refunds (
  id              uuid PRIMARY KEY,
  coupon_id       uuid NOT NULL REFERENCES coupons(id),
  order_id        uuid NOT NULL REFERENCES orders(id),
  kind            text NOT NULL CHECK (kind IN
                    ('withdrawal_7d','issue_failed','after_expiry','withdrawal_member','transferee','merchant_unavailable','admin')),
  method          text NOT NULL CHECK (method IN ('pg_cancel','bank_transfer')),
  requester_type  text NOT NULL CHECK (requester_type IN ('buyer','recipient','system','admin')),
  requester_phone_hash bytea,
  base_amount     bigint NOT NULL CHECK (base_amount >= 0),
  refund_rate_bps int  NOT NULL CHECK (refund_rate_bps BETWEEN 0 AND 10000),
  refund_amount   bigint NOT NULL CHECK (refund_amount >= 0),
  -- 벤더 취소가 성공해야 다음 단계로 진행 (R-03, R-04)
  vendor_cancel   text NOT NULL CHECK (vendor_cancel IN ('not_required','pending','succeeded','failed_used','failed_error')),
  status          text NOT NULL CHECK (status IN
                    ('requested','vendor_cancelling','approved','processing','completed','rejected','needs_review')),
  -- 계좌 환불 정보 (지급 후 파기, R-05)
  bank_code       text,
  account_enc     bytea,
  account_holder  text,
  holder_verified_at timestamptz,                 -- 예금주 확인 (R-21)
  account_purged_at timestamptz,
  -- PG 취소 정보
  pg_idempotency_key text UNIQUE,
  pg_transaction_key text,
  approved_by     uuid,
  paid_by         uuid,
  due_at          timestamptz,                    -- 청약철회 3영업일 기한 (R-22)
  completed_at    timestamptz,
  reject_reason   text,
  created_at      timestamptz NOT NULL DEFAULT now(),
  updated_at      timestamptz NOT NULL DEFAULT now(),
  CHECK (refund_amount <= base_amount),
  CHECK (method = 'pg_cancel' OR (bank_code IS NOT NULL AND (account_enc IS NOT NULL OR account_purged_at IS NOT NULL))),
  CHECK (method = 'bank_transfer' OR pg_idempotency_key IS NOT NULL),
  -- 10만원 이상 계좌 환불은 승인자와 지급자 분리 (R-21)
  CHECK (NOT (method = 'bank_transfer' AND status = 'completed' AND refund_amount >= 100000)
         OR (approved_by IS NOT NULL AND paid_by IS NOT NULL AND approved_by <> paid_by)),
  CHECK (status <> 'completed' OR method = 'pg_cancel' OR holder_verified_at IS NOT NULL)
);
CREATE UNIQUE INDEX refunds_open_uidx ON refunds (coupon_id)
  WHERE status IN ('requested','vendor_cancelling','approved','processing','needs_review');
CREATE INDEX refunds_due_idx ON refunds (due_at) WHERE status NOT IN ('completed','rejected');
CREATE TRIGGER refunds_updated BEFORE UPDATE ON refunds FOR EACH ROW EXECUTE FUNCTION set_updated_at();
ALTER TABLE term_agreements ADD CONSTRAINT term_agreements_refund_fk FOREIGN KEY (refund_id) REFERENCES refunds(id);

-- ---------------------------------------------------------------------
-- 7. 금전 원장 (R-06) — 쿠폰 단위 돈의 흐름. 대사·부채 리포트의 기준
-- ---------------------------------------------------------------------
CREATE TABLE ledger_entries (
  id              bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
  coupon_id       uuid REFERENCES coupons(id),
  order_id        uuid NOT NULL REFERENCES orders(id),
  entry_type      text NOT NULL CHECK (entry_type IN (
                    'sale',              -- 고객 결제 (+)
                    'pg_cancel',         -- PG 취소 환불 (-)
                    'bank_refund',       -- 계좌 환불 (-)
                    'vendor_cost',       -- 벤더 매입 대금 (-)
                    'vendor_recovery',   -- 벤더 취소·환불 회수 (+)
                    'merchant_payable',  -- 가맹점 정산 예정액 (사용 확정 시)
                    'merchant_payout',   -- 가맹점 지급 (-)
                    'breakage')),        -- 낙전 수익 인식 (회계 기준 ⚖️)
  amount          bigint NOT NULL,                -- 부호 있는 금액
  refund_id       uuid REFERENCES refunds(id),
  settlement_id   uuid,
  occurred_at     timestamptz NOT NULL DEFAULT now(),
  memo            text
);
CREATE INDEX ledger_entries_coupon_idx ON ledger_entries (coupon_id);
CREATE INDEX ledger_entries_order_idx ON ledger_entries (order_id);
CREATE TRIGGER ledger_entries_append_only BEFORE UPDATE OR DELETE ON ledger_entries FOR EACH ROW EXECUTE FUNCTION forbid_mutation();

-- ---------------------------------------------------------------------
-- 8. 만료 통지 (R-11): 수신자 통지는 쿠폰 단위, 구매자 통지는 주문 단위로 묶음
-- ---------------------------------------------------------------------
CREATE TABLE expiry_notices (
  id              uuid PRIMARY KEY,
  audience        text NOT NULL CHECK (audience IN ('recipient','buyer')),
  coupon_id       uuid REFERENCES coupons(id),    -- recipient
  order_id        uuid REFERENCES orders(id),     -- buyer (주문 내 만료 예정 쿠폰 묶음)
  phone_hash      bytea NOT NULL,                 -- 같은 번호 중복 제거용
  valid_until     date NOT NULL,                  -- 연장되면 새 회차 세트
  seq             smallint NOT NULL CHECK (seq BETWEEN 1 AND 3),
  status          text NOT NULL CHECK (status IN ('pending','sent','delivered','failed','skipped_duplicate')),
  attempts        int  NOT NULL DEFAULT 0,
  notification_id uuid,
  created_at      timestamptz NOT NULL DEFAULT now(),
  CHECK ((audience = 'recipient' AND coupon_id IS NOT NULL) OR (audience = 'buyer' AND order_id IS NOT NULL))
);
CREATE UNIQUE INDEX expiry_notices_recipient_uidx ON expiry_notices (coupon_id, valid_until, seq) WHERE audience = 'recipient';
CREATE UNIQUE INDEX expiry_notices_buyer_uidx ON expiry_notices (order_id, valid_until, seq) WHERE audience = 'buyer';

-- ---------------------------------------------------------------------
-- 9. 메시지 발송
-- ---------------------------------------------------------------------
CREATE TABLE message_templates (
  code            text PRIMARY KEY,
  version         int  NOT NULL,
  channel         text NOT NULL CHECK (channel IN ('alimtalk','sms')),
  kakao_template_id text,
  body            text NOT NULL,
  fallback_body   text NOT NULL,
  quiet_hours     boolean NOT NULL DEFAULT false,  -- true 면 08~21시에만 발송 (만료 통지, B2B) (R-25)
  approved_by_legal_at timestamptz NOT NULL,
  active          boolean NOT NULL DEFAULT true
);

CREATE TABLE notifications (
  id              uuid PRIMARY KEY,
  template_code   text NOT NULL REFERENCES message_templates(code),
  coupon_id       uuid REFERENCES coupons(id),
  order_id        uuid REFERENCES orders(id),
  to_phone_enc    bytea,
  to_phone_masked text NOT NULL,
  variables       jsonb NOT NULL DEFAULT '{}',     -- 개인정보·쿠폰번호·토큰 금지. 발송 시점에 원본에서 조립 (R-05)
  dedupe_key      text NOT NULL UNIQUE,
  provider_request_id text UNIQUE,                 -- 발송 전 커밋하는 요청 ID → 재시도 시 조회 (R-10)
  channel_used    text CHECK (channel_used IN ('alimtalk','lms','sms','mms')),
  provider        text NOT NULL DEFAULT 'solapi',
  provider_msg_id text,
  status          text NOT NULL CHECK (status IN ('queued','sending','accepted','delivered','failed')),
  fail_code       text,
  attempts        int  NOT NULL DEFAULT 0,
  not_before      timestamptz,                     -- 08~21시 발송 창 적용 시
  accepted_at     timestamptz,
  delivered_at    timestamptz,
  pii_purged_at   timestamptz,
  created_at      timestamptz NOT NULL DEFAULT now(),
  updated_at      timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX notifications_coupon_idx ON notifications (coupon_id);
CREATE INDEX notifications_unresolved_idx ON notifications (accepted_at) WHERE status IN ('sending','accepted');
CREATE INDEX notifications_provider_msg_idx ON notifications (provider_msg_id);
CREATE TRIGGER notifications_updated BEFORE UPDATE ON notifications FOR EACH ROW EXECUTE FUNCTION set_updated_at();
ALTER TABLE expiry_notices ADD CONSTRAINT expiry_notices_notification_fk FOREIGN KEY (notification_id) REFERENCES notifications(id);

-- ---------------------------------------------------------------------
-- 10. 비동기 작업 · 멱등성
-- ---------------------------------------------------------------------
CREATE TABLE outbox (
  id              bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
  topic           text NOT NULL,
  aggregate_id    uuid NOT NULL,
  payload         jsonb NOT NULL,                 -- ID 만 담는다. 개인정보·토큰 금지 (R-05)
  status          text NOT NULL DEFAULT 'pending' CHECK (status IN ('pending','running','done','dead')),
  attempts        int  NOT NULL DEFAULT 0,
  max_attempts    int  NOT NULL,                  -- 토픽별 정책 (R-09)
  next_run_at     timestamptz NOT NULL DEFAULT now(),
  locked_until    timestamptz,
  last_error      text,
  created_at      timestamptz NOT NULL DEFAULT now(),
  done_at         timestamptz
);
CREATE INDEX outbox_ready_idx ON outbox (next_run_at, id) WHERE status = 'pending';
CREATE INDEX outbox_stuck_idx ON outbox (locked_until) WHERE status = 'running';
CREATE INDEX outbox_dead_idx ON outbox (created_at) WHERE status = 'dead';

CREATE TABLE idempotency_keys (
  scope           text NOT NULL,
  principal       text NOT NULL,                  -- 'user:{id}' | 'phone:{hash}' | 'admin:{id}' (R-12)
  key             text NOT NULL,
  request_hash    bytea NOT NULL,
  response_status int,
  response_body   jsonb,                          -- 24시간 후 행 삭제
  locked_at       timestamptz NOT NULL DEFAULT now(), -- 완료 없이 60초 경과 시 회수
  completed_at    timestamptz,
  expires_at      timestamptz NOT NULL,
  PRIMARY KEY (scope, principal, key)
);

-- ---------------------------------------------------------------------
-- 11. 정산
-- ---------------------------------------------------------------------
CREATE TABLE merchant_settlements (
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
  EXCLUDE USING gist (merchant_id WITH =, daterange(period_start, period_end, '[]') WITH &&)
);
CREATE TABLE merchant_settlement_items (
  settlement_id   uuid NOT NULL REFERENCES merchant_settlements(id),
  coupon_id       uuid NOT NULL UNIQUE REFERENCES coupons(id),
  amount          bigint NOT NULL,
  PRIMARY KEY (settlement_id, coupon_id)
);
ALTER TABLE ledger_entries ADD CONSTRAINT ledger_entries_settlement_fk FOREIGN KEY (settlement_id) REFERENCES merchant_settlements(id);

-- ---------------------------------------------------------------------
-- 12. 운영 · 감사 · 지표 (감사 로그는 append-only, 2년 보관 R-23)
-- ---------------------------------------------------------------------
CREATE TABLE admin_users (
  id              uuid PRIMARY KEY,
  email           citext NOT NULL UNIQUE,
  password_hash   text NOT NULL,
  totp_secret_enc bytea NOT NULL,
  role            text NOT NULL CHECK (role IN ('super','ops','cs','finance','viewer')),
  active          boolean NOT NULL DEFAULT true,
  created_at      timestamptz NOT NULL DEFAULT now()
);
ALTER TABLE refunds ADD CONSTRAINT refunds_approved_by_fk FOREIGN KEY (approved_by) REFERENCES admin_users(id);
ALTER TABLE refunds ADD CONSTRAINT refunds_paid_by_fk FOREIGN KEY (paid_by) REFERENCES admin_users(id);

CREATE TABLE admin_audit_logs (
  id              bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
  admin_user_id   uuid NOT NULL REFERENCES admin_users(id),
  action          text NOT NULL,
  target_type     text NOT NULL,
  target_id       text NOT NULL,
  detail          jsonb,
  ip              inet,
  created_at      timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX admin_audit_logs_target_idx ON admin_audit_logs (target_type, target_id);
CREATE TRIGGER admin_audit_logs_append_only BEFORE UPDATE OR DELETE ON admin_audit_logs FOR EACH ROW EXECUTE FUNCTION forbid_mutation();

CREATE TABLE merchant_access_logs (              -- 가맹점의 쿠폰 조회·사용 처리 기록 (R-23)
  id              bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
  merchant_user_id uuid REFERENCES merchant_users(id),
  merchant_id     uuid NOT NULL REFERENCES merchants(id),
  action          text NOT NULL CHECK (action IN ('lookup','redeem','redeem_cancel','staff_pin_ok','staff_pin_fail')),
  coupon_id       uuid REFERENCES coupons(id),
  ip              inet,
  created_at      timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX merchant_access_logs_merchant_idx ON merchant_access_logs (merchant_id, created_at);
CREATE TRIGGER merchant_access_logs_append_only BEFORE UPDATE OR DELETE ON merchant_access_logs FOR EACH ROW EXECUTE FUNCTION forbid_mutation();

CREATE TABLE affiliate_clicks (
  id              bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
  partner         text NOT NULL,
  placement       text NOT NULL CHECK (placement IN ('order_complete')),  -- 쿠폰 페이지 노출은 자문 후 (R-25)
  region_id       uuid REFERENCES regions(id),
  order_id        uuid REFERENCES orders(id),
  session_id      text,
  created_at      timestamptz NOT NULL DEFAULT now()
);
