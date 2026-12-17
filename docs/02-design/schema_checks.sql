-- =====================================================================
-- schema.sql 제약 검증 스크립트 — 빈 DB 에 schema.sql 적용 후 실행
--   psql -d <db> -f schema.sql && psql -d <db> -f schema_checks.sql
-- 각 시나리오는 PASS/FAIL 을 출력한다. 개발 단계에서 sqlx 테스트로 옮긴다.
-- =====================================================================
\set ON_ERROR_STOP 1
SET client_min_messages = warning;

CREATE TEMP TABLE check_results (no int, name text, result text);

-- 기대: 오류 발생
CREATE OR REPLACE FUNCTION pg_temp.expect_fail(p_no int, p_name text, p_sql text) RETURNS void AS $$
BEGIN
  BEGIN
    EXECUTE p_sql;
    SET CONSTRAINTS ALL IMMEDIATE;
    INSERT INTO check_results VALUES (p_no, p_name, 'FAIL (통과되면 안 됨)');
  EXCEPTION WHEN OTHERS THEN
    INSERT INTO check_results VALUES (p_no, p_name, 'PASS — ' || left(regexp_replace(SQLERRM, '^new row for relation ', ''), 70));
  END;
  SET CONSTRAINTS ALL DEFERRED;
END $$ LANGUAGE plpgsql;

-- 기대: 성공
CREATE OR REPLACE FUNCTION pg_temp.expect_ok(p_no int, p_name text, p_sql text) RETURNS void AS $$
BEGIN
  EXECUTE p_sql;
  SET CONSTRAINTS ALL IMMEDIATE;
  SET CONSTRAINTS ALL DEFERRED;
  INSERT INTO check_results VALUES (p_no, p_name, 'PASS');
EXCEPTION WHEN OTHERS THEN
  INSERT INTO check_results VALUES (p_no, p_name, 'FAIL: ' || SQLERRM);
END $$ LANGUAGE plpgsql;

-- ---------- 기준 데이터 ----------
INSERT INTO categories VALUES ('00000000-0000-0000-0000-0000000000c1','leisure','레저',0);
INSERT INTO regions VALUES ('00000000-0000-0000-0000-0000000000b1','sokcho','속초',null);
INSERT INTO merchants (id,name,business_no,region_id,address,commission_bps)
  VALUES ('00000000-0000-0000-0000-0000000000a1','속초서핑','123-45-67890','00000000-0000-0000-0000-0000000000b1','속초시',1000);
INSERT INTO admin_users (id,email,password_hash,totp_secret_enc,role) VALUES
  ('00000000-0000-0000-0000-0000000000d1','fin1@x.kr','h','\x00','finance'),
  ('00000000-0000-0000-0000-0000000000d2','fin2@x.kr','h','\x00','finance');
INSERT INTO products (id,source,merchant_id,kind,category_id,brand,name,list_price,sale_price,valid_days,stock)
  VALUES ('00000000-0000-0000-0000-0000000000b2','direct','00000000-0000-0000-0000-0000000000a1','voucher',
          '00000000-0000-0000-0000-0000000000c1','속초서핑','강습',150000,120000,365,10);
INSERT INTO orders (id,order_no,channel,buyer_name,buyer_phone_enc,buyer_phone_hash,buyer_phone_masked,purpose,subtotal,total,status,payment_due_at)
  VALUES ('00000000-0000-0000-0000-0000000000b3','O1','b2c','홍길동','\x00','\x01','010-****-1234','gift',240000,240000,'paid',now());
INSERT INTO order_items (id,order_id,product_id,unit_price,quantity,product_name,valid_days) VALUES ('00000000-0000-0000-0000-0000000000b4','00000000-0000-0000-0000-0000000000b3','00000000-0000-0000-0000-0000000000b2',120000,2,'강습',365);
INSERT INTO order_recipients (id,order_id,name,phone_enc,phone_hash,phone_masked) VALUES
  ('00000000-0000-0000-0000-0000000000e1','00000000-0000-0000-0000-0000000000b3','엄마','\x00','\x02','010-****-5678'),
  ('00000000-0000-0000-0000-0000000000e2','00000000-0000-0000-0000-0000000000b3','아빠','\x00','\x03','010-****-9999');
INSERT INTO coupons (id,order_item_id,recipient_id,product_id,source,issuer_key,paid_amount,code_enc,code_hash,status,valid_until) VALUES
  ('00000000-0000-0000-0000-0000000000f1','00000000-0000-0000-0000-0000000000b4','00000000-0000-0000-0000-0000000000e1','00000000-0000-0000-0000-0000000000b2','direct','direct',120000,'\x00','\xaa','active','2027-12-31'),
  ('00000000-0000-0000-0000-0000000000f2','00000000-0000-0000-0000-0000000000b4','00000000-0000-0000-0000-0000000000e2','00000000-0000-0000-0000-0000000000b2','direct','direct',120000,'\x00','\xbb','active','2027-12-31');

-- ---------- 시나리오 ----------
SELECT pg_temp.expect_fail(1, '직접 계약 상품을 교환권(금액권)으로 등록',
 $q$INSERT INTO products (id,source,merchant_id,kind,category_id,brand,name,list_price,sale_price,valid_days)
    VALUES (gen_random_uuid(),'direct','00000000-0000-0000-0000-0000000000a1','exchange','00000000-0000-0000-0000-0000000000c1','b','n',1,1,365)$q$);

SELECT pg_temp.expect_fail(2, '유효기간 90일 미만 상품',
 $q$INSERT INTO products (id,source,merchant_id,kind,category_id,brand,name,list_price,sale_price,valid_days)
    VALUES (gen_random_uuid(),'direct','00000000-0000-0000-0000-0000000000a1','voucher','00000000-0000-0000-0000-0000000000c1','b','n',1,1,30)$q$);

SELECT pg_temp.expect_fail(3, '주문 총액 ≠ 소계 - 할인',
 $q$INSERT INTO orders (id,order_no,channel,buyer_phone_hash,buyer_phone_masked,purpose,subtotal,total,status,payment_due_at)
    VALUES (gen_random_uuid(),'O9','b2c','\x01','m','self',1000,900,'pending_payment',now())$q$);

SELECT pg_temp.expect_fail(4, 'B2B 후불 고객 등록 (1차는 선결제만, R-08)',
 $q$INSERT INTO b2b_clients (id,name,business_no,contact_name,contact_email,payment_terms,contract_signed_at)
    VALUES (gen_random_uuid(),'c','111','n','a@b.c','postpay',now())$q$);

SELECT pg_temp.expect_fail(5, '쿠폰 금액 합계가 주문 총액 초과 (BR-08)',
 $q$INSERT INTO order_recipients (id,order_id,phone_hash,phone_masked) VALUES ('00000000-0000-0000-0000-0000000000e3','00000000-0000-0000-0000-0000000000b3','\x04','m');
    INSERT INTO coupons (id,order_item_id,recipient_id,product_id,source,issuer_key,paid_amount,status,valid_until)
    VALUES (gen_random_uuid(),'00000000-0000-0000-0000-0000000000b4','00000000-0000-0000-0000-0000000000e3','00000000-0000-0000-0000-0000000000b2','direct','direct',1,'issuing','2027-12-31')$q$);

SELECT pg_temp.expect_ok(6, '서로 다른 발행자의 같은 쿠폰번호 허용 (R-14)',
 $q$UPDATE coupons SET issuer_key='vendor:giftishow', code_hash='\xaa' WHERE id='00000000-0000-0000-0000-0000000000f2'$q$);
SELECT pg_temp.expect_fail(7, '같은 발행자의 쿠폰번호 중복',
 $q$UPDATE coupons SET issuer_key='direct' WHERE id='00000000-0000-0000-0000-0000000000f2'$q$);

SELECT pg_temp.expect_fail(8, '활성 쿠폰인데 쿠폰번호 없음',
 $q$UPDATE coupons SET code_hash=NULL WHERE id='00000000-0000-0000-0000-0000000000f1'$q$);

SELECT pg_temp.expect_fail(9, '재발송 6회째 (BR-29)',
 $q$UPDATE coupons SET resend_count=6 WHERE id='00000000-0000-0000-0000-0000000000f1'$q$);

SELECT pg_temp.expect_ok(10, '계좌 환불 신청 (만료 후 90%)',
 $q$INSERT INTO refunds (id,coupon_id,order_id,kind,method,requester_type,base_amount,refund_rate_bps,refund_amount,vendor_cancel,status,bank_code,account_enc,account_holder)
    VALUES ('00000000-0000-0000-0000-00000000aa01','00000000-0000-0000-0000-0000000000f1','00000000-0000-0000-0000-0000000000b3','after_expiry','bank_transfer','recipient',120000,9500,114000,'not_required','requested','004','\x00','엄마')$q$);

SELECT pg_temp.expect_fail(11, '같은 쿠폰에 진행 중인 환불 2건',
 $q$INSERT INTO refunds (id,coupon_id,order_id,kind,method,requester_type,base_amount,refund_rate_bps,refund_amount,vendor_cancel,status,bank_code,account_enc,account_holder)
    VALUES (gen_random_uuid(),'00000000-0000-0000-0000-0000000000f1','00000000-0000-0000-0000-0000000000b3','after_expiry','bank_transfer','buyer',120000,9500,114000,'not_required','requested','004','\x00','홍')$q$);

SELECT pg_temp.expect_fail(12, '예금주 확인 없이 계좌 환불 완료 (R-21)',
 $q$UPDATE refunds SET status='completed', approved_by='00000000-0000-0000-0000-0000000000d1', paid_by='00000000-0000-0000-0000-0000000000d2'
    WHERE id='00000000-0000-0000-0000-00000000aa01'$q$);

SELECT pg_temp.expect_fail(13, '10만원 이상 환불을 같은 사람이 승인·지급 (R-21)',
 $q$UPDATE refunds SET status='completed', holder_verified_at=now(), approved_by='00000000-0000-0000-0000-0000000000d1', paid_by='00000000-0000-0000-0000-0000000000d1'
    WHERE id='00000000-0000-0000-0000-00000000aa01'$q$);

SELECT pg_temp.expect_ok(14, '지급 완료 후 계좌번호 파기 (R-05)',
 $q$UPDATE refunds SET status='completed', holder_verified_at=now(), approved_by='00000000-0000-0000-0000-0000000000d1',
    paid_by='00000000-0000-0000-0000-0000000000d2', account_enc=NULL, account_purged_at=now()
    WHERE id='00000000-0000-0000-0000-00000000aa01'$q$);

SELECT pg_temp.expect_fail(15, 'PG 취소 환불에 멱등키 없음',
 $q$INSERT INTO refunds (id,coupon_id,order_id,kind,method,requester_type,base_amount,refund_rate_bps,refund_amount,vendor_cancel,status)
    VALUES (gen_random_uuid(),'00000000-0000-0000-0000-0000000000f2','00000000-0000-0000-0000-0000000000b3','withdrawal_7d','pg_cancel','buyer',120000,10000,120000,'pending','requested')$q$);

SELECT pg_temp.expect_ok(16, '구매자 번호 파기 (R-05)',
 $q$UPDATE orders SET buyer_phone_enc=NULL, buyer_name=NULL, buyer_pii_purged_at=now() WHERE id='00000000-0000-0000-0000-0000000000b3'$q$);

SELECT pg_temp.expect_fail(17, '탈퇴 회원인데 개인정보 남음 (R-19 익명화)',
 $q$INSERT INTO users (id,kakao_id,name,status) VALUES (gen_random_uuid(),'k1','이름','withdrawn')$q$);

SELECT pg_temp.expect_fail(18, '쿠폰 이력 수정 (append-only, R-23)',
 $q$INSERT INTO coupon_events (coupon_id,to_status,actor_type) VALUES ('00000000-0000-0000-0000-0000000000f1','active','system');
    UPDATE coupon_events SET to_status='used'$q$);

SELECT pg_temp.expect_fail(19, '금전 원장 삭제 (append-only)',
 $q$INSERT INTO ledger_entries (coupon_id,order_id,entry_type,amount) VALUES ('00000000-0000-0000-0000-0000000000f1','00000000-0000-0000-0000-0000000000b3','sale',120000);
    DELETE FROM ledger_entries$q$);

SELECT pg_temp.expect_fail(20, '수신자 만료 통지 같은 회차 2번 (R-11)',
 $q$INSERT INTO expiry_notices (id,audience,coupon_id,phone_hash,valid_until,seq,status) VALUES
    (gen_random_uuid(),'recipient','00000000-0000-0000-0000-0000000000f1','\x02','2027-12-31',1,'pending'),
    (gen_random_uuid(),'recipient','00000000-0000-0000-0000-0000000000f1','\x02','2027-12-31',1,'pending')$q$);

SELECT pg_temp.expect_ok(21, '연장 후 새 만료일 기준 통지 회차 허용',
 $q$INSERT INTO expiry_notices (id,audience,coupon_id,phone_hash,valid_until,seq,status) VALUES
    (gen_random_uuid(),'recipient','00000000-0000-0000-0000-0000000000f1','\x02','2027-12-31',1,'sent'),
    (gen_random_uuid(),'recipient','00000000-0000-0000-0000-0000000000f1','\x02','2028-03-31',1,'pending')$q$);

SELECT pg_temp.expect_ok(22, '같은 멱등키라도 요청 주체가 다르면 별개 (R-12)',
 $q$INSERT INTO idempotency_keys (scope,principal,key,request_hash,expires_at) VALUES
    ('orders.create','phone:aa','k-1','\x01',now()+interval '1 day'),
    ('orders.create','phone:bb','k-1','\x02',now()+interval '1 day')$q$);

SELECT pg_temp.expect_fail(23, '같은 가맹점 정산 기간 중복',
 $q$INSERT INTO merchant_settlements VALUES (gen_random_uuid(),'00000000-0000-0000-0000-0000000000a1','2027-01-01','2027-01-31',1,1000,100,900,'draft',null,now());
    INSERT INTO merchant_settlements VALUES (gen_random_uuid(),'00000000-0000-0000-0000-0000000000a1','2027-01-20','2027-02-19',1,1000,100,900,'draft',null,now())$q$);

SELECT pg_temp.expect_fail(24, '연장 대기 중인 건이 2개',
 $q$INSERT INTO coupon_extensions (id,coupon_id,requested_by,old_valid_until,new_valid_until,status) VALUES
    (gen_random_uuid(),'00000000-0000-0000-0000-0000000000f2','recipient','2027-12-31','2028-03-31','pending_vendor'),
    (gen_random_uuid(),'00000000-0000-0000-0000-0000000000f2','buyer','2027-12-31','2028-03-31','pending_vendor')$q$);

SELECT pg_temp.expect_fail(25, '쿠폰 페이지에 제휴 카드 노출 기록 (R-25, 자문 전 금지)',
 $q$INSERT INTO affiliate_clicks (partner,placement) VALUES ('agoda','coupon_page')$q$);


-- ---------- 예약 (D6, 07-booking.md) ----------
INSERT INTO suppliers (id,code,name,kind,mode) VALUES ('00000000-0000-0000-0000-000000000051','onda','ONDA','stay','api'),('00000000-0000-0000-0000-00000000005a','jejucar','제주렌터카','car','api');
INSERT INTO booking_quotes (id,supplier_id,kind,offer_ref,item_name,option_name,start_at,end_at,guests,amount,cancel_policy,free_cancel_until,expires_at)
  VALUES ('00000000-0000-0000-0000-000000000052','00000000-0000-0000-0000-000000000051','stay','r-1','속초 바다뷰 호텔','오션뷰 더블','2026-12-20 15:00+09','2026-12-21 11:00+09',2,128000,
          '[{"until":"2026-12-19T23:59:59+09:00","refund_bps":10000},{"until":null,"refund_bps":0}]','2026-12-19 23:59+09',now()+interval '15 min');
INSERT INTO orders (id,order_no,channel,buyer_name,buyer_phone_enc,buyer_phone_hash,buyer_phone_masked,purpose,subtotal,total,status,payment_due_at)
  VALUES ('00000000-0000-0000-0000-000000000053','O2','b2c','김민지','\x00','\x05','010-****-2222','self',128000,128000,'paid',now());
INSERT INTO order_items (id,order_id,item_type,unit_price,quantity,product_name) VALUES ('00000000-0000-0000-0000-000000000054','00000000-0000-0000-0000-000000000053','stay',128000,1,'속초 바다뷰 호텔');
INSERT INTO bookings (id,booking_no,order_id,order_item_id,supplier_id,quote_id,kind,status,item_name,option_name,start_at,end_at,guests,amount,cancel_policy,
                      free_cancel_until,guest_name,guest_phone_enc,guest_phone_hash,guest_phone_masked)
  SELECT '00000000-0000-0000-0000-000000000055','B1','00000000-0000-0000-0000-000000000053','00000000-0000-0000-0000-000000000054','00000000-0000-0000-0000-000000000051',id,kind,'booking',item_name,option_name,start_at,end_at,guests,amount,cancel_policy,free_cancel_until,
         '김민지','\x00','\x05','010-****-2222' FROM booking_quotes WHERE id='00000000-0000-0000-0000-000000000052';

SELECT pg_temp.expect_fail(26, '쿠폰 품목인데 상품 없음 (예약 품목과 구분)',
 $q$INSERT INTO order_items (id,order_id,item_type,unit_price,quantity,product_name) VALUES (gen_random_uuid(),'00000000-0000-0000-0000-000000000053','coupon',1,1,'x')$q$);

SELECT pg_temp.expect_fail(27, '체크아웃이 체크인보다 빠른 견적',
 $q$INSERT INTO booking_quotes (id,supplier_id,kind,offer_ref,item_name,option_name,start_at,end_at,guests,amount,cancel_policy,expires_at)
    VALUES (gen_random_uuid(),'00000000-0000-0000-0000-000000000051','stay','r','h','o','2026-12-21','2026-12-20',2,1,'[]',now()+interval '15 min')$q$);

SELECT pg_temp.expect_fail(28, '공급사 예약번호 없이 확정 (BR-83)',
 $q$UPDATE bookings SET status='confirmed' WHERE id='00000000-0000-0000-0000-000000000055'$q$);
SELECT pg_temp.expect_ok(29, '공급사 예약번호와 함께 확정',
 $q$UPDATE bookings SET status='confirmed', supplier_ref='ONDA-777', confirmed_at=now() WHERE id='00000000-0000-0000-0000-000000000055'$q$);

SELECT pg_temp.expect_fail(30, '예약 금액 합계가 주문 총액 초과 (BR-89)',
 $q$UPDATE bookings SET amount=200000 WHERE id='00000000-0000-0000-0000-000000000055'$q$);

SELECT pg_temp.expect_fail(31, '선물하기 주문에 예약 담기 (BR-88)',
 $q$INSERT INTO order_items (id,order_id,item_type,unit_price,quantity,product_name) VALUES ('00000000-0000-0000-0000-000000000056','00000000-0000-0000-0000-0000000000b3','stay',0,1,'h');
    INSERT INTO bookings (id,booking_no,order_id,order_item_id,supplier_id,quote_id,kind,status,item_name,option_name,start_at,end_at,guests,amount,cancel_policy,guest_name,guest_phone_enc,guest_phone_hash,guest_phone_masked)
    VALUES (gen_random_uuid(),'B2','00000000-0000-0000-0000-0000000000b3','00000000-0000-0000-0000-000000000056','00000000-0000-0000-0000-000000000051','00000000-0000-0000-0000-000000000052','stay','pending_payment','h','o','2026-12-20','2026-12-21',2,0,'[]','n','\x00','\x06','m')$q$);

SELECT pg_temp.expect_fail(32, '환불 대상에 쿠폰과 예약을 함께 지정',
 $q$INSERT INTO refunds (id,coupon_id,booking_id,order_id,kind,method,requester_type,base_amount,refund_rate_bps,refund_amount,vendor_cancel,status,pg_idempotency_key)
    VALUES (gen_random_uuid(),'00000000-0000-0000-0000-0000000000f2','00000000-0000-0000-0000-000000000055','00000000-0000-0000-0000-000000000053','booking_cancel','pg_cancel','buyer',128000,10000,128000,'pending','requested','k-x')$q$);

SELECT pg_temp.expect_fail(33, '같은 예약에 진행 중인 취소 2건 (BR-86)',
 $q$INSERT INTO refunds (id,booking_id,order_id,kind,method,requester_type,base_amount,refund_rate_bps,refund_amount,vendor_cancel,status,pg_idempotency_key) VALUES
    (gen_random_uuid(),'00000000-0000-0000-0000-000000000055','00000000-0000-0000-0000-000000000053','booking_cancel','pg_cancel','buyer',128000,10000,128000,'pending','requested','k-1'),
    (gen_random_uuid(),'00000000-0000-0000-0000-000000000055','00000000-0000-0000-0000-000000000053','booking_cancel','pg_cancel','buyer',128000,10000,128000,'pending','requested','k-2')$q$);

SELECT pg_temp.expect_fail(34, '예약 환불을 계좌 이체로 처리',
 $q$INSERT INTO refunds (id,booking_id,order_id,kind,method,requester_type,base_amount,refund_rate_bps,refund_amount,vendor_cancel,status,bank_code,account_enc,account_holder)
    VALUES (gen_random_uuid(),'00000000-0000-0000-0000-000000000055','00000000-0000-0000-0000-000000000053','booking_cancel','bank_transfer','buyer',128000,10000,128000,'pending','requested','004','\x00','김')$q$);

SELECT pg_temp.expect_fail(35, '렌터카 예약에 운전자 생년 없음 (BR-91)',
 $q$INSERT INTO order_items (id,order_id,item_type,unit_price,quantity,product_name) VALUES ('00000000-0000-0000-0000-000000000057','00000000-0000-0000-0000-000000000053','car',0,1,'car');
    INSERT INTO bookings (id,booking_no,order_id,order_item_id,supplier_id,quote_id,kind,status,item_name,option_name,start_at,end_at,guests,amount,cancel_policy,guest_name,guest_phone_enc,guest_phone_hash,guest_phone_masked)
    VALUES (gen_random_uuid(),'B3','00000000-0000-0000-0000-000000000053','00000000-0000-0000-0000-000000000057','00000000-0000-0000-0000-00000000005a','00000000-0000-0000-0000-000000000052','car','pending_payment','c','o','2026-12-20','2026-12-21',1,0,'[]','n','\x00','\x05','m')$q$);

SELECT pg_temp.expect_fail(36, '1단계에 항공을 API(직접 발권) 공급사로 등록 (BR-95)',
 $q$INSERT INTO suppliers (id,code,name,kind,mode) VALUES (gen_random_uuid(),'duffel','Duffel','flight','api')$q$);
SELECT pg_temp.expect_ok(37, '항공 검색 제휴 연결 기록',
 $q$INSERT INTO affiliate_clicks (partner,placement) VALUES ('flight_partner','flight_search')$q$);

SELECT pg_temp.expect_fail(38, '예약 이력 수정 (append-only)',
 $q$INSERT INTO booking_events (booking_id,to_status,actor_type) VALUES ('00000000-0000-0000-0000-000000000055','confirmed','supplier');
    UPDATE booking_events SET to_status='cancelled'$q$);

SELECT pg_temp.expect_ok(39, '이용 완료 후 투숙객 연락처 파기 (BR-94)',
 $q$UPDATE bookings SET status='completed', guest_name=NULL, guest_phone_enc=NULL, guest_pii_purged_at=now() WHERE id='00000000-0000-0000-0000-000000000055'$q$);

-- ---------- v1.3 쿠폰 발송 방식 (D8, BR-25) · 바코드 이미지 생성기 (F-812) ----------
INSERT INTO vendors (id,code,name) VALUES ('00000000-0000-0000-0000-000000000061','giftishow','기프티쇼');
INSERT INTO mms_image_templates (id,name,status,published_version,created_by)
  VALUES ('00000000-0000-0000-0000-000000000063','기본 · 상품 이미지 위','published',1,'00000000-0000-0000-0000-0000000000d1');
INSERT INTO mms_image_template_versions (template_id,version,preset,canvas_w,canvas_h,layout,preview_checked_by,published_by)
  VALUES ('00000000-0000-0000-0000-000000000063',1,'image_top',640,960,
          '{"elements":[{"type":"product_image"},{"type":"text","source":"display_name"},{"type":"barcode"},{"type":"coupon_code"},{"type":"text","source":"valid_until"}]}',
          '00000000-0000-0000-0000-0000000000d1','00000000-0000-0000-0000-0000000000d1');

SELECT pg_temp.expect_fail(40, '직접 계약 이용권을 MMS 이미지 방식으로 설정 (BR-25c)',
 $q$UPDATE products SET delivery_mode='mms_image', mms_template_id='00000000-0000-0000-0000-000000000063' WHERE id='00000000-0000-0000-0000-0000000000b2'$q$);
SELECT pg_temp.expect_fail(41, 'MMS 방식인데 생성기 템플릿 없음 (BR-25b)',
 $q$INSERT INTO products (id,source,vendor_id,vendor_goods_code,kind,category_id,brand,name,list_price,sale_price,valid_days,delivery_mode)
    VALUES (gen_random_uuid(),'vendor','00000000-0000-0000-0000-000000000061','G1','exchange','00000000-0000-0000-0000-0000000000c1','카페','아메리카노',4500,4500,90,'mms_image')$q$);
SELECT pg_temp.expect_ok(42, '벤더 상품을 MMS 이미지 방식 + 제휴 상품명으로 설정',
 $q$INSERT INTO products (id,source,vendor_id,vendor_goods_code,kind,category_id,brand,name,list_price,sale_price,valid_days,delivery_mode,mms_template_id,mms_display_name,mms_usage_place)
    VALUES ('00000000-0000-0000-0000-000000000062','vendor','00000000-0000-0000-0000-000000000061','G2','exchange','00000000-0000-0000-0000-0000000000c1','카페','라떼',5000,5000,90,'mms_image','00000000-0000-0000-0000-000000000063','OO카페 카페라떼 Tall','전국 OO카페 매장 (일부 특수매장 제외)')$q$);
SELECT pg_temp.expect_fail(43, '직접 계약 쿠폰을 MMS 방식으로 발급 (BR-25c)',
 $q$UPDATE coupons SET delivery_mode='mms_image' WHERE id='00000000-0000-0000-0000-0000000000f1'$q$);
SELECT pg_temp.expect_ok(44, 'MMS 템플릿 등록 (본문 MMS, 대체 SMS)',
 $q$INSERT INTO message_templates (code,version,channel,body,fallback_body,approved_by_legal_at)
    VALUES ('coupon_gift_mms',1,'mms','#{sender}님이 보낸 선물 쿠폰번호 #{code}','[여기선물] #{item} #{code}',now())$q$);
SELECT pg_temp.expect_fail(45, '알 수 없는 발송 방식',
 $q$UPDATE products SET delivery_mode='kakao_image' WHERE id='00000000-0000-0000-0000-000000000062'$q$);
SELECT pg_temp.expect_fail(46, '바코드 없는 이미지 템플릿 게시 (BR-25g)',
 $q$INSERT INTO mms_image_template_versions (template_id,version,preset,canvas_w,canvas_h,layout,preview_checked_by,published_by)
    VALUES ('00000000-0000-0000-0000-000000000063',2,'image_top',640,960,'{"elements":[{"type":"product_image"},{"type":"coupon_code"}]}','00000000-0000-0000-0000-0000000000d1','00000000-0000-0000-0000-0000000000d1')$q$);
SELECT pg_temp.expect_fail(47, '쿠폰번호 숫자 없는 이미지 템플릿 게시 (BR-25g)',
 $q$INSERT INTO mms_image_template_versions (template_id,version,preset,canvas_w,canvas_h,layout,preview_checked_by,published_by)
    VALUES ('00000000-0000-0000-0000-000000000063',2,'brand_color',640,960,'{"elements":[{"type":"barcode"}]}','00000000-0000-0000-0000-0000000000d1','00000000-0000-0000-0000-0000000000d1')$q$);
SELECT pg_temp.expect_fail(48, '게시된 템플릿 버전 수정 (append-only)',
 $q$UPDATE mms_image_template_versions SET canvas_h=1200 WHERE template_id='00000000-0000-0000-0000-000000000063'$q$);
SELECT pg_temp.expect_fail(49, '제휴 상품명 40자 초과',
 $q$UPDATE products SET mms_display_name=repeat('가',41) WHERE id='00000000-0000-0000-0000-000000000062'$q$);
SELECT pg_temp.expect_ok(50, '템플릿 새 버전 게시 (QR 형식)',
 $q$INSERT INTO mms_image_template_versions (template_id,version,preset,canvas_w,canvas_h,barcode_format,layout,preview_checked_by,published_by)
    VALUES ('00000000-0000-0000-0000-000000000063',2,'image_full',640,960,'qr','{"elements":[{"type":"barcode"},{"type":"coupon_code"},{"type":"text","source":"fixed","value":"매장 직원에게 보여 주세요"}]}','00000000-0000-0000-0000-0000000000d1','00000000-0000-0000-0000-0000000000d1');
    UPDATE mms_image_templates SET published_version=2 WHERE id='00000000-0000-0000-0000-000000000063'$q$);

-- ---------- v1.3 상품 등록·상세페이지 (F-813) · 문자 쿠폰번호 방식 ----------
SELECT pg_temp.expect_ok(51, '벤더 상품을 문자 쿠폰번호 방식으로 (템플릿 불필요)',
 $q$INSERT INTO products (id,source,vendor_id,vendor_goods_code,kind,category_id,brand,name,list_price,sale_price,valid_days,delivery_mode)
    VALUES ('00000000-0000-0000-0000-000000000064','vendor','00000000-0000-0000-0000-000000000061','G3','exchange','00000000-0000-0000-0000-0000000000c1','베이커리','케이크',30000,28000,90,'text_code')$q$);
SELECT pg_temp.expect_fail(52, '직접 계약 이용권을 문자 쿠폰번호 방식으로 (BR-25c)',
 $q$UPDATE products SET delivery_mode='text_code' WHERE id='00000000-0000-0000-0000-0000000000b2'$q$);
SELECT pg_temp.expect_fail(53, '상품정보 고시·상세 확인 없이 판매 시작 (BR-76)',
 $q$UPDATE products SET status='on_sale', image_url='img/c.jpg' WHERE id='00000000-0000-0000-0000-000000000064'$q$);
SELECT pg_temp.expect_fail(54, '발송 테스트 없이 판매 시작 (BR-76)',
 $q$UPDATE products SET status='on_sale', image_url='img/c.jpg', disclosure='{"issuer":"OO"}', detail_reviewed_at=now() WHERE id='00000000-0000-0000-0000-000000000064'$q$);
SELECT pg_temp.expect_ok(55, '조건을 모두 갖춘 뒤 판매 시작',
 $q$UPDATE products SET status='on_sale', image_url='img/c.jpg', disclosure='{"issuer":"OO"}', detail_reviewed_at=now(), delivery_tested_at=now() WHERE id='00000000-0000-0000-0000-000000000064'$q$);
SELECT pg_temp.expect_fail(56, '판매 종료일이 시작일보다 빠름',
 $q$UPDATE products SET sale_starts_at='2027-01-10', sale_ends_at='2027-01-01' WHERE id='00000000-0000-0000-0000-000000000064'$q$);
SELECT pg_temp.expect_fail(57, '추가 이미지 11장',
 $q$UPDATE products SET gallery=(SELECT jsonb_agg(i) FROM generate_series(1,11) i) WHERE id='00000000-0000-0000-0000-000000000064'$q$);

-- ---------- v1.3 가맹점 어드민 · 직접 계약 숙소 · 가맹점 알림 (08-partner-admin.md) ----------
SELECT pg_temp.expect_fail(58, '직접 계약 공급사인데 가맹점 없음',
 $q$INSERT INTO suppliers (id,code,name,kind,mode) VALUES (gen_random_uuid(),'direct_x','X','stay','direct')$q$);
SELECT pg_temp.expect_ok(59, '직접 계약 숙소 공급사 + 승인형 객실 + 요금',
 $q$INSERT INTO suppliers (id,code,name,kind,mode,merchant_id) VALUES ('00000000-0000-0000-0000-000000000071','direct_sokcho','속초 바다민박','stay','direct','00000000-0000-0000-0000-0000000000a1');
    INSERT INTO room_types (id,supplier_id,name,base_guests,max_guests,check_in_time,check_out_time,cancel_policy,confirm_mode,approval_minutes)
    VALUES ('00000000-0000-0000-0000-000000000072','00000000-0000-0000-0000-000000000071','오션 2인실',2,3,'15:00','11:00','[]','approval',30);
    INSERT INTO room_rates (room_type_id,stay_date,price,allotment,updated_by_type) VALUES ('00000000-0000-0000-0000-000000000072','2026-12-24',90000,2,'admin')$q$);
SELECT pg_temp.expect_fail(60, '직접 계약으로 렌터카 등록 (BR-101)',
 $q$INSERT INTO suppliers (id,code,name,kind,mode,merchant_id) VALUES (gen_random_uuid(),'direct_car','X','car','direct','00000000-0000-0000-0000-0000000000a1')$q$);
SELECT pg_temp.expect_fail(61, '객실 초과 판매 (BR-102)',
 $q$UPDATE room_rates SET sold=3 WHERE room_type_id='00000000-0000-0000-0000-000000000072'$q$);
SELECT pg_temp.expect_fail(62, '승인형인데 응답 시간 없음',
 $q$INSERT INTO room_types (id,supplier_id,name,base_guests,max_guests,check_in_time,check_out_time,cancel_policy,confirm_mode)
    VALUES (gen_random_uuid(),'00000000-0000-0000-0000-000000000071','A',2,2,'15:00','11:00','[]','approval')$q$);
SELECT pg_temp.expect_fail(63, '승인 대기 예약에 응답 마감 없음 (BR-103)',
 $q$UPDATE bookings SET status='awaiting_approval', approval_due_at=NULL WHERE id='00000000-0000-0000-0000-000000000055'$q$);
SELECT pg_temp.expect_fail(64, '안내 채널을 하나도 안 고름 (BR-110)',
 $q$INSERT INTO partner_notify_settings (merchant_id,event,popup,sms) VALUES ('00000000-0000-0000-0000-0000000000a1','booking_cancelled',false,false)$q$);
SELECT pg_temp.expect_ok(65, '새 예약: 팝업, 5분 미확인 시 문자로',
 $q$INSERT INTO partner_notify_settings (merchant_id,event,popup,sms,escalate_after_min) VALUES ('00000000-0000-0000-0000-0000000000a1','booking_new_approval',true,false,5)$q$);
SELECT pg_temp.expect_fail(66, '팝업으로 안 보낸 안내를 팝업 확인 처리',
 $q$INSERT INTO partner_notices (id,merchant_id,event,title,body,via_popup,via_sms,popup_acked_at,acked_by)
    VALUES (gen_random_uuid(),'00000000-0000-0000-0000-0000000000a1','booking_cancelled','t','b',false,true,now(),NULL)$q$);
SELECT pg_temp.expect_fail(67, '운영자 수동 안내인데 보낸 운영자 없음',
 $q$INSERT INTO partner_notices (id,merchant_id,event,title,body,via_popup,via_sms) VALUES (gen_random_uuid(),'00000000-0000-0000-0000-0000000000a1','admin_notice','t','b',true,false)$q$);
SELECT pg_temp.expect_ok(68, '상담원 대리 예약 주문',
 $q$INSERT INTO orders (id,order_no,channel,assisted_by,buyer_name,buyer_phone_enc,buyer_phone_hash,buyer_phone_masked,purpose,subtotal,total,status,payment_due_at)
    VALUES (gen_random_uuid(),'O9','assisted','00000000-0000-0000-0000-0000000000d1','김','\x00','\x09','010-****-0000','self',90000,90000,'pending_payment',now()+interval '15 min')$q$);

-- ---------- 결과 ----------
SELECT no AS "#", name AS "시나리오", result AS "결과" FROM check_results ORDER BY no;
SELECT count(*) FILTER (WHERE result LIKE 'PASS%') AS pass, count(*) FILTER (WHERE result NOT LIKE 'PASS%') AS fail FROM check_results;
