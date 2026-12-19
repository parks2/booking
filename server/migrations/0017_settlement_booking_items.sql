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
