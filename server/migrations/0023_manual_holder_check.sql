-- 예금주 확인 수동 모드 (ACCOUNT_VERIFY_PROVIDER=manual): 조회 업체 계약 전에는 운영자가 직접 확인하고 누가 했는지 남긴다
ALTER TABLE refunds
  ADD COLUMN holder_checked_by uuid REFERENCES admin_users(id),  -- NULL = 조회 업체 결과
  ADD COLUMN holder_check_memo text CHECK (char_length(holder_check_memo) <= 200);
ALTER TABLE merchants
  ADD COLUMN settle_holder_check text CHECK (settle_holder_check IN ('api','manual'));  -- 정산 계좌 예금주를 어떻게 확인했나
