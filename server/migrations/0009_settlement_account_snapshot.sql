-- 정산 확정 때 지급 계좌 전체(암호문)·예금주를 남긴다.
-- 이체 목록은 이 스냅샷으로 만든다: 확정 뒤 가맹점 계좌를 바꿔도 확정한 계좌로만 이체 목록이 나온다
ALTER TABLE merchant_settlements
  ADD COLUMN account_enc bytea,
  ADD COLUMN account_holder text;
UPDATE merchant_settlements s SET account_enc = m.settle_bank_enc, account_holder = m.settle_holder
  FROM merchants m WHERE m.id = s.merchant_id AND s.status <> 'draft' AND s.account_enc IS NULL;
ALTER TABLE merchant_settlements
  ADD CONSTRAINT merchant_settlements_account_snapshot CHECK (status = 'draft' OR (account_enc IS NOT NULL AND account_holder IS NOT NULL));
