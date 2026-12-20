-- 대표가 직원 계정을 관리한다 (08-partner-admin BR-107): 누가 만들었는지와 한 일 기록
ALTER TABLE merchant_users ADD COLUMN created_by_member uuid REFERENCES merchant_users(id);

CREATE TABLE merchant_account_events (
  id              bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
  merchant_id     uuid NOT NULL REFERENCES merchants(id),
  actor_user_id   uuid NOT NULL REFERENCES merchant_users(id),
  target_user_id  uuid NOT NULL REFERENCES merchant_users(id),
  action          text NOT NULL CHECK (action IN ('create','reset_password','activate','deactivate')),
  created_at      timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX merchant_account_events_merchant_idx ON merchant_account_events (merchant_id, created_at);
CREATE TRIGGER merchant_account_events_append_only BEFORE UPDATE OR DELETE ON merchant_account_events
  FOR EACH ROW EXECUTE FUNCTION forbid_mutation();

-- 안내 팝업 실시간 전달 (BR-113): 안내를 넣으면 같은 트랜잭션에서 가맹점 채널로 알린다
CREATE FUNCTION partner_notice_notify() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
  IF NEW.via_popup THEN
    PERFORM pg_notify('partner_notice', NEW.merchant_id::text);
  END IF;
  RETURN NEW;
END $$;
CREATE TRIGGER partner_notices_notify AFTER INSERT OR UPDATE OF popup_acked_at ON partner_notices
  FOR EACH ROW EXECUTE FUNCTION partner_notice_notify();
