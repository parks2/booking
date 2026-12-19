-- 상품에 붙기 전 올린 추가·상세 이미지 (저장하지 않고 떠나면 남는 파일 정리)
-- 올릴 때 기록하고, 24시간 지나도 상품(고객 화면·초안) 어디에도 없으면 워커가 파일과 기록을 지운다.
CREATE TABLE product_uploads (
  key        text PRIMARY KEY,
  product_id uuid NOT NULL REFERENCES products(id),
  created_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX product_uploads_created_idx ON product_uploads (created_at);
