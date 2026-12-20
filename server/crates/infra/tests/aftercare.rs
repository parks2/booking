//! 쿠폰 발급 후: 도달 동기화(R-22), 7일 청약철회(BR-40), 연장(BR-41), 쿠폰 페이지(R-02), 만료(BR-51)
use domain::order::Purpose;
use infra::crypto::Crypto;
use infra::process::auth::{self, Purpose as OtpPurpose};
use infra::process::orders::{self, CouponItemInput, CreateOrder};
use infra::process::{
    bank_refunds, coupon_page, coupons, jobs, notifications, payments, refunds, ProcessError,
    Settings,
};
use infra::Ctx;
use integrations::messaging::{Body, LookupResult, MockMessenger};
use integrations::voucher::MockVendor;
use integrations::Integrations;
use sqlx::PgPool;
use std::sync::Arc;
use uuid::Uuid;

const SEED: &str = include_str!("../../../seeds/dev.sql");
const SURF: &str = "01940000-0000-7000-8004-000000000001"; // 직접 발행 45,000원
const CAFE: &str = "01940000-0000-7000-8004-000000000003"; // 벤더 14,500원
const TERMS: [&str; 3] = [
    "01940000-0000-7000-8006-000000000001",
    "01940000-0000-7000-8006-000000000002",
    "01940000-0000-7000-8006-000000000003",
];
const BUYER: &str = "010-1111-2222";

struct T {
    ctx: Ctx,
    sms: Arc<MockMessenger>,
    vendor: Arc<MockVendor>,
    hash: Vec<u8>,
}

fn text(b: &Body) -> String {
    match b {
        Body::Sms { text }
        | Body::Lms { text, .. }
        | Body::Mms { text, .. }
        | Body::Alimtalk { text, .. } => text.clone(),
    }
}

async fn setup(pool: PgPool) -> T {
    setup_with(pool, false).await
}

/// `manual`: 예금주 조회 업체 없이(수동 모드) 시작
async fn setup_with(pool: PgPool, manual: bool) -> T {
    sqlx::raw_sql(SEED).execute(&pool).await.unwrap();
    let sms = Arc::new(MockMessenger::new());
    let vendor = Arc::new(MockVendor::new());
    let mut b = Integrations::builder()
        .messenger(sms.clone())
        .vendor("mock", vendor.clone());
    if manual {
        b = b.accounts(Arc::new(integrations::bank::ManualAccountVerifier));
    }
    let ext = b.build();
    let ctx = Ctx::new(pool, Crypto::for_tests(), ext, Settings::default());
    let p = domain::phone::Phone::parse(BUYER).unwrap();
    let sent = auth::send_otp(&ctx, &p, OtpPurpose::Purchase)
        .await
        .unwrap();
    let code: String = text(&sms.last_to(p.as_str()).unwrap().body)
        .chars()
        .filter(|c| c.is_ascii_digit())
        .collect();
    let hash = auth::verify_otp(&ctx, sent.verification_id, &code)
        .await
        .unwrap()
        .phone_hash;
    T {
        ctx,
        sms,
        vendor,
        hash,
    }
}

/// 나에게 구매 → 결제 → 발급·발송까지. (주문번호, 쿠폰 ID)
async fn buy(t: &T, product: &str) -> (String, Uuid) {
    let o = orders::create_order(
        &t.ctx,
        &t.hash,
        CreateOrder {
            purpose: Purpose::SelfUse,
            coupon: Some(CouponItemInput {
                product_id: Uuid::parse_str(product).unwrap(),
                quantity: 1,
            }),
            bookings: vec![],
            recipients: vec![],
            message_card: None,
            buyer_name: "김민지".into(),
            buyer_phone: BUYER.into(),
            agreed_term_ids: TERMS.iter().map(|s| Uuid::parse_str(s).unwrap()).collect(),
        },
    )
    .await
    .unwrap();
    payments::confirm(
        &t.ctx,
        &t.hash,
        &format!("pk_{}", o.order_no),
        &o.order_no,
        o.total,
    )
    .await
    .unwrap();
    jobs::drain(&t.ctx).await.unwrap();
    let (id,): (Uuid,) = sqlx::query_as(
        "SELECT c.id FROM coupons c JOIN order_items oi ON oi.id = c.order_item_id JOIN orders o ON o.id = oi.order_id WHERE o.order_no = $1",
    )
    .bind(&o.order_no)
    .fetch_one(&t.ctx.pool)
    .await
    .unwrap();
    (o.order_no, id)
}

async fn coupon_status(t: &T, id: Uuid) -> String {
    let (s,): (String,) = sqlx::query_as("SELECT status FROM coupons WHERE id = $1")
        .bind(id)
        .fetch_one(&t.ctx.pool)
        .await
        .unwrap();
    s
}

/// 접수 1분 뒤부터 조회하므로 시각을 당긴다
async fn age_notifications(t: &T) {
    sqlx::query("UPDATE notifications SET accepted_at = now() - interval '2 minutes' WHERE status = 'accepted'")
        .execute(&t.ctx.pool)
        .await
        .unwrap();
}

fn code(e: ProcessError) -> &'static str {
    match e {
        ProcessError::Rule(_, c, _) => c,
        ProcessError::LinkGone(reason, _) => reason,
        other => panic!("업무 오류가 아님: {other}"),
    }
}

#[sqlx::test(migrator = "infra::db::MIGRATOR")]
async fn r22_delivery_sync_sets_withdrawal_base(pool: PgPool) {
    let t = setup(pool).await;
    let (_, id) = buy(&t, CAFE).await;
    t.sms.deliver_all();
    assert_eq!(
        notifications::sync_unresolved(&t.ctx).await.unwrap(),
        0,
        "접수 1분 안에는 조회하지 않는다"
    );
    age_notifications(&t).await;
    assert!(notifications::sync_unresolved(&t.ctx).await.unwrap() >= 1);
    let (delivered,): (Option<chrono::DateTime<chrono::Utc>>,) =
        sqlx::query_as("SELECT delivered_at FROM coupons WHERE id = $1")
            .bind(id)
            .fetch_one(&t.ctx.pool)
            .await
            .unwrap();
    assert!(delivered.is_some());

    // 실패 결과도 반영
    let (_, id2) = buy(&t, CAFE).await;
    t.sms.set_result_for(
        "01011112222",
        LookupResult::Failed {
            code: "3059".into(),
        },
    );
    age_notifications(&t).await;
    notifications::sync_unresolved(&t.ctx).await.unwrap();
    let (st, fc): (String, Option<String>) =
        sqlx::query_as("SELECT status, fail_code FROM notifications WHERE coupon_id = $1")
            .bind(id2)
            .fetch_one(&t.ctx.pool)
            .await
            .unwrap();
    assert_eq!((st.as_str(), fc.as_deref()), ("failed", Some("3059")));
}

#[sqlx::test(migrator = "infra::db::MIGRATOR")]
async fn br40_vendor_coupon_withdrawal_cancels_vendor_then_pg(pool: PgPool) {
    let t = setup(pool).await;
    let (order_no, id) = buy(&t, CAFE).await;
    // 다른 사람·다른 주문번호로는 404
    assert_eq!(
        code(
            refunds::withdraw(&t.ctx, &order_no, id, b"other")
                .await
                .unwrap_err()
        ),
        "NOT_FOUND"
    );
    assert_eq!(
        code(
            refunds::withdraw(&t.ctx, "O0000000000XX", id, &t.hash)
                .await
                .unwrap_err()
        ),
        "NOT_FOUND"
    );

    let acc = refunds::withdraw(&t.ctx, &order_no, id, &t.hash)
        .await
        .unwrap();
    assert_eq!(acc.refund_amount, 14_500);
    assert_eq!(coupon_status(&t, id).await, "refund_pending");
    assert_eq!(
        code(
            refunds::withdraw(&t.ctx, &order_no, id, &t.hash)
                .await
                .unwrap_err()
        ),
        "NOT_WITHDRAWABLE"
    );
    jobs::drain(&t.ctx).await.unwrap();
    assert_eq!(coupon_status(&t, id).await, "cancelled");
    let (rs, vc, due): (String, String, Option<chrono::DateTime<chrono::Utc>>) =
        sqlx::query_as("SELECT status, vendor_cancel, due_at FROM refunds WHERE id = $1")
            .bind(acc.refund_id)
            .fetch_one(&t.ctx.pool)
            .await
            .unwrap();
    assert_eq!((rs.as_str(), vc.as_str()), ("completed", "succeeded"));
    assert!(due.is_some(), "3영업일 환급 기한 (R-22)");
    let (sum,): (i64,) = sqlx::query_as("SELECT COALESCE(sum(amount), 0)::bigint FROM ledger_entries WHERE coupon_id = $1 AND entry_type IN ('sale', 'pg_cancel')")
        .bind(id)
        .fetch_one(&t.ctx.pool)
        .await
        .unwrap();
    assert_eq!(sum, 0);
    assert!(t
        .sms
        .sent()
        .iter()
        .any(|m| text(&m.body).contains("환불이 완료")));
}

#[sqlx::test(migrator = "infra::db::MIGRATOR")]
async fn br40_used_at_vendor_rejects_withdrawal_without_refund(pool: PgPool) {
    let t = setup(pool).await;
    let (order_no, id) = buy(&t, CAFE).await;
    t.vendor.mark_used(&coupons::vendor_tr_id(id));
    let acc = refunds::withdraw(&t.ctx, &order_no, id, &t.hash)
        .await
        .unwrap();
    jobs::drain(&t.ctx).await.unwrap();
    assert_eq!(coupon_status(&t, id).await, "used");
    let (rs, vc): (String, String) =
        sqlx::query_as("SELECT status, vendor_cancel FROM refunds WHERE id = $1")
            .bind(acc.refund_id)
            .fetch_one(&t.ctx.pool)
            .await
            .unwrap();
    assert_eq!((rs.as_str(), vc.as_str()), ("rejected", "failed_used"));
    let (n,): (i64,) = sqlx::query_as(
        "SELECT count(*) FROM ledger_entries WHERE coupon_id = $1 AND entry_type = 'pg_cancel'",
    )
    .bind(id)
    .fetch_one(&t.ctx.pool)
    .await
    .unwrap();
    assert_eq!(n, 0, "벤더가 사용됨이라고 하면 돈은 나가지 않는다");
}

#[sqlx::test(migrator = "infra::db::MIGRATOR")]
async fn br40_direct_coupon_and_seven_day_limit(pool: PgPool) {
    let t = setup(pool).await;
    let (order_no, id) = buy(&t, SURF).await;
    refunds::withdraw(&t.ctx, &order_no, id, &t.hash)
        .await
        .unwrap();
    jobs::drain(&t.ctx).await.unwrap();
    assert_eq!(
        coupon_status(&t, id).await,
        "cancelled",
        "직접 발행 쿠폰은 벤더 취소 없이 바로 환불"
    );

    let (order_no, id) = buy(&t, SURF).await;
    sqlx::query("UPDATE coupons SET delivered_at = now() - interval '8 days' WHERE id = $1")
        .bind(id)
        .execute(&t.ctx.pool)
        .await
        .unwrap();
    assert_eq!(
        code(
            refunds::withdraw(&t.ctx, &order_no, id, &t.hash)
                .await
                .unwrap_err()
        ),
        "WITHDRAWAL_EXPIRED"
    );
}

#[sqlx::test(migrator = "infra::db::MIGRATOR")]
async fn br41_extension_via_coupon_page(pool: PgPool) {
    let t = setup(pool).await;
    let (_, id) = buy(&t, CAFE).await;
    let token = t.ctx.crypto.link_token(id, 1);
    let page = coupon_page::page(&t.ctx, &token).await.unwrap();
    assert_eq!(page.status, "active");
    assert!(page.code.is_some());
    let before = page.valid_until;
    let preview = page.extend_preview.unwrap();
    assert!(page
        .actions
        .iter()
        .filter(|a| a.action != "refund")
        .all(|a| a.enabled));
    assert!(!page.actions[2].enabled, "만료 전에는 환불 신청 불가");

    let acc = coupon_page::request_extension(&t.ctx, &token)
        .await
        .unwrap();
    assert_eq!(
        (acc.status, acc.new_valid_until),
        ("pending_vendor", preview)
    );
    // 벤더 성공 전에는 유효기간이 그대로, 대기 중 연장은 1건
    assert_eq!(
        coupon_page::page(&t.ctx, &token).await.unwrap().valid_until,
        before
    );
    assert_eq!(
        code(
            coupon_page::request_extension(&t.ctx, &token)
                .await
                .unwrap_err()
        ),
        "NOT_EXTENDABLE"
    );
    jobs::drain(&t.ctx).await.unwrap();
    let after = coupon_page::page(&t.ctx, &token).await.unwrap();
    assert_eq!(after.valid_until, preview);
    assert!(!after.extension_pending);

    // 직접 발행 쿠폰은 바로 반영
    let (_, sid) = buy(&t, SURF).await;
    let s = coupon_page::request_extension(&t.ctx, &t.ctx.crypto.link_token(sid, 1))
        .await
        .unwrap();
    assert_eq!(s.status, "applied");
}

#[sqlx::test(migrator = "infra::db::MIGRATOR")]
async fn r02_link_tokens_and_br51_expiry(pool: PgPool) {
    let t = setup(pool).await;
    let (_, id) = buy(&t, CAFE).await;
    let token = t.ctx.crypto.link_token(id, 1);
    assert_eq!(
        code(coupon_page::page(&t.ctx, "not-a-token").await.unwrap_err()),
        "NOT_FOUND"
    );
    sqlx::query(
        "UPDATE coupons SET token_version = 2, token_revoked_reason = 'reissued' WHERE id = $1",
    )
    .bind(id)
    .execute(&t.ctx.pool)
    .await
    .unwrap();
    assert_eq!(
        code(coupon_page::page(&t.ctx, &token).await.unwrap_err()),
        "reissued"
    );
    let token2 = t.ctx.crypto.link_token(id, 2);
    assert!(coupon_page::page(&t.ctx, &token2).await.is_ok());

    sqlx::query("UPDATE coupons SET valid_until = current_date - 2 WHERE id = $1")
        .bind(id)
        .execute(&t.ctx.pool)
        .await
        .unwrap();
    assert_eq!(coupon_page::expire_due(&t.ctx).await.unwrap(), 1);
    let p = coupon_page::page(&t.ctx, &token2).await.unwrap();
    assert_eq!(p.status, "expired");
    assert!(p.code.is_none(), "만료된 쿠폰은 번호를 보여 주지 않는다");
    assert!(!p.actions[0].enabled);
}

const BAKERY: &str = "01940000-0000-7000-8004-000000000006"; // 벤더, 바코드 MMS (mms_image)

async fn last_body(t: &T) -> Body {
    t.sms.last_to("01011112222").unwrap().body
}

async fn coupon_code(t: &T, id: Uuid) -> String {
    let (enc,): (Vec<u8>,) = sqlx::query_as("SELECT code_enc FROM coupons WHERE id = $1")
        .bind(id)
        .fetch_one(&t.ctx.pool)
        .await
        .unwrap();
    t.ctx.crypto.decrypt_str(&enc).unwrap()
}

/// D8 mms_image·F-812: 게시된 생성기 템플릿으로 바코드 JPG를 만들어 MMS로 보낸다. 못 만들면 쿠폰번호 단문 (BR-25)
#[sqlx::test(migrator = "infra::db::MIGRATOR")]
async fn f812_barcode_mms_and_fallbacks(pool: PgPool) {
    use integrations::ErrorKind;
    let t = setup(pool).await;

    // 1) 정상: 이미지 MMS
    let (_, id) = buy(&t, BAKERY).await;
    let code = coupon_code(&t, id).await;
    let Body::Mms { image_id, text, .. } = last_body(&t).await else {
        panic!("MMS가 아님: {:?}", last_body(&t).await)
    };
    assert!(text.contains(&domain::code::format_coupon_code(&code)));
    let jpg = t.sms.image(&image_id).expect("업로드된 이미지");
    assert_eq!(&jpg[..3], &[0xFF, 0xD8, 0xFF], "JPEG");
    assert!(jpg.len() <= mms_render::MAX_JPG_BYTES);
    let (ch,): (Option<String>,) =
        sqlx::query_as("SELECT channel_used FROM notifications WHERE coupon_id = $1")
            .bind(id)
            .fetch_one(&t.ctx.pool)
            .await
            .unwrap();
    assert_eq!(ch.as_deref(), Some("mms"));
    // 쿠폰 페이지도 같은 번호로 바코드를 그린다 (벤더 기본 CODE128)
    let (ver,): (i16,) = sqlx::query_as("SELECT token_version FROM coupons WHERE id = $1")
        .bind(id)
        .fetch_one(&t.ctx.pool)
        .await
        .unwrap();
    let page = coupon_page::page(&t.ctx, &t.ctx.crypto.link_token(id, ver))
        .await
        .unwrap();
    let bc = page.barcode.expect("바코드");
    assert_eq!((bc.format, bc.value.as_str()), ("CODE128", code.as_str()));
    sqlx::query("UPDATE vendors SET barcode_format = 'qr'")
        .execute(&t.ctx.pool)
        .await
        .unwrap();
    let page = coupon_page::page(&t.ctx, &t.ctx.crypto.link_token(id, ver))
        .await
        .unwrap();
    assert_eq!(
        page.barcode.unwrap().format,
        "CODE128",
        "바코드 MMS 쿠폰은 문자 이미지와 같은 템플릿 형식"
    );
    let (_, cafe) = buy(&t, CAFE).await; // link 방식 → 벤더 설정
    let (ver2,): (i16,) = sqlx::query_as("SELECT token_version FROM coupons WHERE id = $1")
        .bind(cafe)
        .fetch_one(&t.ctx.pool)
        .await
        .unwrap();
    let page = coupon_page::page(&t.ctx, &t.ctx.crypto.link_token(cafe, ver2))
        .await
        .unwrap();
    assert_eq!(page.barcode.unwrap().format, "QR");
    sqlx::query("UPDATE vendors SET barcode_format = 'code128'")
        .execute(&t.ctx.pool)
        .await
        .unwrap();

    // 2) 업로드 일시 장애 → 재시도에서 MMS
    t.sms
        .push_upload_fault(ErrorKind::Retryable, "UPLOAD_TIMEOUT");
    let before = t.sms.sent().len();
    let (_, id) = buy(&t, BAKERY).await;
    assert_eq!(t.sms.sent().len(), before, "업로드 실패면 보내지 않는다");
    let (nid, st): (Uuid, String) =
        sqlx::query_as("SELECT id, status FROM notifications WHERE coupon_id = $1")
            .bind(id)
            .fetch_one(&t.ctx.pool)
            .await
            .unwrap();
    assert_eq!(st, "sending");
    notifications::send(&t.ctx, nid).await.unwrap();
    assert!(matches!(last_body(&t).await, Body::Mms { .. }));

    // 3) 업로드 거절(영구) → 쿠폰번호 단문
    t.sms
        .push_upload_fault(ErrorKind::Permanent, "IMAGE_REJECTED");
    let (_, id) = buy(&t, BAKERY).await;
    let code = coupon_code(&t, id).await;
    let Body::Sms { text } = last_body(&t).await else {
        panic!("SMS 대체가 아님")
    };
    assert!(text.contains(&code), "{text}");

    // 4) 바코드 칸이 너무 작은 템플릿 → 합성 실패 → 쿠폰번호 단문
    let mut layout = mms_render::preset_json("image_top").unwrap();
    for e in layout["elements"].as_array_mut().unwrap() {
        if e["type"] == "barcode" {
            e["w"] = 120.into();
        }
    }
    let tid = Uuid::now_v7();
    let op = Uuid::now_v7();
    sqlx::query("INSERT INTO mms_image_templates (id, name, status, draft_layout, published_version, created_by) VALUES ($1, '깨진 템플릿', 'published', $2, 1, $3)")
        .bind(tid).bind(&layout).bind(op).execute(&t.ctx.pool).await.unwrap();
    sqlx::query("INSERT INTO mms_image_template_versions (template_id, version, preset, canvas_w, canvas_h, layout, preview_checked_by, published_by) VALUES ($1, 1, 'image_top', 640, 960, $2, $3, $3)")
        .bind(tid).bind(&layout).bind(op).execute(&t.ctx.pool).await.unwrap();
    sqlx::query("UPDATE products SET mms_template_id = $1 WHERE id = $2::uuid")
        .bind(tid)
        .bind(BAKERY)
        .execute(&t.ctx.pool)
        .await
        .unwrap();
    let (_, id) = buy(&t, BAKERY).await;
    let code = coupon_code(&t, id).await;
    let Body::Sms { text } = last_body(&t).await else {
        panic!("SMS 대체가 아님")
    };
    assert!(text.contains(&code), "{text}");
}

fn png(w: u32, h: u32, rgb: [u8; 3]) -> Vec<u8> {
    let img = image::RgbImage::from_pixel(w, h, image::Rgb(rgb));
    let mut out = Vec::new();
    image::DynamicImage::ImageRgb8(img)
        .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
        .unwrap();
    out
}

/// F-810: 업체 상품 이미지를 객체 저장소에 올리면 MMS 합성에 들어간다. 검사·이전 파일 정리·저장소에서 사라졌을 때
#[sqlx::test(migrator = "infra::db::MIGRATOR")]
async fn f810_product_image_upload_and_mms_composition(pool: PgPool) {
    use infra::process::media::{upload_product_image, Slot};
    let t = setup(pool).await;
    let bakery = Uuid::parse_str(BAKERY).unwrap();
    let rule = |r: Result<_, ProcessError>| code(r.unwrap_err());

    // 검사
    assert_eq!(
        rule(upload_product_image(&t.ctx, bakery, Slot::Mms, b"hello".to_vec()).await),
        "IMAGE_FORMAT"
    );
    assert_eq!(
        rule(upload_product_image(&t.ctx, bakery, Slot::Main, png(700, 700, [0, 0, 0])).await),
        "IMAGE_TOO_SMALL"
    );
    assert_eq!(
        rule(upload_product_image(&t.ctx, bakery, Slot::Mms, vec![0; 3 * 1024 * 1024]).await),
        "IMAGE_TOO_LARGE"
    );
    assert_eq!(
        rule(
            upload_product_image(&t.ctx, Uuid::now_v7(), Slot::Mms, png(640, 400, [0, 0, 0])).await
        ),
        "NOT_FOUND"
    );
    sqlx::query("UPDATE products SET gallery = (SELECT jsonb_agg('sample://g'::text) FROM generate_series(1, 10)) WHERE id = $1")
        .bind(bakery)
        .execute(&t.ctx.pool)
        .await
        .unwrap();
    assert_eq!(
        rule(upload_product_image(&t.ctx, bakery, Slot::Gallery, png(800, 600, [0, 0, 0])).await),
        "GALLERY_FULL"
    );

    // 올리기 → 다시 올리면 이전 파일은 지운다
    let first = upload_product_image(&t.ctx, bakery, Slot::Mms, png(640, 400, [0, 0, 255]))
        .await
        .unwrap();
    let up = upload_product_image(&t.ctx, bakery, Slot::Mms, png(640, 400, [220, 20, 20]))
        .await
        .unwrap();
    assert_ne!(first.key, up.key);
    let store = &t.ctx.ext.storage;
    assert!(
        store.get(&first.key).await.unwrap().is_none(),
        "이전 파일 삭제"
    );
    assert!(store.get(&up.key).await.unwrap().is_some());
    let (key,): (Option<String>,) =
        sqlx::query_as("SELECT mms_image_key FROM products WHERE id = $1")
            .bind(bakery)
            .fetch_one(&t.ctx.pool)
            .await
            .unwrap();
    assert_eq!(key.as_deref(), Some(up.key.as_str()));

    // 발송: 상품 이미지 칸(image_top 0,0~640×400)이 빨간 업체 이미지로 채워진다
    let red_at_top = |jpg: &[u8]| {
        let px = image::load_from_memory(jpg)
            .unwrap()
            .to_rgb8()
            .get_pixel(320, 200)
            .0;
        px[0] > 180 && px[1] < 70 && px[2] < 70
    };
    buy(&t, BAKERY).await;
    let Body::Mms { image_id, .. } = last_body(&t).await else {
        panic!("MMS가 아님")
    };
    assert!(red_at_top(&t.sms.image(&image_id).unwrap()));

    // 저장소에서 사라졌으면 자리 표시로 합성해 그대로 MMS
    store.delete(&up.key).await.unwrap();
    buy(&t, BAKERY).await;
    let Body::Mms { image_id, .. } = last_body(&t).await else {
        panic!("MMS가 아님")
    };
    assert!(!red_at_top(&t.sms.image(&image_id).unwrap()));
}

#[sqlx::test(migrator = "infra::db::MIGRATOR")]
async fn br29_self_resend_total_limit(pool: PgPool) {
    let t = setup(pool).await;
    let (_, id) = buy(&t, CAFE).await;
    let token = t.ctx.crypto.link_token(id, 1);
    sqlx::query("UPDATE coupons SET resend_count = 4 WHERE id = $1")
        .bind(id)
        .execute(&t.ctx.pool)
        .await
        .unwrap();
    let p = coupon_page::page(&t.ctx, &token).await.unwrap();
    assert_eq!((p.resend_remaining.today, p.resend_remaining.total), (1, 1));
    let r = coupon_page::resend(&t.ctx, &token).await.unwrap();
    assert_eq!((r.resend_remaining.today, r.resend_remaining.total), (0, 0));
    let e = coupon_page::resend(&t.ctx, &token).await.unwrap_err();
    assert!(e.to_string().contains("5번"), "{e}");
    assert_eq!(code(e), "RESEND_LIMIT");

    // 취소된 쿠폰 링크는 410 cancelled, 다 쓴 쿠폰은 재발송 불가
    sqlx::query("UPDATE coupons SET status = 'used', used_at = now() WHERE id = $1")
        .bind(id)
        .execute(&t.ctx.pool)
        .await
        .unwrap();
    let p = coupon_page::page(&t.ctx, &token).await.unwrap();
    assert!(!p.actions[0].enabled);
    sqlx::query("UPDATE coupons SET status = 'cancelled' WHERE id = $1")
        .bind(id)
        .execute(&t.ctx.pool)
        .await
        .unwrap();
    assert_eq!(
        code(coupon_page::page(&t.ctx, &token).await.unwrap_err()),
        "cancelled"
    );
}

async fn tr_id(t: &T, id: Uuid) -> String {
    let (tr,): (String,) = sqlx::query_as("SELECT vendor_tr_id FROM coupons WHERE id = $1")
        .bind(id)
        .fetch_one(&t.ctx.pool)
        .await
        .unwrap();
    tr
}

fn account() -> bank_refunds::RefundRequestInput {
    bank_refunds::RefundRequestInput {
        account: bank_refunds::AccountInput {
            bank_code: "004".into(),
            account_no: "123456789012".into(),
            account_holder: "김민지".into(),
        },
        agreed_term_ids: vec![Uuid::parse_str("01940000-0000-7000-8006-000000000007").unwrap()],
    }
}

/// BR-42: 신청할 때와 승인할 때 모두 벤더 상태를 조회해 사용된 쿠폰은 거절
#[sqlx::test(migrator = "infra::db::MIGRATOR")]
async fn br42_vendor_used_blocks_request_and_approval(pool: PgPool) {
    use infra::process::admin_auth::{create_admin, Role};
    use infra::process::admin_refunds;
    let t = setup(pool).await;
    let ops = create_admin(&t.ctx, "ops@example.com", Role::Ops)
        .await
        .unwrap()
        .user;

    // 신청 때: 사용됨 → 409, 쿠폰 used
    let (_, a) = buy(&t, CAFE).await;
    sqlx::query("UPDATE coupons SET status = 'expired' WHERE id = $1")
        .bind(a)
        .execute(&t.ctx.pool)
        .await
        .unwrap();
    t.vendor.mark_used(&tr_id(&t, a).await);
    let token = t.ctx.crypto.link_token(a, 1);
    let e = bank_refunds::request(&t.ctx, &token, &t.hash, &account())
        .await
        .unwrap_err();
    assert_eq!(code(e), "ALREADY_USED");
    assert_eq!(coupon_status(&t, a).await, "used");

    // 승인 때: 신청 뒤 사용됨 → 409, 환불은 거절로 닫히고 쿠폰 used
    let (_, b) = buy(&t, CAFE).await;
    sqlx::query("UPDATE coupons SET status = 'expired' WHERE id = $1")
        .bind(b)
        .execute(&t.ctx.pool)
        .await
        .unwrap();
    let token = t.ctx.crypto.link_token(b, 1);
    let acc = bank_refunds::request(&t.ctx, &token, &t.hash, &account())
        .await
        .unwrap();
    assert_eq!(acc.refund_amount, 13_050, "14,500원의 90%");
    assert_eq!(acc.holder_verification, "verified");
    t.vendor.mark_used(&tr_id(&t, b).await);
    let e = admin_refunds::approve(&t.ctx, &ops, acc.refund_id)
        .await
        .unwrap_err();
    assert_eq!(code(e), "ALREADY_USED");
    let d = admin_refunds::detail(&t.ctx, &ops, acc.refund_id)
        .await
        .unwrap();
    assert_eq!(d.summary.status, "rejected");
    assert_eq!(coupon_status(&t, b).await, "used");
}

/// BR-40 확인 필요: 벤더 취소가 기술적으로 실패한 청약철회 → 벤더 관리 화면에서 취소 확인 → 카드 취소로 마무리
#[sqlx::test(migrator = "infra::db::MIGRATOR")]
async fn br40_needs_review_resolution(pool: PgPool) {
    use infra::process::admin_auth::{create_admin, Role};
    use infra::process::admin_refunds::{self, RefundFilter, ResolveAction};
    let t = setup(pool).await;
    let ops = create_admin(&t.ctx, "ops@example.com", Role::Ops)
        .await
        .unwrap()
        .user;
    let viewer = create_admin(&t.ctx, "v@example.com", Role::Viewer)
        .await
        .unwrap()
        .user;
    let (order_no, id) = buy(&t, CAFE).await;
    let acc = refunds::withdraw(&t.ctx, &order_no, id, &t.hash)
        .await
        .unwrap();
    refunds::on_vendor_cancel_dead(&t.ctx, acc.refund_id, "timeout")
        .await
        .unwrap();
    // 기한 경보: 3영업일 기한이 1영업일 안으로
    sqlx::query("UPDATE refunds SET due_at = now() + interval '2 hours' WHERE id = $1")
        .bind(acc.refund_id)
        .execute(&t.ctx.pool)
        .await
        .unwrap();
    let alerts = admin_refunds::list(
        &t.ctx,
        &viewer,
        &RefundFilter {
            overdue: Some(true),
            ..Default::default()
        },
        &Default::default(),
    )
    .await
    .unwrap()
    .items;
    assert_eq!(alerts.len(), 1);
    assert_eq!(alerts[0].status, "needs_review");
    assert!(
        admin_refunds::resolve(&t.ctx, &viewer, acc.refund_id, ResolveAction::Retry, "다시")
            .await
            .is_err(),
        "보기 전용은 판단할 수 없다"
    );
    let d = admin_refunds::resolve(
        &t.ctx,
        &ops,
        acc.refund_id,
        ResolveAction::VendorCancelled,
        "벤더 관리 화면에서 취소 확인",
    )
    .await
    .unwrap();
    assert_eq!(d.summary.status, "approved");
    assert_eq!(d.summary.vendor_cancel, "succeeded");
    jobs::drain(&t.ctx).await.unwrap();
    let d = admin_refunds::detail(&t.ctx, &ops, acc.refund_id)
        .await
        .unwrap();
    assert_eq!(d.summary.status, "completed");
    assert_eq!(coupon_status(&t, id).await, "cancelled");
    assert_eq!(d.logs[0].action, "refund.resolve");
    let e = admin_refunds::resolve(&t.ctx, &ops, acc.refund_id, ResolveAction::Retry, "또 시도")
        .await
        .unwrap_err();
    assert_eq!(code(e), "REFUND_STATE");
}

/// 예금주 조회 업체 계약 전(수동 모드): 신청은 확인 대기 → 운영자가 직접 확인해 기록, 정산 계좌는 "직접 확인했어요"가 있어야 저장
#[sqlx::test(migrator = "infra::db::MIGRATOR")]
async fn br42_manual_holder_check_mode(pool: PgPool) {
    use infra::process::admin_auth::{create_admin, Role};
    use infra::process::admin_refunds::{self, ManualHolderCheck};
    use infra::process::settlements::{self as st, SettleAccountInput};
    let t = setup_with(pool, true).await;
    let ops = create_admin(&t.ctx, "ops@example.com", Role::Ops)
        .await
        .unwrap()
        .user;
    let fin = create_admin(&t.ctx, "fin@example.com", Role::Finance)
        .await
        .unwrap()
        .user;
    let (_, c) = buy(&t, CAFE).await;
    sqlx::query("UPDATE coupons SET status = 'expired' WHERE id = $1")
        .bind(c)
        .execute(&t.ctx.pool)
        .await
        .unwrap();
    let token = t.ctx.crypto.link_token(c, 1);
    let acc = bank_refunds::request(&t.ctx, &token, &t.hash, &account())
        .await
        .unwrap();
    assert_eq!(acc.holder_verification, "pending");
    let d = admin_refunds::detail(&t.ctx, &ops, acc.refund_id)
        .await
        .unwrap();
    assert!(d.holder_manual_mode);

    // 메모 없으면 422 → 불일치 기록이면 계좌 다시 입력 안내 → 다시 확인해 일치 기록 → 승인 가능
    let rec = |result: &str, memo: &str| ManualHolderCheck {
        result: result.into(),
        memo: memo.into(),
    };
    assert_eq!(
        code(
            admin_refunds::record_holder(&t.ctx, &ops, acc.refund_id, &rec("verified", ""))
                .await
                .unwrap_err()
        ),
        "INVALID_MEMO"
    );
    admin_refunds::record_holder(
        &t.ctx,
        &ops,
        acc.refund_id,
        &rec("mismatch", "은행 앱 예금주 다름"),
    )
    .await
    .unwrap();
    let (n,): (i64,) =
        sqlx::query_as("SELECT count(*) FROM notifications WHERE template_code = 'M-08-account'")
            .fetch_one(&t.ctx.pool)
            .await
            .unwrap();
    assert_eq!(n, 1);
    let d = admin_refunds::record_holder(
        &t.ctx,
        &ops,
        acc.refund_id,
        &rec("verified", "은행 앱 이체 화면 예금주 김민지 확인"),
    )
    .await
    .unwrap();
    assert_eq!(d.summary.holder_check.as_deref(), Some("verified"));
    assert!(d.logs.iter().any(|l| l.action == "refund.holder_manual"));
    let (by,): (Option<Uuid>,) =
        sqlx::query_as("SELECT holder_checked_by FROM refunds WHERE id = $1")
            .bind(acc.refund_id)
            .fetch_one(&t.ctx.pool)
            .await
            .unwrap();
    assert_eq!(by, Some(ops.id));
    admin_refunds::approve(&t.ctx, &ops, acc.refund_id)
        .await
        .unwrap();

    // 정산 계좌: 체크 없으면 422, 체크하면 manual로 저장
    let merchant = Uuid::parse_str("01940000-0000-7000-8003-000000000001").unwrap();
    let mut input = SettleAccountInput {
        bank_code: "004".into(),
        account: "110-1234-5678".into(),
        holder: "속초 서핑 스쿨".into(),
        manual_confirmed: false,
    };
    assert_eq!(
        code(
            st::set_settle_account(&t.ctx, &fin, merchant, &input)
                .await
                .unwrap_err()
        ),
        "MANUAL_CHECK_REQUIRED"
    );
    input.manual_confirmed = true;
    let v = st::set_settle_account(&t.ctx, &fin, merchant, &input)
        .await
        .unwrap();
    assert_eq!(v.holder_check.as_deref(), Some("manual"));
}
