-- 인증 문자 남용 방지: 요청 IP(키 해시, 원문 저장 안 함)별·전체 한도와 차단 기록
ALTER TABLE phone_verifications ADD COLUMN ip_hash bytea;
CREATE INDEX phone_verifications_ip_idx ON phone_verifications (ip_hash, created_at DESC) WHERE ip_hash IS NOT NULL;
CREATE INDEX phone_verifications_created_idx ON phone_verifications (created_at DESC);

CREATE TABLE otp_send_blocks (
  id          bigserial PRIMARY KEY,
  ip_hash     bytea,
  reason      text NOT NULL CHECK (reason IN ('ip_burst','ip_phones','ip_daily','global')),
  created_at  timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX otp_send_blocks_created_idx ON otp_send_blocks (created_at DESC);
