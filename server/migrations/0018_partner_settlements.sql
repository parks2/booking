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
