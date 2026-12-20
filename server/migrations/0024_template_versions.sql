-- 운영 어드민에서 메시지 템플릿·약관을 등록한다 (운영 DB에는 개발 시드가 들어가지 않는다)
-- 템플릿을 바꿀 때마다 이전 문구와 법무 승인 기록을 남긴다 (추가만)
CREATE TABLE message_template_versions (
  id              bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
  code            text NOT NULL REFERENCES message_templates(code),
  version         int  NOT NULL,
  channel         text NOT NULL CHECK (channel IN ('alimtalk','sms','mms')),
  kakao_template_id text,
  body            text NOT NULL,
  fallback_body   text NOT NULL,
  active          boolean NOT NULL,
  legal_note      text NOT NULL CHECK (char_length(legal_note) BETWEEN 2 AND 200), -- 법무 승인 기록 (누가·언제·문서 번호)
  changed_by      uuid NOT NULL REFERENCES admin_users(id),
  created_at      timestamptz NOT NULL DEFAULT now(),
  UNIQUE (code, version)
);
CREATE TRIGGER message_template_versions_append_only BEFORE UPDATE OR DELETE ON message_template_versions
  FOR EACH ROW EXECUTE FUNCTION forbid_mutation();

-- 약관 원문은 객체 저장소에 올리고 누가 올렸는지 남긴다
ALTER TABLE terms ADD COLUMN created_by uuid REFERENCES admin_users(id),
                  ADD COLUMN created_at timestamptz NOT NULL DEFAULT now();
