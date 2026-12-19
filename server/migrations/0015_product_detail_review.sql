-- 판매 중 상품 상세 다시 검수 (BR-76·77)
-- 판매 중 상품의 추가 이미지·상세 블록을 고치면 초안(detail_draft)에 두고, 고친 사람이 아닌 운영자가 미리보기로 확인해야 고객 화면에 반영한다.
-- 판매 전·중지 상품은 바로 반영하되 검수 표시(detail_reviewed_at)를 지운다 → 다시 확인해야 판매 시작 조건을 채운다.
ALTER TABLE products
  ADD COLUMN detail_edited_by   uuid REFERENCES admin_users(id),   -- 고객 화면 상세를 마지막으로 바꾼 사람 (판매 전 상품)
  ADD COLUMN detail_reviewed_by uuid REFERENCES admin_users(id),
  ADD COLUMN detail_draft       jsonb CHECK (detail_draft IS NULL OR (
                                  jsonb_typeof(detail_draft->'gallery') = 'array'
                                  AND jsonb_array_length(detail_draft->'gallery') <= 10
                                  AND jsonb_typeof(detail_draft->'blocks') = 'array')),
  ADD COLUMN detail_draft_by    uuid REFERENCES admin_users(id),
  ADD COLUMN detail_draft_at    timestamptz,
  ADD COLUMN detail_rejected_reason text CHECK (char_length(detail_rejected_reason) <= 200),
  ADD COLUMN detail_rejected_by uuid REFERENCES admin_users(id),
  ADD CHECK ((detail_draft IS NULL) = (detail_draft_at IS NULL)),
  ADD CHECK (detail_draft IS NOT NULL OR detail_rejected_reason IS NULL);

CREATE INDEX products_detail_draft_idx ON products (detail_draft_at) WHERE detail_draft IS NOT NULL;
