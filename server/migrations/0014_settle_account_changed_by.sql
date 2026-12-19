-- 정산 계좌를 바꾼 운영자: 바꾼 사람은 24시간 동안 그 가맹점 정산을 확정하지 못한다 (계좌 바꿔치기 방지, 두 사람 확인)
ALTER TABLE merchants ADD COLUMN settle_changed_by uuid REFERENCES admin_users(id);
