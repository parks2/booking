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
