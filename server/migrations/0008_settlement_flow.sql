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
