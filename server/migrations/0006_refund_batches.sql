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
