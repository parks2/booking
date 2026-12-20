-- 가맹점 예약 처리 (08-partner-admin BR-103·104·109): 체크인·노쇼 신고·운영자 확인, 투숙객 연락처 열람 기록
ALTER TABLE bookings
  ADD COLUMN checked_in_at       timestamptz,
  ADD COLUMN checked_in_by       uuid REFERENCES merchant_users(id),
  ADD COLUMN no_show_reported_at timestamptz,
  ADD COLUMN no_show_reported_by uuid REFERENCES merchant_users(id),
  ADD COLUMN no_show_decision    text CHECK (no_show_decision IN ('confirmed','rejected')),
  ADD COLUMN no_show_decided_at  timestamptz,
  ADD COLUMN no_show_decided_by  uuid REFERENCES admin_users(id),
  ADD CONSTRAINT bookings_checkin_pair CHECK ((checked_in_at IS NULL) = (checked_in_by IS NULL)),
  ADD CONSTRAINT bookings_no_show_report_pair CHECK ((no_show_reported_at IS NULL) = (no_show_reported_by IS NULL)),
  ADD CONSTRAINT bookings_no_show_decision CHECK (
    (no_show_decision IS NULL) = (no_show_decided_at IS NULL)
    AND (no_show_decision IS NULL) = (no_show_decided_by IS NULL)
    AND (no_show_decision IS NULL OR no_show_reported_at IS NOT NULL)),
  ADD CONSTRAINT bookings_checkin_or_no_show CHECK (checked_in_at IS NULL OR no_show_reported_at IS NULL);
-- 운영자 확인 대기 노쇼 신고
CREATE INDEX bookings_no_show_pending_idx ON bookings (no_show_reported_at)
  WHERE no_show_reported_at IS NOT NULL AND no_show_decision IS NULL;

-- 가맹점 직원이 바꾼 예약 상태도 이력에 남긴다
ALTER TABLE booking_events DROP CONSTRAINT booking_events_actor_type_check;
ALTER TABLE booking_events ADD CONSTRAINT booking_events_actor_type_check
  CHECK (actor_type IN ('system','buyer','supplier','admin','merchant'));

-- 투숙객 연락처 원문 열람 기록 (BR-109)
ALTER TABLE merchant_access_logs ADD COLUMN booking_id uuid REFERENCES bookings(id);
ALTER TABLE merchant_access_logs DROP CONSTRAINT merchant_access_logs_action_check;
ALTER TABLE merchant_access_logs ADD CONSTRAINT merchant_access_logs_action_check
  CHECK (action IN ('lookup','redeem','redeem_cancel','staff_pin_ok','staff_pin_fail','booking_phone_reveal'));
