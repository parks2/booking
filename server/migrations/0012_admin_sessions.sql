-- 운영자 세션: 토큰(sid)마다 한 행. 로그아웃·모든 기기 로그아웃·유휴 시간 초과를 서버에서 끊는다
CREATE TABLE admin_sessions (
  id              uuid PRIMARY KEY,
  admin_user_id   uuid NOT NULL REFERENCES admin_users(id),
  created_at      timestamptz NOT NULL DEFAULT now(),
  expires_at      timestamptz NOT NULL,
  last_seen_at    timestamptz NOT NULL DEFAULT now(),
  revoked_at      timestamptz,
  revoked_reason  text CHECK (revoked_reason IN ('logout','logout_all')),
  CHECK ((revoked_at IS NULL) = (revoked_reason IS NULL))
);
CREATE INDEX admin_sessions_admin_idx ON admin_sessions (admin_user_id) WHERE revoked_at IS NULL;
