-- 운영자 로그인 시도 (IP는 키 해시만). 잠금 판단: 계정+IP 5번, 계정 전체 20번, IP 전체 20번 (15분)
CREATE TABLE admin_login_attempts (
  id              bigserial PRIMARY KEY,
  admin_user_id   uuid REFERENCES admin_users(id),
  ip_hash         bytea,
  ok              boolean NOT NULL,
  created_at      timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX admin_login_attempts_admin_idx ON admin_login_attempts (admin_user_id, created_at DESC);
CREATE INDEX admin_login_attempts_ip_idx ON admin_login_attempts (ip_hash, created_at DESC) WHERE ip_hash IS NOT NULL;
