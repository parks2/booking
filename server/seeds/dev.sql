-- 로컬 개발용 샘플 데이터. 실제 상품·업체가 아니다. 이미지는 `sample://` 키 → 클라이언트가 회색 슬롯으로 그린다.
-- 적용: psql "$DATABASE_URL" -f seeds/dev.sql  (여러 번 실행해도 같은 결과)
BEGIN;

INSERT INTO categories (id, code, name, sort_order) VALUES
  ('01940000-0000-7000-8000-000000000001', 'leisure', '레저·체험', 1),
  ('01940000-0000-7000-8000-000000000002', 'dining',  '맛집·카페', 2),
  ('01940000-0000-7000-8000-000000000003', 'culture', '공연·전시', 3)
ON CONFLICT (id) DO NOTHING;

INSERT INTO regions (id, code, name) VALUES
  ('01940000-0000-7000-8001-000000000001', 'gangwon', '강원'),
  ('01940000-0000-7000-8001-000000000002', 'jeju',    '제주'),
  ('01940000-0000-7000-8001-000000000003', 'seoul',   '서울')
ON CONFLICT (id) DO NOTHING;

INSERT INTO vendors (id, code, name) VALUES
  ('01940000-0000-7000-8002-000000000001', 'mock', '목 벤더 (개발용)')
ON CONFLICT (id) DO NOTHING;

INSERT INTO merchants (id, name, business_no, region_id, address, commission_bps) VALUES
  ('01940000-0000-7000-8003-000000000001', '속초 서핑 스쿨', '000-00-00001', '01940000-0000-7000-8001-000000000001', '강원 속초시 해오름로 1', 1000),
  ('01940000-0000-7000-8003-000000000002', '협재 카약 클럽', '000-00-00002', '01940000-0000-7000-8001-000000000002', '제주 제주시 한림읍 협재리 2', 1200)
ON CONFLICT (id) DO NOTHING;

WITH d AS (SELECT jsonb_build_object(
  'issuer', '여기선물(개발용)', 'validity', '구매일로부터 정해진 기간', 'conditions', '예약 후 방문',
  'places', '상세페이지 사용처 참고', 'refund', '7일 이내 전액 환불, 이후 잔액의 90%', 'contact', '1600-0000') AS j)
INSERT INTO products (id, source, vendor_id, vendor_goods_code, merchant_id, kind, category_id, region_id, brand, name,
                      summary, description, usage_guide, notices, refund_policy, list_price, sale_price, valid_days,
                      stock, status, image_url, disclosure, detail_reviewed_at, delivery_tested_at, max_per_order, delivery_mode)
SELECT v.id::uuid, v.source, v.vendor_id::uuid, v.goods, v.merchant_id::uuid, v.kind, v.cat::uuid, v.region::uuid, v.brand, v.name,
       v.summary, v.descr, '쿠폰 페이지를 직원에게 보여주세요.', '예약이 필요한 상품이에요.', '7일 이내 전액 환불',
       v.list_price, v.sale_price, v.valid_days, v.stock, 'on_sale', v.img, d.j, now(), now(), 10, v.mode
FROM d, (VALUES
  ('01940000-0000-7000-8004-000000000001','direct',NULL,NULL,'01940000-0000-7000-8003-000000000001','voucher','01940000-0000-7000-8000-000000000001','01940000-0000-7000-8001-000000000001',
   '속초 서핑 스쿨','서핑 입문 강습 2시간 (장비 포함)','초보도 2시간이면 일어서요','강사 1명당 최대 4명, 슈트·보드 포함', 60000, 45000, 90, 200,'sample://surf','link'),
  ('01940000-0000-7000-8004-000000000002','direct',NULL,NULL,'01940000-0000-7000-8003-000000000002','voucher','01940000-0000-7000-8000-000000000001','01940000-0000-7000-8001-000000000002',
   '협재 카약 클럽','투명 카약 1시간 (2인)','에메랄드 바다 위에서 1시간','구명조끼 포함, 우천 시 일정 변경', 50000, 39000, 90, 120,'sample://kayak','link'),
  ('01940000-0000-7000-8004-000000000003','vendor','01940000-0000-7000-8002-000000000001','MOCK-CAFE-01',NULL,'exchange','01940000-0000-7000-8000-000000000002',NULL,
   '동네 로스터리','아메리카노 2잔 + 디저트','두 사람 오후 한 잔','전국 매장 사용', 16000, 14500, 90, NULL,'sample://cafe','link'),
  ('01940000-0000-7000-8004-000000000004','vendor','01940000-0000-7000-8002-000000000001','MOCK-DINE-01',NULL,'exchange','01940000-0000-7000-8000-000000000002','01940000-0000-7000-8001-000000000003',
   '한옥 다이닝','2인 코스 식사권','기념일 저녁 한 끼','서울 종로점 전용, 예약 필수', 120000, 99000, 90, NULL,'sample://dining','text_code'),
  ('01940000-0000-7000-8004-000000000005','vendor','01940000-0000-7000-8002-000000000001','MOCK-SHOW-01',NULL,'exchange','01940000-0000-7000-8000-000000000003','01940000-0000-7000-8001-000000000003',
   '시립 미술관','기획전 관람권 1매','이번 시즌 기획전','현장 매표소에서 교환', 15000, 15000, 90, NULL,'sample://museum','link')
) AS v(id, source, vendor_id, goods, merchant_id, kind, cat, region, brand, name, summary, descr, list_price, sale_price, valid_days, stock, img, mode)
ON CONFLICT (id) DO NOTHING;

-- 벤더 매입가 (BR-93: 발행 때 원장 vendor_cost, 취소 때 vendor_recovery)
UPDATE products SET cost_price = v.cost
FROM (VALUES ('01940000-0000-7000-8004-000000000003', 13000),
             ('01940000-0000-7000-8004-000000000004', 89000),
             ('01940000-0000-7000-8004-000000000005', 13500)) AS v(id, cost)
WHERE products.id = v.id::uuid AND products.cost_price IS NULL;

-- 바코드 이미지 생성기 템플릿 (F-812). 레이아웃 = `cargo run -p mms_render --example preset_json -- image_top`
-- 운영자 uuid 는 개발용 고정값 (admin_users 시드 없음)
INSERT INTO mms_image_templates (id, name, status, draft_layout, published_version, created_by) VALUES
  ('01940000-0000-7000-800a-000000000001', '기본 · 이미지 위', 'published', '{"background":"#FFFFFF","elements":[{"h":400,"type":"product_image","w":640,"x":0,"y":0},{"color":"#5C5852","h":36,"minSize":18,"size":24,"type":"text","value":"{brand}","w":560,"x":40,"y":420},{"bold":true,"h":52,"minSize":24,"size":34,"type":"text","value":"{display_name}","w":560,"x":40,"y":458},{"h":190,"type":"barcode","w":560,"x":40,"y":526},{"h":56,"size":40,"type":"coupon_code","w":560,"x":40,"y":724},{"align":"center","h":36,"minSize":18,"size":24,"type":"text","value":"유효기간 ~{valid_until}","w":560,"x":40,"y":786},{"align":"center","color":"#5C5852","h":34,"minSize":16,"size":22,"type":"text","value":"{usage_place}","w":560,"x":40,"y":824},{"align":"center","color":"#5C5852","h":34,"minSize":16,"size":22,"type":"text","value":"매장 직원에게 이 화면을 보여 주세요","w":560,"x":40,"y":866},{"color":"#0E7C66","h":40,"type":"rect","w":640,"x":0,"y":920},{"h":32,"type":"logo","w":300,"x":40,"y":924}]}', 1, '01940000-0000-7000-80ff-000000000001')
ON CONFLICT (id) DO NOTHING;
INSERT INTO mms_image_template_versions (template_id, version, preset, canvas_w, canvas_h, barcode_format, layout, preview_checked_by, published_by) VALUES
  ('01940000-0000-7000-800a-000000000001', 1, 'image_top', 640, 960, 'code128', '{"background":"#FFFFFF","elements":[{"h":400,"type":"product_image","w":640,"x":0,"y":0},{"color":"#5C5852","h":36,"minSize":18,"size":24,"type":"text","value":"{brand}","w":560,"x":40,"y":420},{"bold":true,"h":52,"minSize":24,"size":34,"type":"text","value":"{display_name}","w":560,"x":40,"y":458},{"h":190,"type":"barcode","w":560,"x":40,"y":526},{"h":56,"size":40,"type":"coupon_code","w":560,"x":40,"y":724},{"align":"center","h":36,"minSize":18,"size":24,"type":"text","value":"유효기간 ~{valid_until}","w":560,"x":40,"y":786},{"align":"center","color":"#5C5852","h":34,"minSize":16,"size":22,"type":"text","value":"{usage_place}","w":560,"x":40,"y":824},{"align":"center","color":"#5C5852","h":34,"minSize":16,"size":22,"type":"text","value":"매장 직원에게 이 화면을 보여 주세요","w":560,"x":40,"y":866},{"color":"#0E7C66","h":40,"type":"rect","w":640,"x":0,"y":920},{"h":32,"type":"logo","w":300,"x":40,"y":924}]}',
   '01940000-0000-7000-80ff-000000000001', '01940000-0000-7000-80ff-000000000001')
ON CONFLICT DO NOTHING;

-- 바코드 MMS 상품 (D8 mms_image): 생성기 템플릿이 있어야 한다 (BR-25b)
INSERT INTO products (id, source, vendor_id, vendor_goods_code, kind, category_id, region_id, brand, name, summary, description,
                      usage_guide, notices, refund_policy, list_price, sale_price, valid_days, status, image_url, disclosure,
                      detail_reviewed_at, delivery_tested_at, max_per_order, delivery_mode, mms_template_id, mms_display_name, mms_usage_place)
SELECT '01940000-0000-7000-8004-000000000006', 'vendor', '01940000-0000-7000-8002-000000000001', 'MOCK-BAKERY-01', 'exchange',
       '01940000-0000-7000-8000-000000000002', NULL, '골목 베이커리', '식빵 1개 + 라떼 1잔', '아침 빵 한 봉지', '전국 매장 사용',
       '바코드 문자를 매장 직원에게 보여주세요.', '일부 매장 제외', '7일 이내 전액 환불', 9500, 8900, 90, 'on_sale', 'sample://bakery',
       p.disclosure, now(), now(), 10, 'mms_image', '01940000-0000-7000-800a-000000000001', '골목 베이커리 식빵+라떼', '전국 골목 베이커리 매장'
FROM products p WHERE p.id = '01940000-0000-7000-8004-000000000003'
ON CONFLICT (id) DO NOTHING;

INSERT INTO curations (id, code, title, sort_order) VALUES
  ('01940000-0000-7000-8005-000000000001', 'weekend',   '이번 주말 떠나기 좋은 곳', 1),
  ('01940000-0000-7000-8005-000000000002', 'gift_best', '선물 많이 한 상품', 2)
ON CONFLICT (id) DO NOTHING;

INSERT INTO curation_items (curation_id, product_id, sort_order) VALUES
  ('01940000-0000-7000-8005-000000000001', '01940000-0000-7000-8004-000000000001', 1),
  ('01940000-0000-7000-8005-000000000001', '01940000-0000-7000-8004-000000000002', 2),
  ('01940000-0000-7000-8005-000000000002', '01940000-0000-7000-8004-000000000003', 1),
  ('01940000-0000-7000-8005-000000000002', '01940000-0000-7000-8004-000000000004', 2),
  ('01940000-0000-7000-8005-000000000002', '01940000-0000-7000-8004-000000000005', 3),
  ('01940000-0000-7000-8005-000000000002', '01940000-0000-7000-8004-000000000006', 4)
ON CONFLICT DO NOTHING;

-- 약관 (개발용 원문 주소·해시). 운영 약관은 법률 검토 후 어드민에서 등록한다
INSERT INTO terms (id, kind, version, required, body_url, body_sha256, effective_at) VALUES
  ('01940000-0000-7000-8006-000000000001', 'service', 'dev-1', true,  '/terms/service-dev-1',  'dev', '2026-01-01'),
  ('01940000-0000-7000-8006-000000000002', 'privacy', 'dev-1', true,  '/terms/privacy-dev-1',  'dev', '2026-01-01'),
  ('01940000-0000-7000-8006-000000000003', 'refund',  'dev-1', true,  '/terms/refund-dev-1',   'dev', '2026-01-01'),
  ('01940000-0000-7000-8006-000000000004', 'marketing', 'dev-1', false, '/terms/marketing-dev-1', 'dev', '2026-01-01'),
  ('01940000-0000-7000-8006-000000000005', 'travel_terms', 'dev-1', true, '/terms/travel-dev-1', 'dev', '2026-01-01'),
  ('01940000-0000-7000-8006-000000000006', 'privacy_third_party', 'dev-1', true, '/terms/privacy-third-party-dev-1', 'dev', '2026-01-01'),
  ('01940000-0000-7000-8006-000000000007', 'privacy_recipient_refund', 'dev-1', true, '/terms/privacy-refund-account-dev-1', 'dev', '2026-01-01')
ON CONFLICT (id) DO NOTHING;

-- 예약 공급사 (07-booking.md). mock_stay·mock_car는 integrations의 mock 어댑터, direct_sokcho는 직접 계약 숙소 (08-partner-admin.md)
INSERT INTO merchants (id, name, business_no, region_id, address, commission_bps) VALUES
  ('01940000-0000-7000-8003-000000000003', '속초 파도소리 스테이', '000-00-00003', '01940000-0000-7000-8001-000000000001', '강원 속초시 영랑해안길 3', 1000)
ON CONFLICT (id) DO NOTHING;
INSERT INTO suppliers (id, code, name, kind, mode, merchant_id, supports_hold, instant_confirm) VALUES
  ('01940000-0000-7000-8007-000000000001', 'mock_stay',    '목 숙소 공급사 (개발용)',   'stay', 'api',    NULL, false, true),
  ('01940000-0000-7000-8007-000000000002', 'mock_car',     '목 렌터카 공급사 (개발용)', 'car',  'api',    NULL, false, false),
  ('01940000-0000-7000-8007-000000000003', 'direct_sokcho', '속초 파도소리 스테이',     'stay', 'direct', '01940000-0000-7000-8003-000000000003', false, true)
ON CONFLICT (id) DO NOTHING;
INSERT INTO room_types (id, supplier_id, name, base_guests, max_guests, check_in_time, check_out_time, cancel_policy, confirm_mode, approval_minutes) VALUES
  ('01940000-0000-7000-8008-000000000001', '01940000-0000-7000-8007-000000000003', '오션 디럭스 더블', 2, 2, '15:00', '11:00',
   '[{"until_days_before":3,"refund_bps":10000},{"until_days_before":1,"refund_bps":5000}]', 'instant', NULL),
  ('01940000-0000-7000-8008-000000000002', '01940000-0000-7000-8007-000000000003', '독채 펜션', 2, 4, '16:00', '11:00',
   '[{"until_days_before":5,"refund_bps":10000},{"until_days_before":2,"refund_bps":3000}]', 'approval', 30)
ON CONFLICT (id) DO NOTHING;
-- 오늘부터 180일 요금·재고 (객실 3개)
INSERT INTO room_rates (room_type_id, stay_date, price, allotment, updated_by_type)
SELECT rt.id, d::date, CASE WHEN rt.name = '독채 펜션' THEN 180000 ELSE 98000 END
                       + CASE WHEN extract(isodow FROM d) IN (5, 6) THEN 30000 ELSE 0 END,
       3, 'admin'
FROM room_types rt CROSS JOIN generate_series(current_date, current_date + 180, interval '1 day') d
WHERE rt.supplier_id = '01940000-0000-7000-8007-000000000003'
ON CONFLICT DO NOTHING;

-- 메시지 템플릿 (개발용 문구, 법률 검토 전). 변수는 발송 시점에 조립: {service} {sender} {card} {product} {short_name}
-- {code} {code_fmt} {until} {until_full} {place} {link} {order_no} {count} {amount} · 예약: {booking_no} {item} {option} {period}
INSERT INTO message_templates (code, version, channel, kakao_template_id, body, fallback_body, approved_by_legal_at) VALUES
  ('M-01-link', 1, 'alimtalk', 'DEV_M01_LINK',
   E'{sender}님이 선물을 보냈어요.\n{card}\n\n{product}\n쿠폰번호 {code_fmt}\n유효기간 ~{until_full}\n\n아래 [쿠폰 보기]를 눌러 매장에서 보여 주세요.',
   E'[{service}] {sender}님의 선물\n{product}\n쿠폰번호 {code_fmt}\n유효기간 ~{until_full}\n쿠폰 보기 {link}', now()),
  ('M-01-text', 1, 'sms', NULL,
   E'[{service}] {sender}님이 선물을 보냈어요.\n{card}\n\n{product}\n쿠폰번호 {code_fmt}\n유효기간 ~{until_full}\n사용처 {place}',
   '[{service}] {short_name} {code} ~{until}', now()),
  ('M-01-mms', 1, 'mms', NULL,
   E'[{service}] {sender}님이 선물을 보냈어요.\n{card}\n쿠폰번호 {code_fmt}\n유효기간 ~{until_full}',
   '[{service}] {short_name} {code} ~{until}', now()),
  ('M-02-link', 1, 'alimtalk', 'DEV_M02_LINK',
   E'구매하신 쿠폰이 도착했어요.\n\n{product}\n쿠폰번호 {code_fmt}\n유효기간 ~{until_full}',
   E'[{service}] 쿠폰 도착\n{product}\n쿠폰번호 {code_fmt}\n유효기간 ~{until_full}\n쿠폰 보기 {link}', now()),
  ('M-02-text', 1, 'sms', NULL,
   E'[{service}] 구매하신 쿠폰이 도착했어요.\n\n{product}\n쿠폰번호 {code_fmt}\n유효기간 ~{until_full}\n사용처 {place}',
   '[{service}] {short_name} {code} ~{until}', now()),
  ('M-02-mms', 1, 'mms', NULL,
   E'[{service}] 구매하신 쿠폰이 도착했어요.\n쿠폰번호 {code_fmt}\n유효기간 ~{until_full}',
   '[{service}] {short_name} {code} ~{until}', now()),
  ('M-03', 1, 'sms', NULL,
   E'[{service}] {product} 선물을 {count}명에게 보냈어요.\n주문번호 {order_no}', '', now()),
  ('M-08', 1, 'sms', NULL,
   E'[{service}] {product} {amount} 환불이 완료됐어요. 카드사에 따라 영업일 3~5일 걸려요.\n주문번호 {order_no}', '', now()),
  ('M-08-merchant', 1, 'sms', NULL,
   E'[{service}] 죄송해요. {product} 사용처 사정으로 쿠폰을 쓸 수 없게 되어 {amount} 전액 환불했어요. 카드사에 따라 영업일 3~5일 걸려요.\n주문번호 {order_no}', '', now()),
  ('M-11-merchant', 1, 'sms', NULL,
   E'[{service}] 받으신 선물 {product}은 사용처 사정으로 쓸 수 없게 되어, 보내신 분께 전액 환불했어요. 불편을 드려 죄송해요.', '', now()),
  ('M-08-bank', 1, 'sms', NULL,
   E'[{service}] {product} 환불금 {amount}을 {bank} 계좌({account})로 보냈어요.\n주문번호 {order_no}', '', now()),
  ('M-08-account', 1, 'sms', NULL,
   E'[{service}] 환불 계좌의 예금주를 확인하지 못했어요. 아래 주소에서 계좌를 다시 입력해 주세요.\n{link}', '', now()),
  ('M-04', 1, 'sms', NULL,
   E'[{service}] {product} 쿠폰 유효기간이 {d_day}이에요(~{until_full}).\n쿠폰 보기·연장·환불 안내 {link}\n만료 후에는 결제 금액의 90~95%를 환불받을 수 있어요.', '', now()),
  ('M-05', 1, 'sms', NULL,
   E'[{service}] {product} 쿠폰 유효기간이 {d_day}이에요(~{until_full}).\n쿠폰 보기·연장·환불 안내 {link}\n만료 후에는 결제 금액의 90~95%를 환불받을 수 있어요.', '', now()),
  ('M-06', 1, 'sms', NULL,
   E'[{service}] {product} 쿠폰 유효기간이 {d_day}이에요(~{until_full}). 잊지 말고 사용해 주세요.\n쿠폰 보기 {link}', '', now()),
  ('M-04-b', 1, 'sms', NULL,
   E'[{service}] 선물하신 {product} 중 {unused}장이 아직 사용되지 않았어요. 유효기간 ~{until_full}\n주문번호 {order_no}', '', now()),
  ('M-05-b', 1, 'sms', NULL,
   E'[{service}] 선물하신 {product} 중 {unused}장이 아직 사용되지 않았어요. 유효기간 ~{until_full}\n주문번호 {order_no}', '', now()),
  ('M-06-b', 1, 'sms', NULL,
   E'[{service}] 선물하신 {product} 중 {unused}장의 유효기간이 내일까지예요(~{until_full}).\n주문번호 {order_no}', '', now()),
  ('M-08-reject', 1, 'sms', NULL,
   E'[{service}] {product} 환불 신청을 처리하지 못했어요.\n사유: {reason}\n주문번호 {order_no}', '', now()),
  ('M-12', 1, 'sms', NULL,
   E'[{service}] 예약이 확정됐어요.\n{item} {option}\n{period}\n예약번호 {booking_no}', '', now()),
  ('M-13', 1, 'sms', NULL,
   E'[{service}] 죄송해요. {item} 예약이 확정되지 않아 {amount} 전액 환불했어요. 카드사에 따라 영업일 3~5일 걸려요.\n예약번호 {booking_no}', '', now()),
  ('M-14', 1, 'sms', NULL,
   E'[{service}] {item} 예약 취소가 완료됐어요. 환불 {amount}\n예약번호 {booking_no}', '', now()),
  ('M-16', 1, 'sms', NULL,
   E'[{service}] 숙소 사정으로 {item} 예약({period})이 취소됐어요. 결제 금액은 전액 환불해 드려요. 비슷한 숙소를 찾아 드릴게요.\n예약번호 {booking_no}', '', now()),
  -- 가맹점 안내 (08-partner-admin BR-111·112): 안내 제목·본문을 발송 때 읽는다. 투숙객 연락처 없음, 이름은 가림
  ('M-17', 1, 'sms', NULL,
   E'[{service} 파트너] {title}\n{text}', '', now()),
  ('M-18', 1, 'sms', NULL,
   E'[{service} 파트너] {title}\n{text}', '', now()),
  ('M-19', 1, 'sms', NULL,
   E'[{service} 파트너] {title}\n{text}', '', now()),
  ('M-20', 1, 'sms', NULL,
   E'[{service} 파트너] {title}\n{text}', '', now()),
  ('M-21', 1, 'sms', NULL,
   E'[{service} 파트너] {title}\n{text}', '', now()),
  ('M-22', 1, 'sms', NULL,
   E'[{service} 파트너] {title}\n{text}', '', now())
ON CONFLICT (code) DO NOTHING;

COMMIT;
