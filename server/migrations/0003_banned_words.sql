-- 금칙어 (BR-30·78, F-203): 운영 어드민에서 등록한다. 메시지 카드, 상품 상세 블록, 발송 문구(제휴 상품명·사용처),
-- 바코드 이미지 템플릿의 고정 문구에 적용한다. 비교는 normalized(소문자, 공백·구분 기호 제거)끼리 "포함"으로 한다.
CREATE TABLE banned_words (
  id          uuid PRIMARY KEY,
  word        text NOT NULL CHECK (char_length(word) BETWEEN 1 AND 30),
  normalized  text NOT NULL UNIQUE CHECK (char_length(normalized) >= 2),
  note        text CHECK (char_length(note) <= 100),
  created_by  uuid NOT NULL REFERENCES admin_users(id),
  created_at  timestamptz NOT NULL DEFAULT now()
);
