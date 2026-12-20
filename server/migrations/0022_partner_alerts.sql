-- 가맹점 알림 문자 (08-partner-admin BR-110·111·114·115)
-- 알림 번호는 등록할 때 그 번호로 받은 인증번호로 확인한다 (BR-115)
ALTER TABLE phone_verifications DROP CONSTRAINT phone_verifications_purpose_check;
ALTER TABLE phone_verifications ADD CONSTRAINT phone_verifications_purpose_check
  CHECK (purpose IN ('purchase','order_lookup','refund','member_phone','partner_contact'));

ALTER TABLE partner_contacts
  ADD COLUMN verification_id uuid REFERENCES phone_verifications(id), -- 확인 대기 중인 인증
  ADD COLUMN verified_at     timestamptz,                             -- NULL = 아직 확인 전 (문자 안 보냄)
  ADD COLUMN created_by      uuid REFERENCES merchant_users(id),
  ADD COLUMN updated_at      timestamptz NOT NULL DEFAULT now();
CREATE INDEX partner_contacts_merchant_idx ON partner_contacts (merchant_id) WHERE active AND verified_at IS NOT NULL;

-- 설정을 누가 언제 바꿨는지
ALTER TABLE partner_notify_settings
  ADD COLUMN updated_by uuid REFERENCES merchant_users(id),
  ADD COLUMN updated_at timestamptz NOT NULL DEFAULT now(),
  -- 방해 금지 시간은 이벤트마다 같은 값을 쓰지만 이벤트 행에 둔 설계를 따른다
  ADD CONSTRAINT partner_notify_settings_quiet_diff CHECK (quiet_from IS NULL OR quiet_from <> quiet_to);

-- 안내 한 건에 문자는 번호 수만큼 나간다. sms_notification_id 는 첫 번째 것, 나머지는 notifications.variables 의 partnerNoticeId 로 찾는다
-- 문자 전환 스케줄과 마감 임박 스케줄이 찾는 조건
CREATE INDEX partner_notices_escalate_idx ON partner_notices (created_at)
  WHERE via_popup AND NOT via_sms AND popup_acked_at IS NULL AND escalated_at IS NULL;
CREATE UNIQUE INDEX partner_notices_due_soon_uq ON partner_notices (booking_id) WHERE event = 'approval_due_soon';
CREATE INDEX partner_notices_admin_idx ON partner_notices (merchant_id, created_at) WHERE event = 'admin_notice';
-- 안내 한 건으로 나간 문자 찾기 (운영 어드민 안내 기록)
CREATE INDEX notifications_partner_notice_idx ON notifications ((variables->>'partnerNoticeId'));
