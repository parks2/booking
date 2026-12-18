-- 운영 설정 (어드민에서 바꾼다). 값은 키별 JSON, 바꾼 사람·시각을 남기고 변경 내역은 감사 로그(BR-54)에 둔다.
CREATE TABLE app_settings (
  key         text PRIMARY KEY CHECK (key ~ '^[a-z_.]+$'),
  value       jsonb NOT NULL,
  updated_by  uuid REFERENCES admin_users(id),
  updated_at  timestamptz NOT NULL DEFAULT now()
);
CREATE TRIGGER app_settings_updated BEFORE UPDATE ON app_settings FOR EACH ROW EXECUTE FUNCTION set_updated_at();

-- 만료 통지 (BR-50): 전체 켜기, 회차(30·7·1일 전), 대상(받는 분·구매자). 기본은 모두 켬
INSERT INTO app_settings (key, value) VALUES
  ('expiry_notice', '{"enabled": true, "recipient": true, "buyer": true, "rounds": {"d30": true, "d7": true, "d1": true}}');
