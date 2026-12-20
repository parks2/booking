-- =====================================================================
-- 쿠폰 선물 채널 — 데이터베이스 스키마 설계안 v1.3 (PostgreSQL 16+)
-- 설계 문서: docs/02-design/04-data-model.md
-- v1.3 변경: §5c 직접 계약 숙소(room_types, room_rates)·가맹점 알림(partner_contacts, partner_notify_settings, partner_notices), 대리 예약 주문
-- v1.3 변경: 쿠폰 발송 방식 3가지(D8: link / mms_image / text_code), 상품 상세페이지 칸(F-813) — products/coupons/b2b_campaigns.delivery_mode, message_templates.channel mms,
--            바코드 이미지 생성기 mms_image_templates / mms_image_template_versions (F-812)
-- v1.2 변경: 예약(숙소·렌터카) 1단계 포함 — §5b, 07-booking.md (D6)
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
  kind            text NOT NULL CHECK (kind IN ('service','privacy','privacy_recipient_refund','refund','minor_notice','marketing',
                                               'travel_terms','privacy_third_party')),  -- 예약: 여행 약관, 공급사 제3자 제공 (BR-94)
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
  barcode_format  text NOT NULL DEFAULT 'code128' CHECK (barcode_format IN ('code128','qr')), -- 매장 스캐너가 읽는 형식 (O-13)
  default_mms_template_id uuid,                    -- 상품 일괄 설정 때 쓰는 기본 템플릿 (FK는 아래에서)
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

-- MMS 바코드 이미지 생성기 (F-812, BR-25g): 템플릿과 게시 버전. 바코드는 벤더가 주지 않으므로 항상 직접 생성
CREATE TABLE mms_image_templates (
  id              uuid PRIMARY KEY,
  name            text NOT NULL UNIQUE,
  status          text NOT NULL DEFAULT 'draft' CHECK (status IN ('draft','published','archived')),
  draft_layout    jsonb NOT NULL DEFAULT '{}',     -- 편집 중인 레이아웃 (게시 전)
  published_version int CHECK (published_version >= 1),
  created_by      uuid NOT NULL,
  created_at      timestamptz NOT NULL DEFAULT now(),
  updated_at      timestamptz NOT NULL DEFAULT now(),
  CHECK (status <> 'published' OR published_version IS NOT NULL)
);

CREATE TABLE mms_image_template_versions (       -- 게시본. append-only (롤백 = 이전 버전을 다시 게시)
  template_id     uuid NOT NULL REFERENCES mms_image_templates(id),
  version         int  NOT NULL CHECK (version >= 1),
  preset          text NOT NULL CHECK (preset IN ('image_top','brand_color','image_full')),
  canvas_w        int  NOT NULL CHECK (canvas_w BETWEEN 320 AND 1500),
  canvas_h        int  NOT NULL CHECK (canvas_h BETWEEN 320 AND 1500),
  barcode_format  text NOT NULL DEFAULT 'code128' CHECK (barcode_format IN ('code128','qr')),
  layout          jsonb NOT NULL,                  -- {"elements":[{"type":"barcode"|"coupon_code"|"product_image"|"text"|"logo", ...}]}
  preview_checked_by uuid NOT NULL,                -- 미리보기·테스트 발송을 확인한 운영자 (BR-25g)
  published_by    uuid NOT NULL,
  published_at    timestamptz NOT NULL DEFAULT now(),
  PRIMARY KEY (template_id, version),
  -- 바코드와 쿠폰번호 숫자는 빠질 수 없다 (BR-25g)
  CHECK (layout->'elements' @> '[{"type":"barcode"}]'::jsonb),
  CHECK (layout->'elements' @> '[{"type":"coupon_code"}]'::jsonb)
);
ALTER TABLE vendors ADD CONSTRAINT vendors_default_mms_template_fk FOREIGN KEY (default_mms_template_id) REFERENCES mms_image_templates(id);
CREATE TRIGGER mms_template_versions_append_only BEFORE UPDATE OR DELETE ON mms_image_template_versions FOR EACH ROW EXECUTE FUNCTION forbid_mutation();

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
  image_url       text,                           -- 대표 이미지 (목록·상세 첫 장)
  -- 상세페이지 (F-813, BR-75~79)
  summary         text CHECK (char_length(summary) <= 60),           -- 목록·상세 상단 한 줄
  gallery         jsonb NOT NULL DEFAULT '[]' CHECK (jsonb_typeof(gallery) = 'array' AND jsonb_array_length(gallery) <= 10), -- 추가 이미지 키
  detail_blocks   jsonb NOT NULL DEFAULT '[]' CHECK (jsonb_typeof(detail_blocks) = 'array'), -- [{"type":"image"|"text"|"notice", ...}] 순서대로
  disclosure      jsonb,                          -- 상품정보제공 고시(모바일 쿠폰): 발행자, 유효기간, 이용조건, 이용 가능 매장, 환불 조건, 소비자 상담 전화
  sale_starts_at  timestamptz,
  sale_ends_at    timestamptz,
  max_per_order   int  CHECK (max_per_order BETWEEN 1 AND 100),
  detail_reviewed_at timestamptz,                 -- 상세페이지 모바일 미리보기 확인 (판매 시작 조건)
  delivery_tested_at timestamptz,                 -- 발송 방식 테스트 발송 확인 (판매 시작 조건)
  -- 쿠폰 발송 방식 (D8, BR-25): link = 알림톡/LMS + 쿠폰 페이지 URL, mms_image = 바코드 이미지 MMS, text_code = 문자(LMS/SMS)로 쿠폰번호만
  delivery_mode   text NOT NULL DEFAULT 'link' CHECK (delivery_mode IN ('link','mms_image','text_code')),
  mms_image_key   text,                           -- MMS 합성용 업체 상품 이미지 (객체 저장소 키, 바코드 미포함). 템플릿에 상품 이미지 칸이 있을 때만 필요(앱 규칙)
  mms_template_id uuid REFERENCES mms_image_templates(id), -- 바코드 이미지 생성기 템플릿 (F-812)
  mms_display_name text CHECK (char_length(mms_display_name) <= 40), -- 이미지에 넣을 제휴 상품명 (NULL 이면 brand + name)
  mms_usage_place text CHECK (char_length(mms_usage_place) <= 60),   -- 이미지에 넣을 사용처 문구
  synced_at       timestamptz,
  created_at      timestamptz NOT NULL DEFAULT now(),
  updated_at      timestamptz NOT NULL DEFAULT now(),
  CHECK (sale_price <= list_price),
  CHECK ((source = 'vendor' AND vendor_id IS NOT NULL AND vendor_goods_code IS NOT NULL AND kind = 'exchange')
      OR (source = 'direct' AND merchant_id IS NOT NULL AND kind = 'voucher')),
  UNIQUE (vendor_id, vendor_goods_code),
  CHECK (source = 'vendor' OR delivery_mode = 'link'),           -- 직접 계약 이용권은 쿠폰 페이지에서 [직원 확인] (BR-25c)
  CHECK (delivery_mode <> 'mms_image' OR mms_template_id IS NOT NULL), -- MMS 방식은 생성기 템플릿 필수 (BR-25b)
  CHECK (sale_ends_at IS NULL OR sale_starts_at IS NULL OR sale_ends_at > sale_starts_at),
  -- 판매 시작 조건 (BR-76): 대표 이미지, 상품정보 고시, 상세 미리보기 확인, 발송 테스트
  CHECK (status <> 'on_sale' OR (image_url IS NOT NULL AND disclosure IS NOT NULL
                                 AND detail_reviewed_at IS NOT NULL AND delivery_tested_at IS NOT NULL))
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
  channel         text NOT NULL CHECK (channel IN ('b2c','b2b','assisted')), -- assisted = 상담원 대리 예약(결제는 고객이 링크로, BR-106)
  assisted_by     uuid,                           -- 대리 예약한 운영자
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
  item_type       text NOT NULL DEFAULT 'coupon' CHECK (item_type IN ('coupon','stay','car')),  -- D6: 예약 1단계
  product_id      uuid REFERENCES products(id),  -- 쿠폰만
  unit_price      bigint NOT NULL CHECK (unit_price >= 0),
  quantity        int  NOT NULL CHECK (quantity BETWEEN 1 AND 10000),
  product_name    text NOT NULL,
  valid_days      int,                           -- 쿠폰만
  CHECK ((item_type = 'coupon') = (product_id IS NOT NULL AND valid_days IS NOT NULL)),
  CHECK (item_type = 'coupon' OR quantity = 1)   -- 예약 품목 1개 = 예약 1건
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
  delivery_mode   text CHECK (delivery_mode IN ('link','mms_image','text_code')), -- NULL = 상품 설정을 따름 (F-806)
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
  delivery_mode   text NOT NULL DEFAULT 'link' CHECK (delivery_mode IN ('link','mms_image','text_code')), -- 발급 시점 스냅샷 (BR-25d)
  created_at      timestamptz NOT NULL DEFAULT now(),
  updated_at      timestamptz NOT NULL DEFAULT now(),
  UNIQUE (issuer_key, code_hash),
  CHECK (status IN ('issuing','issue_failed') OR code_hash IS NOT NULL),
  CHECK (source = 'vendor' OR delivery_mode = 'link')
);
CREATE INDEX coupons_recipient_idx ON coupons (recipient_id);
CREATE INDEX coupons_order_item_idx ON coupons (order_item_id);
CREATE INDEX coupons_expiry_idx ON coupons (valid_until) WHERE status = 'active';
CREATE INDEX coupons_vendor_sync_idx ON coupons (vendor_status_checked_at)
  WHERE source = 'vendor' AND status IN ('active','expired','refund_pending');   -- R-04
CREATE TRIGGER coupons_updated BEFORE UPDATE ON coupons FOR EACH ROW EXECUTE FUNCTION set_updated_at();

-- 쿠폰 결제금액 합계는 주문 총액을 넘을 수 없다 (BR-08). B2B 청크 발급을 고려해 '이하'로 검사, 일치는 대사에서 확인
-- 주문 금액 합계 검증 (R-07, BR-89): Σ 쿠폰 paid_amount + Σ 예약 amount ≤ 주문 총액. 쿠폰·예약 양쪽 트리거가 같은 함수를 쓴다.
-- bookings 테이블은 §5b 에서 만들므로 함수 본문은 실행 시점에 해석된다.
CREATE OR REPLACE FUNCTION check_order_amounts() RETURNS trigger AS $$
DECLARE v_order uuid; v_total bigint; v_purpose text; v_sum bigint;
BEGIN
  SELECT oi.order_id, o.total, o.purpose INTO v_order, v_total, v_purpose
    FROM order_items oi JOIN orders o ON o.id = oi.order_id WHERE oi.id = NEW.order_item_id;
  SELECT COALESCE((SELECT SUM(c.paid_amount) FROM coupons c JOIN order_items oi ON oi.id = c.order_item_id WHERE oi.order_id = v_order), 0)
       + COALESCE((SELECT SUM(b.amount) FROM bookings b WHERE b.order_id = v_order), 0)
    INTO v_sum;
  IF v_sum > v_total THEN
    RAISE EXCEPTION '품목 금액 합계(%)가 주문 총액(%)을 초과합니다', v_sum, v_total;
  END IF;
  IF TG_TABLE_NAME = 'bookings' AND v_purpose = 'gift' THEN
    RAISE EXCEPTION '예약은 선물하기 주문에 담을 수 없습니다 (BR-88)';
  END IF;
  RETURN NULL;
END $$ LANGUAGE plpgsql;
CREATE CONSTRAINT TRIGGER coupons_amount_check AFTER INSERT OR UPDATE OF paid_amount ON coupons
  DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION check_order_amounts();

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
-- 5b. 예약 (숙소·렌터카) — D6: 1단계 포함. 07-booking.md
-- ---------------------------------------------------------------------
CREATE TABLE suppliers (
  id              uuid PRIMARY KEY,
  code            text NOT NULL UNIQUE,          -- onda, jeju_car_x, flight_affiliate
  name            text NOT NULL,
  kind            text NOT NULL CHECK (kind IN ('stay','car','flight')),
  mode            text NOT NULL CHECK (mode IN ('api','affiliate','direct')), -- direct = 직접 계약 숙소(가맹점 재고, 08-partner-admin.md)
  merchant_id     uuid REFERENCES merchants(id),
  supports_hold   boolean NOT NULL DEFAULT false,
  instant_confirm boolean NOT NULL DEFAULT true,
  is_paused       boolean NOT NULL DEFAULT false, -- 장애 시 판매 중지 스위치
  created_at      timestamptz NOT NULL DEFAULT now(),
  CHECK (kind <> 'flight' OR mode = 'affiliate'),  -- 1단계 항공은 제휴 연결만 (BR-95)
  CHECK ((mode = 'direct') = (merchant_id IS NOT NULL)),
  CHECK (mode <> 'direct' OR kind = 'stay')        -- 1단계 직접 계약은 숙소만 (BR-101)
);

CREATE TABLE booking_quotes (                    -- BR-82: 결제 전 재확인 견적, 15분 유효
  id              uuid PRIMARY KEY,
  supplier_id     uuid NOT NULL REFERENCES suppliers(id),
  kind            text NOT NULL CHECK (kind IN ('stay','car')),
  offer_ref       text NOT NULL,                 -- 공급사 상품·요금 식별자
  item_name       text NOT NULL,
  option_name     text NOT NULL,                 -- 객실명·차종
  start_at        timestamptz NOT NULL,
  end_at          timestamptz NOT NULL,
  guests          smallint NOT NULL CHECK (guests BETWEEN 1 AND 20),
  amount          bigint NOT NULL CHECK (amount >= 0),      -- 세금·수수료 포함 총액
  previous_amount bigint,                        -- 검색 때 금액 (변동 안내용)
  net_cost        bigint CHECK (net_cost >= 0),  -- 공급사 지급 예정액
  cancel_policy   jsonb NOT NULL,                -- [{until, refund_bps}] 스냅샷 (BR-85)
  free_cancel_until timestamptz,
  hold_ref        text,
  expires_at      timestamptz NOT NULL,
  created_at      timestamptz NOT NULL DEFAULT now(),
  CHECK (end_at > start_at),
  CHECK (expires_at > created_at)
);

CREATE TABLE bookings (
  id              uuid PRIMARY KEY,              -- 공급사 예약 멱등키 (BR-83)
  booking_no      text NOT NULL UNIQUE,          -- 고객에게 보이는 번호
  order_id        uuid NOT NULL REFERENCES orders(id),
  order_item_id   uuid NOT NULL UNIQUE REFERENCES order_items(id),
  supplier_id     uuid NOT NULL REFERENCES suppliers(id),
  quote_id        uuid NOT NULL REFERENCES booking_quotes(id),
  kind            text NOT NULL CHECK (kind IN ('stay','car')),
  status          text NOT NULL CHECK (status IN ('pending_payment','expired','booking','confirmed','failed','needs_review',
                    'awaiting_approval','cancel_requested','cancelled','cancelled_by_supplier','completed','no_show')),
  approval_due_at timestamptz,                    -- 직접 계약 승인형: 가맹점 응답 마감 (BR-103)
  room_type_id    uuid,                           -- 직접 계약 숙소 객실 (FK 는 §5c 에서)
  item_name       text NOT NULL,
  option_name     text NOT NULL,
  start_at        timestamptz NOT NULL,
  end_at          timestamptz NOT NULL,
  guests          smallint NOT NULL CHECK (guests BETWEEN 1 AND 20),
  amount          bigint NOT NULL CHECK (amount >= 0),
  net_cost        bigint CHECK (net_cost >= 0),
  cancel_policy   jsonb NOT NULL,
  free_cancel_until timestamptz,
  supplier_ref    text,                          -- 공급사 예약번호
  hold_ref        text,
  -- 투숙객·운전자 (공급사 제3자 제공, BR-94). 이용 완료 후 N일 파기
  guest_name      text,
  guest_phone_enc bytea,
  guest_phone_hash bytea NOT NULL,
  guest_phone_masked text NOT NULL,
  driver_birth_year smallint CHECK (driver_birth_year BETWEEN 1900 AND 2100),  -- 렌터카. 면허번호는 저장하지 않음 (BR-91)
  guest_pii_purged_at timestamptz,
  confirmed_at    timestamptz,
  cancelled_at    timestamptz,
  completed_at    timestamptz,
  created_at      timestamptz NOT NULL DEFAULT now(),
  updated_at      timestamptz NOT NULL DEFAULT now(),
  CHECK (end_at > start_at),
  CHECK (status IN ('pending_payment','expired','booking','awaiting_approval','failed','needs_review') OR supplier_ref IS NOT NULL),
  CHECK (status <> 'awaiting_approval' OR approval_due_at IS NOT NULL),
  CHECK (kind <> 'car' OR driver_birth_year IS NOT NULL OR guest_pii_purged_at IS NOT NULL),
  CHECK (guest_pii_purged_at IS NOT NULL OR (guest_name IS NOT NULL AND guest_phone_enc IS NOT NULL)),
  UNIQUE (supplier_id, supplier_ref)
);
CREATE INDEX bookings_order_idx ON bookings (order_id);
CREATE INDEX bookings_guest_idx ON bookings (guest_phone_hash, start_at DESC);
CREATE INDEX bookings_pending_idx ON bookings (created_at) WHERE status IN ('booking','needs_review');
CREATE INDEX bookings_upcoming_idx ON bookings (start_at) WHERE status = 'confirmed';   -- D-1 안내, 공급사 대사
CREATE TRIGGER bookings_updated BEFORE UPDATE ON bookings FOR EACH ROW EXECUTE FUNCTION set_updated_at();
CREATE CONSTRAINT TRIGGER bookings_order_total_check AFTER INSERT OR UPDATE OF amount ON bookings
  DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION check_order_amounts();

CREATE TABLE booking_events (
  id              bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
  booking_id      uuid NOT NULL REFERENCES bookings(id),
  from_status     text,
  to_status       text NOT NULL,
  actor_type      text NOT NULL CHECK (actor_type IN ('system','buyer','supplier','admin')),
  actor_id        uuid,
  reason          text,
  data            jsonb,                          -- 개인정보 금지
  created_at      timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX booking_events_booking_idx ON booking_events (booking_id, created_at);
CREATE TRIGGER booking_events_append_only BEFORE UPDATE OR DELETE ON booking_events FOR EACH ROW EXECUTE FUNCTION forbid_mutation();

CREATE TABLE supplier_webhook_events (
  id              uuid PRIMARY KEY,
  supplier_id     uuid NOT NULL REFERENCES suppliers(id),
  event_key       text NOT NULL,
  payload         jsonb NOT NULL,                 -- 1년 후 파기
  processed_at    timestamptz,
  received_at     timestamptz NOT NULL DEFAULT now(),
  UNIQUE (supplier_id, event_key)
);

-- ---------------------------------------------------------------------
-- 6. 환불 (청약철회 · 발급실패 · 만료 후 · 탈퇴/양수인 · 사용불능 · 예약 취소) — 단일 테이블 (R-03, R-06, R-18, BR-84~87)
-- ---------------------------------------------------------------------
-- =====================================================================
-- §5c 직접 계약 숙소 · 가맹점 어드민 알림 (v1.3, docs/02-design/08-partner-admin.md)
-- =====================================================================
CREATE TABLE room_types (                         -- 직접 계약 숙소의 객실 타입 (BR-101)
  id              uuid PRIMARY KEY,
  supplier_id     uuid NOT NULL REFERENCES suppliers(id),   -- mode = 'direct' 인 공급사
  name            text NOT NULL,
  base_guests     smallint NOT NULL CHECK (base_guests >= 1),
  max_guests      smallint NOT NULL,
  images          jsonb NOT NULL DEFAULT '[]' CHECK (jsonb_typeof(images) = 'array'),
  amenities       jsonb NOT NULL DEFAULT '[]',
  check_in_time   time NOT NULL,
  check_out_time  time NOT NULL,
  cancel_policy   jsonb NOT NULL,                -- [{"until_days_before":3,"refund_bps":10000}, ...]
  confirm_mode    text NOT NULL DEFAULT 'instant' CHECK (confirm_mode IN ('instant','approval')),
  approval_minutes smallint CHECK (approval_minutes BETWEEN 10 AND 120),
  active          boolean NOT NULL DEFAULT true,
  created_at      timestamptz NOT NULL DEFAULT now(),
  updated_at      timestamptz NOT NULL DEFAULT now(),
  CHECK (max_guests >= base_guests),
  CHECK ((confirm_mode = 'approval') = (approval_minutes IS NOT NULL))
);

CREATE TABLE room_rates (                         -- 날짜별 요금·재고 캘린더 (BR-102)
  room_type_id    uuid NOT NULL REFERENCES room_types(id),
  stay_date       date NOT NULL,
  price           bigint NOT NULL CHECK (price >= 0),
  allotment       smallint NOT NULL CHECK (allotment >= 0),   -- 판매할 객실 수
  sold            smallint NOT NULL DEFAULT 0 CHECK (sold >= 0),
  closed          boolean NOT NULL DEFAULT false,              -- 가맹점 판매 중지
  updated_by_type text NOT NULL CHECK (updated_by_type IN ('admin','merchant')),
  updated_at      timestamptz NOT NULL DEFAULT now(),
  PRIMARY KEY (room_type_id, stay_date),
  CHECK (sold <= allotment)                                    -- 초과 판매 금지 (행 잠금과 함께)
);
ALTER TABLE bookings ADD CONSTRAINT bookings_room_type_fk FOREIGN KEY (room_type_id) REFERENCES room_types(id);

CREATE TABLE partner_contacts (                   -- 가맹점 알림 문자 받을 번호 (가맹점당 최대 3개, 앱 규칙)
  id              uuid PRIMARY KEY,
  merchant_id     uuid NOT NULL REFERENCES merchants(id),
  name            text NOT NULL,
  phone_enc       bytea,
  phone_hash      bytea NOT NULL,
  phone_masked    text NOT NULL,
  active          boolean NOT NULL DEFAULT true,
  created_at      timestamptz NOT NULL DEFAULT now(),
  UNIQUE (merchant_id, phone_hash)
);

CREATE TABLE partner_notify_settings (            -- 이벤트별 안내 채널 (BR-110)
  merchant_id     uuid NOT NULL REFERENCES merchants(id),
  event           text NOT NULL CHECK (event IN ('booking_new_approval','booking_new_confirmed','booking_cancelled',
                                                 'checkin_tomorrow','approval_due_soon','admin_notice')),
  popup           boolean NOT NULL DEFAULT true,
  sms             boolean NOT NULL DEFAULT false,
  escalate_after_min smallint CHECK (escalate_after_min BETWEEN 1 AND 60), -- 팝업 미확인 시 문자로 (NULL = 안 함)
  quiet_from      time,                          -- 문자 방해 금지 (승인 필요 건은 무시, BR-111)
  quiet_to        time,
  PRIMARY KEY (merchant_id, event),
  CHECK (popup OR sms),
  CHECK (escalate_after_min IS NULL OR (popup AND NOT sms)),
  CHECK ((quiet_from IS NULL) = (quiet_to IS NULL))
);

CREATE TABLE partner_notices (                    -- 가맹점에 보낸 안내 한 건 (팝업·문자 기록, BR-112)
  id              uuid PRIMARY KEY,
  merchant_id     uuid NOT NULL REFERENCES merchants(id),
  booking_id      uuid REFERENCES bookings(id),
  event           text NOT NULL,
  title           text NOT NULL,                 -- 개인정보 없음 (투숙객 이름은 마스킹)
  body            text NOT NULL,
  via_popup       boolean NOT NULL,
  via_sms         boolean NOT NULL,
  popup_acked_at  timestamptz,
  acked_by        uuid REFERENCES merchant_users(id),
  escalated_at    timestamptz,                   -- 팝업 미확인으로 문자 전환한 시각
  sms_notification_id uuid,                      -- notifications.id (문자 발송 기록)
  sent_by_admin   uuid,                          -- 운영자 수동 안내 (event = 'admin_notice')
  created_at      timestamptz NOT NULL DEFAULT now(),
  CHECK (via_popup OR via_sms OR escalated_at IS NOT NULL),
  CHECK (popup_acked_at IS NULL OR via_popup),
  CHECK ((popup_acked_at IS NULL) = (acked_by IS NULL)),
  CHECK ((event = 'admin_notice') = (sent_by_admin IS NOT NULL))
);
CREATE INDEX partner_notices_unacked_idx ON partner_notices (merchant_id, created_at) WHERE via_popup AND popup_acked_at IS NULL;

CREATE TABLE refunds (
  id              uuid PRIMARY KEY,
  coupon_id       uuid REFERENCES coupons(id),
  booking_id      uuid REFERENCES bookings(id),
  order_id        uuid NOT NULL REFERENCES orders(id),
  kind            text NOT NULL CHECK (kind IN
                    ('withdrawal_7d','issue_failed','after_expiry','withdrawal_member','transferee','merchant_unavailable','admin',
                     'booking_cancel','booking_failed','supplier_cancel')),
  method          text NOT NULL CHECK (method IN ('pg_cancel','bank_transfer')),
  requester_type  text NOT NULL CHECK (requester_type IN ('buyer','recipient','system','admin')),
  requester_phone_hash bytea,
  base_amount     bigint NOT NULL CHECK (base_amount >= 0),
  refund_rate_bps int  NOT NULL CHECK (refund_rate_bps BETWEEN 0 AND 10000),
  refund_amount   bigint NOT NULL CHECK (refund_amount >= 0),
  -- 벤더(예약은 공급사) 취소가 성공해야 다음 단계로 진행 (R-03, R-04, BR-86)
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
  CHECK ((coupon_id IS NULL) <> (booking_id IS NULL)),          -- 쿠폰 또는 예약 중 정확히 하나
  CHECK ((kind IN ('booking_cancel','booking_failed','supplier_cancel')) = (booking_id IS NOT NULL)),
  CHECK (booking_id IS NULL OR method = 'pg_cancel'),
  CHECK (method = 'pg_cancel' OR (bank_code IS NOT NULL AND (account_enc IS NOT NULL OR account_purged_at IS NOT NULL))),
  CHECK (method = 'bank_transfer' OR pg_idempotency_key IS NOT NULL),
  -- 10만원 이상 계좌 환불은 승인자와 지급자 분리 (R-21)
  CHECK (NOT (method = 'bank_transfer' AND status = 'completed' AND refund_amount >= 100000)
         OR (approved_by IS NOT NULL AND paid_by IS NOT NULL AND approved_by <> paid_by)),
  CHECK (status <> 'completed' OR method = 'pg_cancel' OR holder_verified_at IS NOT NULL)
);
CREATE UNIQUE INDEX refunds_open_uidx ON refunds (coupon_id)
  WHERE status IN ('requested','vendor_cancelling','approved','processing','needs_review');
CREATE UNIQUE INDEX refunds_booking_open_uidx ON refunds (booking_id)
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
  booking_id      uuid REFERENCES bookings(id),   -- 예약 매출·공급사 원가 (BR-93)
  order_id        uuid NOT NULL REFERENCES orders(id),
  entry_type      text NOT NULL CHECK (entry_type IN (
                    'sale',              -- 고객 결제 (+)
                    'pg_cancel',         -- PG 취소 환불 (-)
                    'bank_refund',       -- 계좌 환불 (-)
                    'vendor_cost',       -- 벤더·공급사 매입 대금 (-)
                    'vendor_recovery',   -- 벤더·공급사 취소 회수 (+)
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
CREATE INDEX ledger_entries_booking_idx ON ledger_entries (booking_id) WHERE booking_id IS NOT NULL;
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
  channel         text NOT NULL CHECK (channel IN ('alimtalk','sms','mms')), -- mms: body=MMS 본문, fallback_body=SMS 단문(쿠폰번호)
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
  variables       jsonb NOT NULL DEFAULT '{}',     -- 개인정보·쿠폰번호·토큰 금지. 발송 시점에 원본에서 조립 (R-05). MMS 합성 이미지도 저장하지 않음 (BR-25e)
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
  placement       text NOT NULL CHECK (placement IN ('order_complete','flight_search')),  -- 쿠폰 페이지 노출은 자문 후 (R-25), 항공 연결 (BR-95)
  region_id       uuid REFERENCES regions(id),
  order_id        uuid REFERENCES orders(id),
  session_id      text,
  created_at      timestamptz NOT NULL DEFAULT now()
);

-- 상품 발송 설정 테스트 발송 기록 (BR-25b·77, F-809·810).
-- 발송 방식·생성기 템플릿을 바꿀 때 "이 설정으로 테스트를 보냈다"는 증거. 저장(PUT /products/{id}/delivery)이
-- 같은 상품·같은 설정의 24시간 안 기록을 확인하고 delivery_tested_at을 갱신한다.
CREATE TABLE product_delivery_tests (
  id          uuid PRIMARY KEY,
  product_id  uuid NOT NULL REFERENCES products(id),
  config      jsonb NOT NULL,          -- {deliveryMode, mmsTemplateId, mmsTemplateVersion, mmsDisplayName, mmsUsagePlace}
  admin_id    uuid NOT NULL REFERENCES admin_users(id),
  to_masked   text NOT NULL,
  channel     text NOT NULL,           -- 실제로 보낸 채널 (alimtalk·sms·lms·mms)
  created_at  timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX product_delivery_tests_product_idx ON product_delivery_tests (product_id, created_at DESC);

-- 금칙어 (BR-30·78, F-203): 운영 어드민에서 등록한다. 메시지 카드, 상품 상세 블록, 발송 문구(제휴 상품명·사용처),
-- 바코드 이미지 템플릿의 고정 문구에 적용한다. 비교는 normalized(소문자, 공백·구분 기호 제거)끼리 "포함"으로 한다.
CREATE TABLE banned_words (
  id          uuid PRIMARY KEY,
  word        text NOT NULL CHECK (char_length(word) BETWEEN 1 AND 30),
  normalized  text NOT NULL UNIQUE CHECK (char_length(normalized) >= 2),
  note        text CHECK (char_length(note) <= 100),
  created_by  uuid NOT NULL REFERENCES admin_users(id),
  created_at  timestamptz NOT NULL DEFAULT now()
);

-- 0004_refund_holder.sql
-- 만료 후 환불 (BR-42): 예금주 확인 결과와 화면용 가린 계좌, 승인 시각.
-- holder_check는 계좌 환불(bank_transfer)에만 쓴다. 계좌를 바꾸면 pending으로 돌아가고 holder_verified_at을 지운다.
ALTER TABLE refunds
  ADD COLUMN holder_check text CHECK (holder_check IN ('pending','verified','mismatch','not_found')),
  ADD COLUMN holder_checked_at timestamptz,
  ADD COLUMN account_masked text,                 -- 끝 4자리만. 지급 후에도 남긴다 (원문은 파기)
  ADD COLUMN approved_at timestamptz,
  ADD CONSTRAINT refunds_holder_check_method CHECK ((holder_check IS NULL) = (method = 'pg_cancel')),
  ADD CONSTRAINT refunds_holder_verified CHECK ((holder_check = 'verified') = (holder_verified_at IS NOT NULL) OR method = 'pg_cancel');

-- 0005_app_settings.sql
-- 운영 설정 (어드민에서 바꾼다). 값은 키별 JSON, 바꾼 사람·시각을 남기고 변경 내역은 감사 로그(BR-54)에 둔다.
CREATE TABLE app_settings (
  key         text PRIMARY KEY CHECK (key ~ '^[a-z_.]+$'),
  value       jsonb NOT NULL,
  updated_by  uuid REFERENCES admin_users(id),
  updated_at  timestamptz NOT NULL DEFAULT now()
);
CREATE TRIGGER app_settings_updated BEFORE UPDATE ON app_settings FOR EACH ROW EXECUTE FUNCTION set_updated_at();

-- 만료 통지 (BR-50): 전체 켜기, 회차(30·7·1일 전), 대상(받는 분·구매자). 기본은 모두 켬
INSERT INTO app_settings (key, value) VALUES
  ('expiry_notice', '{"enabled": true, "recipient": true, "buyer": true, "rounds": {"d30": true, "d7": true, "d1": true}}');

-- 가맹점 사용 불가 일괄 환불 (BR-43a, R-18): 운영자가 가맹점 단위로 한 번에 신청한 묶음.
-- 개별 환불은 refunds(kind=merchant_unavailable, 100%, PG 취소)로 만들고 batch_id로 묶어 진행 상황을 본다.
CREATE TABLE refund_batches (
  id              uuid PRIMARY KEY,
  merchant_id     uuid NOT NULL REFERENCES merchants(id),
  reason          text NOT NULL CHECK (char_length(reason) BETWEEN 2 AND 200),
  requested_by    uuid NOT NULL REFERENCES admin_users(id),
  coupon_count    int  NOT NULL CHECK (coupon_count > 0),
  total_amount    bigint NOT NULL CHECK (total_amount >= 0),
  created_at      timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX refund_batches_merchant_idx ON refund_batches (merchant_id, created_at DESC);

ALTER TABLE refunds ADD COLUMN batch_id uuid REFERENCES refund_batches(id),
  ADD CONSTRAINT refunds_batch_kind CHECK (batch_id IS NULL OR kind = 'merchant_unavailable');
CREATE INDEX refunds_batch_idx ON refunds (batch_id) WHERE batch_id IS NOT NULL;

-- 벤더 단위 사용 불가 일괄 환불 (BR-43a 벤더 도산). 묶음은 가맹점 또는 벤더 중 하나에 속한다.
-- 벤더가 응답하지 않으면 PIN 취소를 생략하고 카드 취소만 할 수 있다(재무 권한, 감사 로그). 그 환불은 vendor_cancel = 'skipped'.
ALTER TABLE refund_batches
  ALTER COLUMN merchant_id DROP NOT NULL,
  ADD COLUMN vendor_id uuid REFERENCES vendors(id),
  ADD COLUMN skip_vendor_cancel boolean NOT NULL DEFAULT false,
  ADD CONSTRAINT refund_batches_scope CHECK ((merchant_id IS NULL) <> (vendor_id IS NULL)),
  ADD CONSTRAINT refund_batches_skip CHECK (NOT skip_vendor_cancel OR vendor_id IS NOT NULL);
CREATE INDEX refund_batches_vendor_idx ON refund_batches (vendor_id, created_at DESC) WHERE vendor_id IS NOT NULL;

ALTER TABLE refunds DROP CONSTRAINT refunds_vendor_cancel_check,
  ADD CONSTRAINT refunds_vendor_cancel_check
    CHECK (vendor_cancel IN ('not_required','pending','succeeded','failed_used','failed_error','skipped')),
  ADD CONSTRAINT refunds_vendor_skipped_batch CHECK (vendor_cancel <> 'skipped' OR batch_id IS NOT NULL);

-- 가맹점 월 정산 (BR-60·61, F-807): 생성(draft) → 확정(confirmed, 정산 계좌 스냅샷) → 지급(paid, 확정자와 다른 재무 담당)
-- 정산 계좌는 가맹점에 암호화해 두고(예금주 확인 후), 화면에는 은행·끝 4자리만 보인다.
ALTER TABLE merchants
  ADD COLUMN settle_bank_code text,
  ADD COLUMN settle_account_masked text,
  ADD COLUMN settle_holder text,
  ADD COLUMN settle_verified_at timestamptz,
  ADD CONSTRAINT merchants_settle_account CHECK ((settle_bank_enc IS NULL) = (settle_bank_code IS NULL));

ALTER TABLE merchant_settlements
  ADD COLUMN commission_bps int NOT NULL DEFAULT 0 CHECK (commission_bps BETWEEN 0 AND 10000),
  ADD COLUMN generated_by uuid REFERENCES admin_users(id),
  ADD COLUMN confirmed_by uuid REFERENCES admin_users(id),
  ADD COLUMN confirmed_at timestamptz,
  ADD COLUMN paid_by uuid REFERENCES admin_users(id),
  ADD COLUMN bank_code text,
  ADD COLUMN account_masked text,
  ADD CONSTRAINT merchant_settlements_confirmed CHECK (status = 'draft' OR (confirmed_by IS NOT NULL AND confirmed_at IS NOT NULL AND bank_code IS NOT NULL)),
  ADD CONSTRAINT merchant_settlements_paid CHECK (status <> 'paid' OR (paid_by IS NOT NULL AND paid_at IS NOT NULL AND paid_by <> confirmed_by));
CREATE INDEX merchant_settlements_period_idx ON merchant_settlements (period_start, status);

ALTER TABLE merchant_settlement_items
  ADD COLUMN commission bigint NOT NULL DEFAULT 0 CHECK (commission >= 0),
  ADD COLUMN used_at timestamptz NOT NULL DEFAULT now(),
  ADD CONSTRAINT merchant_settlement_items_amount CHECK (amount >= commission);

-- 0009_settlement_account_snapshot.sql
-- 정산 확정 때 지급 계좌 전체(암호문)·예금주를 남긴다.
-- 이체 목록은 이 스냅샷으로 만든다: 확정 뒤 가맹점 계좌를 바꿔도 확정한 계좌로만 이체 목록이 나온다
ALTER TABLE merchant_settlements
  ADD COLUMN account_enc bytea,
  ADD COLUMN account_holder text;
UPDATE merchant_settlements s SET account_enc = m.settle_bank_enc, account_holder = m.settle_holder
  FROM merchants m WHERE m.id = s.merchant_id AND s.status <> 'draft' AND s.account_enc IS NULL;
ALTER TABLE merchant_settlements
  ADD CONSTRAINT merchant_settlements_account_snapshot CHECK (status = 'draft' OR (account_enc IS NOT NULL AND account_holder IS NOT NULL));

-- 0010_admin_totp_last_step.sql
-- 같은 인증 코드를 다시 쓰지 못하게 마지막으로 쓴 TOTP 시간 칸(30초 단위)을 남긴다
ALTER TABLE admin_users ADD COLUMN totp_last_step bigint;

-- 0011_otp_rate_limits.sql
-- 인증 문자 남용 방지: 요청 IP(키 해시, 원문 저장 안 함)별·전체 한도와 차단 기록
ALTER TABLE phone_verifications ADD COLUMN ip_hash bytea;
CREATE INDEX phone_verifications_ip_idx ON phone_verifications (ip_hash, created_at DESC) WHERE ip_hash IS NOT NULL;
CREATE INDEX phone_verifications_created_idx ON phone_verifications (created_at DESC);

CREATE TABLE otp_send_blocks (
  id          bigserial PRIMARY KEY,
  ip_hash     bytea,
  reason      text NOT NULL CHECK (reason IN ('ip_burst','ip_phones','ip_daily','global')),
  created_at  timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX otp_send_blocks_created_idx ON otp_send_blocks (created_at DESC);

-- 0012_admin_sessions.sql
-- 운영자 세션: 토큰(sid)마다 한 행. 로그아웃·모든 기기 로그아웃·유휴 시간 초과를 서버에서 끊는다
CREATE TABLE admin_sessions (
  id              uuid PRIMARY KEY,
  admin_user_id   uuid NOT NULL REFERENCES admin_users(id),
  created_at      timestamptz NOT NULL DEFAULT now(),
  expires_at      timestamptz NOT NULL,
  last_seen_at    timestamptz NOT NULL DEFAULT now(),
  revoked_at      timestamptz,
  revoked_reason  text CHECK (revoked_reason IN ('logout','logout_all')),
  CHECK ((revoked_at IS NULL) = (revoked_reason IS NULL))
);
CREATE INDEX admin_sessions_admin_idx ON admin_sessions (admin_user_id) WHERE revoked_at IS NULL;

-- 0013_admin_login_attempts.sql
-- 운영자 로그인 시도 (IP는 키 해시만). 잠금 판단: 계정+IP 5번, 계정 전체 20번, IP 전체 20번 (15분)
CREATE TABLE admin_login_attempts (
  id              bigserial PRIMARY KEY,
  admin_user_id   uuid REFERENCES admin_users(id),
  ip_hash         bytea,
  ok              boolean NOT NULL,
  created_at      timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX admin_login_attempts_admin_idx ON admin_login_attempts (admin_user_id, created_at DESC);
CREATE INDEX admin_login_attempts_ip_idx ON admin_login_attempts (ip_hash, created_at DESC) WHERE ip_hash IS NOT NULL;

-- 0014_settle_account_changed_by.sql
-- 정산 계좌를 바꾼 운영자: 바꾼 사람은 24시간 동안 그 가맹점 정산을 확정하지 못한다 (계좌 바꿔치기 방지, 두 사람 확인)
ALTER TABLE merchants ADD COLUMN settle_changed_by uuid REFERENCES admin_users(id);

-- 0015_product_detail_review.sql
-- 판매 중 상품 상세 다시 검수 (BR-76·77)
-- 판매 중 상품의 추가 이미지·상세 블록을 고치면 초안(detail_draft)에 두고, 고친 사람이 아닌 운영자가 미리보기로 확인해야 고객 화면에 반영한다.
-- 판매 전·중지 상품은 바로 반영하되 검수 표시(detail_reviewed_at)를 지운다 → 다시 확인해야 판매 시작 조건을 채운다.
ALTER TABLE products
  ADD COLUMN detail_edited_by   uuid REFERENCES admin_users(id),   -- 고객 화면 상세를 마지막으로 바꾼 사람 (판매 전 상품)
  ADD COLUMN detail_reviewed_by uuid REFERENCES admin_users(id),
  ADD COLUMN detail_draft       jsonb CHECK (detail_draft IS NULL OR (
                                  jsonb_typeof(detail_draft->'gallery') = 'array'
                                  AND jsonb_array_length(detail_draft->'gallery') <= 10
                                  AND jsonb_typeof(detail_draft->'blocks') = 'array')),
  ADD COLUMN detail_draft_by    uuid REFERENCES admin_users(id),
  ADD COLUMN detail_draft_at    timestamptz,
  ADD COLUMN detail_rejected_reason text CHECK (char_length(detail_rejected_reason) <= 200),
  ADD COLUMN detail_rejected_by uuid REFERENCES admin_users(id),
  ADD CHECK ((detail_draft IS NULL) = (detail_draft_at IS NULL)),
  ADD CHECK (detail_draft IS NOT NULL OR detail_rejected_reason IS NULL);

CREATE INDEX products_detail_draft_idx ON products (detail_draft_at) WHERE detail_draft IS NOT NULL;

-- 0016_product_uploads.sql
-- 상품에 붙기 전 올린 추가·상세 이미지 (저장하지 않고 떠나면 남는 파일 정리)
-- 올릴 때 기록하고, 24시간 지나도 상품(고객 화면·초안) 어디에도 없으면 워커가 파일과 기록을 지운다.
CREATE TABLE product_uploads (
  key        text PRIMARY KEY,
  product_id uuid NOT NULL REFERENCES products(id),
  created_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX product_uploads_created_idx ON product_uploads (created_at);

-- 0017_settlement_booking_items.sql
-- 직접 계약 숙소 예약도 가맹점 월 정산에 넣는다 (BR-105): 이용 완료·노쇼 예약의 (결제 금액 − 환불) − 수수료
-- 정산 항목은 쿠폰 또는 예약 하나 (각각 한 번만 정산)
ALTER TABLE merchant_settlement_items DROP CONSTRAINT merchant_settlement_items_pkey;
ALTER TABLE merchant_settlement_items ALTER COLUMN coupon_id DROP NOT NULL;
ALTER TABLE merchant_settlement_items
  ADD COLUMN id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
  ADD COLUMN booking_id uuid UNIQUE REFERENCES bookings(id),
  ADD CONSTRAINT merchant_settlement_items_target CHECK ((coupon_id IS NULL) <> (booking_id IS NULL));
CREATE INDEX merchant_settlement_items_settlement_idx ON merchant_settlement_items (settlement_id);
COMMENT ON COLUMN merchant_settlement_items.used_at IS '쿠폰 사용 시각 또는 예약 이용 완료 시각 (정산 달 판단·이월)';

-- 0018_partner_settlements.sql
-- 벤더(쿠폰)·공급사(숙소·렌터카 API) 월 정산 대사 (BR-93): 원장(매입 − 회수)과 상대가 보낸 정산서를 건별로 맞춘다
-- 생성(draft, 원장 기준 예정액) → 정산서 올리기(건별 대사) → 확정(차이가 있으면 사유) → 지급 완료(확정한 사람과 다른 재무 담당)
CREATE TABLE partner_settlements (
  id               uuid PRIMARY KEY,
  vendor_id        uuid REFERENCES vendors(id),
  supplier_id      uuid REFERENCES suppliers(id),
  period_start     date NOT NULL,
  period_end       date NOT NULL,
  expected_count   int    NOT NULL DEFAULT 0,
  expected_amount  bigint NOT NULL DEFAULT 0,          -- 원장 기준 지급 예정액 (매입 − 회수)
  statement_count  int,
  statement_amount bigint,                             -- 상대 정산서 합계
  mismatch_count   int    NOT NULL DEFAULT 0,
  payout_amount    bigint,                             -- 확정한 지급액 (정산서 금액)
  diff_reason      text CHECK (char_length(diff_reason) <= 300),
  status           text NOT NULL DEFAULT 'draft' CHECK (status IN ('draft','confirmed','paid')),
  generated_by     uuid REFERENCES admin_users(id),
  statement_by     uuid REFERENCES admin_users(id),
  statement_at     timestamptz,
  confirmed_by     uuid REFERENCES admin_users(id),
  confirmed_at     timestamptz,
  paid_by          uuid REFERENCES admin_users(id),
  paid_at          timestamptz,
  created_at       timestamptz NOT NULL DEFAULT now(),
  CHECK ((vendor_id IS NULL) <> (supplier_id IS NULL)),
  CHECK (period_end >= period_start),
  CHECK (status = 'draft' OR (statement_amount IS NOT NULL AND payout_amount IS NOT NULL AND confirmed_by IS NOT NULL)),
  CHECK (status = 'draft' OR mismatch_count = 0 OR diff_reason IS NOT NULL),
  CHECK (status <> 'paid' OR (paid_by IS NOT NULL AND paid_at IS NOT NULL AND paid_by <> confirmed_by))
);
CREATE UNIQUE INDEX partner_settlements_period_uidx ON partner_settlements (COALESCE(vendor_id, supplier_id), period_start);

CREATE TABLE partner_settlement_lines (
  id            bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
  settlement_id uuid NOT NULL REFERENCES partner_settlements(id) ON DELETE CASCADE,
  ref           text NOT NULL,                         -- 벤더 거래 ID(쿠폰) · 공급사 예약번호
  coupon_id     uuid REFERENCES coupons(id),
  booking_id    uuid REFERENCES bookings(id),
  our_amount    bigint,                                -- 원장 (없으면 NULL)
  their_amount  bigint,                                -- 정산서 (없으면 NULL)
  result        text NOT NULL CHECK (result IN ('pending','matched','amount_diff','missing_in_statement','missing_in_ledger')),
  UNIQUE (settlement_id, ref)
);

-- 항공 제휴 수수료 (BR-95, 1단계는 연결만): 제휴처 월 보고서를 받아 기록하고, 입금되면 입금 확인
CREATE TABLE affiliate_statements (
  id                uuid PRIMARY KEY,
  partner           text NOT NULL,
  period_start      date NOT NULL,
  clicks            int  NOT NULL,                     -- 우리 기록 (affiliate_clicks)
  reported_clicks   int  CHECK (reported_clicks >= 0),
  reported_bookings int  NOT NULL CHECK (reported_bookings >= 0),
  commission_amount bigint NOT NULL CHECK (commission_amount >= 0),
  memo              text CHECK (char_length(memo) <= 300),
  status            text NOT NULL DEFAULT 'recorded' CHECK (status IN ('recorded','received')),
  recorded_by       uuid NOT NULL REFERENCES admin_users(id),
  recorded_at       timestamptz NOT NULL DEFAULT now(),
  received_by       uuid REFERENCES admin_users(id),
  received_at       timestamptz,
  UNIQUE (partner, period_start),
  CHECK (status = 'recorded' OR (received_by IS NOT NULL AND received_at IS NOT NULL))
);

-- 0019_partner_auth.sql
-- 가맹점 어드민 로그인 (08-partner-admin, 05-api §3): 아이디 + 비밀번호. 운영자가 계정을 만들고 임시 비밀번호를 전달,
-- 첫 로그인에서 바꿔야 다른 화면을 쓸 수 있다. 정산은 대표(owner) 계정만 본다
ALTER TABLE merchant_users
  ADD COLUMN role text NOT NULL DEFAULT 'staff' CHECK (role IN ('owner','staff')),
  ADD COLUMN must_change_password boolean NOT NULL DEFAULT true,
  ADD COLUMN password_changed_at timestamptz,
  ADD COLUMN created_by uuid REFERENCES admin_users(id);
CREATE INDEX merchant_users_merchant_idx ON merchant_users (merchant_id);

-- 가맹점 세션: 토큰(sid)마다 한 행. 로그아웃·비밀번호 변경·계정 정지·유휴 시간 초과를 서버에서 끊는다
CREATE TABLE merchant_sessions (
  id               uuid PRIMARY KEY,
  merchant_user_id uuid NOT NULL REFERENCES merchant_users(id),
  created_at       timestamptz NOT NULL DEFAULT now(),
  expires_at       timestamptz NOT NULL,
  last_seen_at     timestamptz NOT NULL DEFAULT now(),
  revoked_at       timestamptz,
  revoked_reason   text CHECK (revoked_reason IN ('logout','logout_all','password_changed','password_reset','deactivated')),
  CHECK ((revoked_at IS NULL) = (revoked_reason IS NULL))
);
CREATE INDEX merchant_sessions_user_idx ON merchant_sessions (merchant_user_id) WHERE revoked_at IS NULL;

-- 가맹점 로그인 시도 (IP는 키 해시만). 잠금: 계정+IP 5번, 계정 전체 20번, IP 전체 20번 (15분) — 운영자와 같다
CREATE TABLE merchant_login_attempts (
  id               bigserial PRIMARY KEY,
  merchant_user_id uuid REFERENCES merchant_users(id),
  ip_hash          bytea,
  ok               boolean NOT NULL,
  created_at       timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX merchant_login_attempts_user_idx ON merchant_login_attempts (merchant_user_id, created_at DESC);
CREATE INDEX merchant_login_attempts_ip_idx ON merchant_login_attempts (ip_hash, created_at DESC) WHERE ip_hash IS NOT NULL;

-- 0020_partner_bookings.sql
-- 가맹점 예약 처리 (08-partner-admin BR-103·104·109): 체크인·노쇼 신고·운영자 확인, 투숙객 연락처 열람 기록
ALTER TABLE bookings
  ADD COLUMN checked_in_at       timestamptz,
  ADD COLUMN checked_in_by       uuid REFERENCES merchant_users(id),
  ADD COLUMN no_show_reported_at timestamptz,
  ADD COLUMN no_show_reported_by uuid REFERENCES merchant_users(id),
  ADD COLUMN no_show_decision    text CHECK (no_show_decision IN ('confirmed','rejected')),
  ADD COLUMN no_show_decided_at  timestamptz,
  ADD COLUMN no_show_decided_by  uuid REFERENCES admin_users(id),
  ADD CONSTRAINT bookings_checkin_pair CHECK ((checked_in_at IS NULL) = (checked_in_by IS NULL)),
  ADD CONSTRAINT bookings_no_show_report_pair CHECK ((no_show_reported_at IS NULL) = (no_show_reported_by IS NULL)),
  ADD CONSTRAINT bookings_no_show_decision CHECK (
    (no_show_decision IS NULL) = (no_show_decided_at IS NULL)
    AND (no_show_decision IS NULL) = (no_show_decided_by IS NULL)
    AND (no_show_decision IS NULL OR no_show_reported_at IS NOT NULL)),
  ADD CONSTRAINT bookings_checkin_or_no_show CHECK (checked_in_at IS NULL OR no_show_reported_at IS NULL);
-- 운영자 확인 대기 노쇼 신고
CREATE INDEX bookings_no_show_pending_idx ON bookings (no_show_reported_at)
  WHERE no_show_reported_at IS NOT NULL AND no_show_decision IS NULL;

-- 가맹점 직원이 바꾼 예약 상태도 이력에 남긴다
ALTER TABLE booking_events DROP CONSTRAINT booking_events_actor_type_check;
ALTER TABLE booking_events ADD CONSTRAINT booking_events_actor_type_check
  CHECK (actor_type IN ('system','buyer','supplier','admin','merchant'));

-- 투숙객 연락처 원문 열람 기록 (BR-109)
ALTER TABLE merchant_access_logs ADD COLUMN booking_id uuid REFERENCES bookings(id);
ALTER TABLE merchant_access_logs DROP CONSTRAINT merchant_access_logs_action_check;
ALTER TABLE merchant_access_logs ADD CONSTRAINT merchant_access_logs_action_check
  CHECK (action IN ('lookup','redeem','redeem_cancel','staff_pin_ok','staff_pin_fail','booking_phone_reveal'));

-- 0021_partner_notices_staff.sql
-- 대표가 직원 계정을 관리한다 (08-partner-admin BR-107): 누가 만들었는지와 한 일 기록
ALTER TABLE merchant_users ADD COLUMN created_by_member uuid REFERENCES merchant_users(id);

CREATE TABLE merchant_account_events (
  id              bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
  merchant_id     uuid NOT NULL REFERENCES merchants(id),
  actor_user_id   uuid NOT NULL REFERENCES merchant_users(id),
  target_user_id  uuid NOT NULL REFERENCES merchant_users(id),
  action          text NOT NULL CHECK (action IN ('create','reset_password','activate','deactivate')),
  created_at      timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX merchant_account_events_merchant_idx ON merchant_account_events (merchant_id, created_at);
CREATE TRIGGER merchant_account_events_append_only BEFORE UPDATE OR DELETE ON merchant_account_events
  FOR EACH ROW EXECUTE FUNCTION forbid_mutation();

-- 안내 팝업 실시간 전달 (BR-113): 안내를 넣으면 같은 트랜잭션에서 가맹점 채널로 알린다
CREATE FUNCTION partner_notice_notify() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
  IF NEW.via_popup THEN
    PERFORM pg_notify('partner_notice', NEW.merchant_id::text);
  END IF;
  RETURN NEW;
END $$;
CREATE TRIGGER partner_notices_notify AFTER INSERT OR UPDATE OF popup_acked_at ON partner_notices
  FOR EACH ROW EXECUTE FUNCTION partner_notice_notify();

-- 0022_partner_alerts.sql
-- 가맹점 알림 문자 (08-partner-admin BR-110·111·114·115)
-- 알림 번호는 등록할 때 그 번호로 받은 인증번호로 확인한다 (BR-115)
ALTER TABLE phone_verifications DROP CONSTRAINT phone_verifications_purpose_check;
ALTER TABLE phone_verifications ADD CONSTRAINT phone_verifications_purpose_check
  CHECK (purpose IN ('purchase','order_lookup','refund','member_phone','partner_contact'));

ALTER TABLE partner_contacts
  ADD COLUMN verification_id uuid REFERENCES phone_verifications(id), -- 확인 대기 중인 인증
  ADD COLUMN verified_at     timestamptz,                             -- NULL = 아직 확인 전 (문자 안 보냄)
  ADD COLUMN created_by      uuid REFERENCES merchant_users(id),
  ADD COLUMN updated_at      timestamptz NOT NULL DEFAULT now();
CREATE INDEX partner_contacts_merchant_idx ON partner_contacts (merchant_id) WHERE active AND verified_at IS NOT NULL;

-- 설정을 누가 언제 바꿨는지
ALTER TABLE partner_notify_settings
  ADD COLUMN updated_by uuid REFERENCES merchant_users(id),
  ADD COLUMN updated_at timestamptz NOT NULL DEFAULT now(),
  -- 방해 금지 시간은 이벤트마다 같은 값을 쓰지만 이벤트 행에 둔 설계를 따른다
  ADD CONSTRAINT partner_notify_settings_quiet_diff CHECK (quiet_from IS NULL OR quiet_from <> quiet_to);

-- 안내 한 건에 문자는 번호 수만큼 나간다. sms_notification_id 는 첫 번째 것, 나머지는 notifications.variables 의 partnerNoticeId 로 찾는다
-- 문자 전환 스케줄과 마감 임박 스케줄이 찾는 조건
CREATE INDEX partner_notices_escalate_idx ON partner_notices (created_at)
  WHERE via_popup AND NOT via_sms AND popup_acked_at IS NULL AND escalated_at IS NULL;
CREATE UNIQUE INDEX partner_notices_due_soon_uq ON partner_notices (booking_id) WHERE event = 'approval_due_soon';
CREATE INDEX partner_notices_admin_idx ON partner_notices (merchant_id, created_at) WHERE event = 'admin_notice';
-- 안내 한 건으로 나간 문자 찾기 (운영 어드민 안내 기록)
CREATE INDEX notifications_partner_notice_idx ON notifications ((variables->>'partnerNoticeId'));

-- 0023_manual_holder_check.sql
-- 예금주 확인 수동 모드 (ACCOUNT_VERIFY_PROVIDER=manual): 조회 업체 계약 전에는 운영자가 직접 확인하고 누가 했는지 남긴다
ALTER TABLE refunds
  ADD COLUMN holder_checked_by uuid REFERENCES admin_users(id),  -- NULL = 조회 업체 결과
  ADD COLUMN holder_check_memo text CHECK (char_length(holder_check_memo) <= 200);
ALTER TABLE merchants
  ADD COLUMN settle_holder_check text CHECK (settle_holder_check IN ('api','manual'));  -- 정산 계좌 예금주를 어떻게 확인했나

-- 0024_template_versions.sql
-- 운영 어드민에서 메시지 템플릿·약관을 등록한다 (운영 DB에는 개발 시드가 들어가지 않는다)
-- 템플릿을 바꿀 때마다 이전 문구와 법무 승인 기록을 남긴다 (추가만)
CREATE TABLE message_template_versions (
  id              bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
  code            text NOT NULL REFERENCES message_templates(code),
  version         int  NOT NULL,
  channel         text NOT NULL CHECK (channel IN ('alimtalk','sms','mms')),
  kakao_template_id text,
  body            text NOT NULL,
  fallback_body   text NOT NULL,
  active          boolean NOT NULL,
  legal_note      text NOT NULL CHECK (char_length(legal_note) BETWEEN 2 AND 200), -- 법무 승인 기록 (누가·언제·문서 번호)
  changed_by      uuid NOT NULL REFERENCES admin_users(id),
  created_at      timestamptz NOT NULL DEFAULT now(),
  UNIQUE (code, version)
);
CREATE TRIGGER message_template_versions_append_only BEFORE UPDATE OR DELETE ON message_template_versions
  FOR EACH ROW EXECUTE FUNCTION forbid_mutation();

-- 약관 원문은 객체 저장소에 올리고 누가 올렸는지 남긴다
ALTER TABLE terms ADD COLUMN created_by uuid REFERENCES admin_users(id),
                  ADD COLUMN created_at timestamptz NOT NULL DEFAULT now();

-- 0025_retention_and_metrics.sql
-- 하루 1만 건 운영: 보존 기간 정리 작업(04-data-model §4)과 모니터링 지표가 큰 테이블을 훑지 않게
CREATE INDEX outbox_done_idx ON outbox (done_at) WHERE status = 'done';
CREATE INDEX idempotency_keys_expires_idx ON idempotency_keys (expires_at);
CREATE INDEX payment_webhook_events_received_idx ON payment_webhook_events (received_at);
CREATE INDEX supplier_webhook_events_received_idx ON supplier_webhook_events (received_at);
-- 시간순으로만 쌓이는 큰 테이블: 최근 1시간 지표용 (BRIN은 수 MB 안팎)
CREATE INDEX notifications_created_brin ON notifications USING brin (created_at);
CREATE INDEX orders_created_brin ON orders USING brin (created_at);
