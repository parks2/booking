-- 가맹점 어드민 로그인 (08-partner-admin, 05-api §3): 아이디 + 비밀번호. 운영자가 계정을 만들고 임시 비밀번호를 전달,
-- 첫 로그인에서 바꿔야 다른 화면을 쓸 수 있다. 정산은 대표(owner) 계정만 본다
ALTER TABLE merchant_users
  ADD COLUMN role text NOT NULL DEFAULT 'staff' CHECK (role IN ('owner','staff')),
  ADD COLUMN must_change_password boolean NOT NULL DEFAULT true,
  ADD COLUMN password_changed_at timestamptz,
  ADD COLUMN created_by uuid REFERENCES admin_users(id);
CREATE INDEX merchant_users_merchant_idx ON merchant_users (merchant_id);

-- 가맹점 세션: 토큰(sid)마다 한 행. 로그아웃·비밀번호 변경·계정 정지·유휴 시간 초과를 서버에서 끊는다
CREATE TABLE merchant_sessions (
  id               uuid PRIMARY KEY,
  merchant_user_id uuid NOT NULL REFERENCES merchant_users(id),
  created_at       timestamptz NOT NULL DEFAULT now(),
  expires_at       timestamptz NOT NULL,
  last_seen_at     timestamptz NOT NULL DEFAULT now(),
  revoked_at       timestamptz,
  revoked_reason   text CHECK (revoked_reason IN ('logout','logout_all','password_changed','password_reset','deactivated')),
  CHECK ((revoked_at IS NULL) = (revoked_reason IS NULL))
);
CREATE INDEX merchant_sessions_user_idx ON merchant_sessions (merchant_user_id) WHERE revoked_at IS NULL;

-- 가맹점 로그인 시도 (IP는 키 해시만). 잠금: 계정+IP 5번, 계정 전체 20번, IP 전체 20번 (15분) — 운영자와 같다
CREATE TABLE merchant_login_attempts (
  id               bigserial PRIMARY KEY,
  merchant_user_id uuid REFERENCES merchant_users(id),
  ip_hash          bytea,
  ok               boolean NOT NULL,
  created_at       timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX merchant_login_attempts_user_idx ON merchant_login_attempts (merchant_user_id, created_at DESC);
CREATE INDEX merchant_login_attempts_ip_idx ON merchant_login_attempts (ip_hash, created_at DESC) WHERE ip_hash IS NOT NULL;
