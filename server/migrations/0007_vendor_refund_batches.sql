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
