-- 같은 인증 코드를 다시 쓰지 못하게 마지막으로 쓴 TOTP 시간 칸(30초 단위)을 남긴다
ALTER TABLE admin_users ADD COLUMN totp_last_step bigint;
