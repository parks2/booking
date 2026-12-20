-- 하루 1만 건 운영: 보존 기간 정리 작업(04-data-model §4)과 모니터링 지표가 큰 테이블을 훑지 않게
CREATE INDEX outbox_done_idx ON outbox (done_at) WHERE status = 'done';
CREATE INDEX idempotency_keys_expires_idx ON idempotency_keys (expires_at);
CREATE INDEX payment_webhook_events_received_idx ON payment_webhook_events (received_at);
CREATE INDEX supplier_webhook_events_received_idx ON supplier_webhook_events (received_at);
-- 시간순으로만 쌓이는 큰 테이블: 최근 1시간 지표용 (BRIN은 수 MB 안팎)
CREATE INDEX notifications_created_brin ON notifications USING brin (created_at);
CREATE INDEX orders_created_brin ON orders USING brin (created_at);
