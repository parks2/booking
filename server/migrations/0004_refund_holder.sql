-- 만료 후 환불 (BR-42): 예금주 확인 결과와 화면용 가린 계좌, 승인 시각.
-- holder_check는 계좌 환불(bank_transfer)에만 쓴다. 계좌를 바꾸면 pending으로 돌아가고 holder_verified_at을 지운다.
ALTER TABLE refunds
  ADD COLUMN holder_check text CHECK (holder_check IN ('pending','verified','mismatch','not_found')),
  ADD COLUMN holder_checked_at timestamptz,
  ADD COLUMN account_masked text,                 -- 끝 4자리만. 지급 후에도 남긴다 (원문은 파기)
  ADD COLUMN approved_at timestamptz,
  ADD CONSTRAINT refunds_holder_check_method CHECK ((holder_check IS NULL) = (method = 'pg_cancel')),
  ADD CONSTRAINT refunds_holder_verified CHECK ((holder_check = 'verified') = (holder_verified_at IS NOT NULL) OR method = 'pg_cancel');
