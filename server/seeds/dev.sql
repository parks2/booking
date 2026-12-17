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

-- mms_image 상품은 생성기 템플릿이 있어야 해서(BR-25b) 시드에는 넣지 않았다.

INSERT INTO curations (id, code, title, sort_order) VALUES
  ('01940000-0000-7000-8005-000000000001', 'weekend',   '이번 주말 떠나기 좋은 곳', 1),
  ('01940000-0000-7000-8005-000000000002', 'gift_best', '선물 많이 한 상품', 2)
ON CONFLICT (id) DO NOTHING;

INSERT INTO curation_items (curation_id, product_id, sort_order) VALUES
  ('01940000-0000-7000-8005-000000000001', '01940000-0000-7000-8004-000000000001', 1),
  ('01940000-0000-7000-8005-000000000001', '01940000-0000-7000-8004-000000000002', 2),
  ('01940000-0000-7000-8005-000000000002', '01940000-0000-7000-8004-000000000003', 1),
  ('01940000-0000-7000-8005-000000000002', '01940000-0000-7000-8004-000000000004', 2),
  ('01940000-0000-7000-8005-000000000002', '01940000-0000-7000-8004-000000000005', 3)
ON CONFLICT DO NOTHING;

COMMIT;
