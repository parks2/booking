//! 구매 흐름 통합 테스트 (시퀀스 S1·S9, BR-07·20~28): 실제 DB + mock 외부 연동
use domain::order::Purpose;
use infra::crypto::Crypto;
use infra::process::auth::{self, Purpose as OtpPurpose};
use infra::process::orders::{
    self, CouponItemInput, CreateOrder, MessageCardInput, RecipientInput,
};
use infra::process::payments::{self, ConfirmOutcome, Recovery};
use infra::process::{jobs, ProcessError, Settings};
use infra::Ctx;
use integrations::messaging::{Body, MockMessenger};
use integrations::payment::{mock::Fault, MockPayments};
use integrations::voucher::MockVendor;
use integrations::{ErrorKind, Integrations};
use sqlx::PgPool;
use std::sync::Arc;
use uuid::Uuid;

const SEED: &str = include_str!("../../../seeds/dev.sql");
const SURF: &str = "01940000-0000-7000-8004-000000000001"; // 직접 계약, 재고 200, 45,000원
const CAFE: &str = "01940000-0000-7000-8004-000000000003"; // 벤더(mock), link, 14,500원
const DINING: &str = "01940000-0000-7000-8004-000000000004"; // 벤더, text_code, 99,000원
const TERMS: [&str; 3] = [
    "01940000-0000-7000-8006-000000000001",
    "01940000-0000-7000-8006-000000000002",
    "01940000-0000-7000-8006-000000000003",
];
const BUYER: &str = "010-1111-2222";

struct T {
    ctx: Ctx,
    pg: Arc<MockPayments>,
    sms: Arc<MockMessenger>,
    vendor: Arc<MockVendor>,
}

async fn setup(pool: PgPool) -> T {
    sqlx::raw_sql(SEED).execute(&pool).await.unwrap();
    let pg = Arc::new(MockPayments::new());
    let sms = Arc::new(MockMessenger::new());
    let vendor = Arc::new(MockVendor::new());
    let ext = Integrations::builder()
        .payments(pg.clone())
        .messenger(sms.clone())
        .vendor("mock", vendor.clone())
        .build();
    let ctx = Ctx::new(pool, Crypto::for_tests(), ext, Settings::default());
    T {
        ctx,
        pg,
        sms,
        vendor,
    }
}

fn text(b: &Body) -> String {
    match b {
        Body::Sms { text }
        | Body::Lms { text, .. }
        | Body::Mms { text, .. }
        | Body::Alimtalk { text, .. } => text.clone(),
    }
}

/// OTP로 번호를 인증하고 번호 해시를 돌려준다 (BR-10~12)
async fn verify_phone(t: &T, phone: &str) -> Vec<u8> {
    let p = domain::phone::Phone::parse(phone).unwrap();
    let sent = auth::send_otp(&t.ctx, &p, OtpPurpose::Purchase)
        .await
        .unwrap();
    let msg = t.sms.last_to(p.as_str()).expect("OTP 문자");
    let code: String = text(&msg.body)
        .chars()
        .filter(|c| c.is_ascii_digit())
        .collect();
    assert_eq!(code.len(), 6);
    auth::verify_otp(&t.ctx, sent.verification_id, &code)
        .await
        .unwrap()
        .phone_hash
}

fn gift(product: &str, recipients: &[&str]) -> CreateOrder {
    CreateOrder {
        purpose: Purpose::Gift,
        coupon: Some(CouponItemInput {
            product_id: Uuid::parse_str(product).unwrap(),
            quantity: 1,
        }),
        bookings: vec![],
        recipients: recipients
            .iter()
            .map(|p| RecipientInput {
                name: Some("받는분".into()),
                phone: p.to_string(),
            })
            .collect(),
        message_card: Some(MessageCardInput {
            template_code: "thanks_01".into(),
            sender_name: "민지".into(),
            message: "항상 고마워요".into(),
        }),
        buyer_name: "김민지".into(),
        buyer_phone: BUYER.into(),
        agreed_term_ids: TERMS.iter().map(|s| Uuid::parse_str(s).unwrap()).collect(),
    }
}

async fn scalar<
    T: for<'r> sqlx::Decode<'r, sqlx::Postgres> + sqlx::Type<sqlx::Postgres> + Send + Unpin,
>(
    pool: &PgPool,
    sql: &str,
) -> T {
    let (v,): (T,) = sqlx::query_as(sql).fetch_one(pool).await.unwrap();
    v
}

#[sqlx::test(migrator = "infra::db::MIGRATOR")]
async fn gift_purchase_issues_coupons_and_sends_messages(pool: PgPool) {
    let t = setup(pool.clone()).await;
    let who = verify_phone(&t, BUYER).await;
    let o = orders::create_order(
        &t.ctx,
        &who,
        gift(SURF, &["010-3333-4444", "010-5555-6666"]),
    )
    .await
    .unwrap();
    assert_eq!(o.total, 90_000);
    assert_eq!(
        scalar::<i32>(
            &pool,
            &format!("SELECT stock FROM products WHERE id = '{SURF}'")
        )
        .await,
        198,
        "재고 선점 (BR-04)"
    );

    let out = payments::confirm(&t.ctx, &who, "pk_1", &o.order_no, 90_000)
        .await
        .unwrap();
    assert_eq!(
        out,
        ConfirmOutcome::Paid {
            order_no: o.order_no.clone()
        }
    );
    // BR-20: 쿠폰 2장 issuing + 원장 sale 합계 = 총액 + outbox 2건
    assert_eq!(
        scalar::<i64>(
            &pool,
            "SELECT count(*) FROM coupons WHERE status = 'issuing'"
        )
        .await,
        2
    );
    assert_eq!(
        scalar::<i64>(
            &pool,
            "SELECT sum(amount)::bigint FROM ledger_entries WHERE entry_type = 'sale'"
        )
        .await,
        90_000
    );

    jobs::drain(&t.ctx).await.unwrap();
    assert_eq!(
        scalar::<i64>(
            &pool,
            "SELECT count(*) FROM coupons WHERE status = 'active' AND code_hash IS NOT NULL"
        )
        .await,
        2
    );
    // BR-23 직접 계약 번호: 12자리 Luhn. DB에는 암호문만
    let enc: Vec<u8> = scalar(&pool, "SELECT code_enc FROM coupons LIMIT 1").await;
    let code = t.ctx.crypto.decrypt_str(&enc).unwrap();
    assert!(domain::code::luhn_valid(&code) && code.len() == 12);

    // 받는 분 2명에게 알림톡(M-01-link) + 구매자에게 M-03 1통 (OTP 제외)
    let sent = t.sms.sent();
    let to_recipient = sent
        .iter()
        .filter(|m| m.to == "01033334444")
        .collect::<Vec<_>>();
    assert_eq!(to_recipient.len(), 1);
    match &to_recipient[0].body {
        Body::Alimtalk {
            text,
            buttons,
            fallback,
            ..
        } => {
            assert!(text.contains("민지님이 선물을 보냈어요"));
            assert!(
                text.contains(&domain::code::format_coupon_code(&code))
                    || sent.iter().any(|m| text_contains_any(m, &code))
            );
            assert!(buttons[0].url.contains("/g/"), "쿠폰 링크 버튼");
            assert!(
                fallback.as_ref().unwrap().text.contains("쿠폰번호"),
                "대체 문자에도 쿠폰번호 (BR-25a)"
            );
        }
        other => panic!("알림톡이어야 해요: {other:?}"),
    }
    assert_eq!(
        sent.iter()
            .filter(|m| m.to == "01011112222" && text(&m.body).contains("선물을 2명에게"))
            .count(),
        1
    );
    assert_eq!(
        scalar::<i64>(
            &pool,
            "SELECT count(*) FROM notifications WHERE status = 'accepted'"
        )
        .await,
        3
    );
    // 알림 변수에는 개인정보·쿠폰번호를 남기지 않는다 (R-05)
    assert_eq!(
        scalar::<i64>(
            &pool,
            "SELECT count(*) FROM notifications WHERE variables::text LIKE '%0103333%'"
        )
        .await,
        0
    );

    // 다시 돌려도 아무 일도 없다 (멱등)
    assert_eq!(jobs::drain(&t.ctx).await.unwrap(), 0);
    let view = orders::order_view(&t.ctx, &o.order_no, Some(&who))
        .await
        .unwrap();
    assert_eq!(view.status, "paid");
    assert!(view
        .recipients
        .iter()
        .all(|r| r.coupon_status.as_deref() == Some("active") && r.delivery == "accepted"));
    // 다른 사람은 404
    let other = t.ctx.crypto.hash("01099998888");
    assert!(matches!(
        orders::order_view(&t.ctx, &o.order_no, Some(&other)).await,
        Err(ProcessError::Rule(404, ..))
    ));
}

fn text_contains_any(m: &integrations::messaging::SentMessage, code: &str) -> bool {
    text(&m.body).contains(code)
}

#[sqlx::test(migrator = "infra::db::MIGRATOR")]
async fn vendor_coupon_text_code_sends_lms_with_code(pool: PgPool) {
    let t = setup(pool.clone()).await;
    let who = verify_phone(&t, BUYER).await;
    let mut req = gift(DINING, &["010-3333-4444"]);
    req.purpose = Purpose::SelfUse;
    req.recipients.clear();
    req.coupon.as_mut().unwrap().quantity = 1;
    let o = orders::create_order(&t.ctx, &who, req).await.unwrap();
    payments::confirm(&t.ctx, &who, "pk_2", &o.order_no, o.total)
        .await
        .unwrap();
    jobs::drain(&t.ctx).await.unwrap();
    let tr: String = scalar(&pool, "SELECT vendor_tr_id FROM coupons").await;
    assert!(tr.starts_with('C'), "BR-21 거래 ID");
    let issued = t.vendor_find(&tr).await;
    let m = t
        .sms
        .sent()
        .into_iter()
        .find(|m| m.to == "01011112222" && !text(&m.body).contains("인증번호"))
        .unwrap();
    assert!(
        matches!(m.body, Body::Lms { .. }),
        "text_code는 LMS (BR-25)"
    );
    assert!(text(&m.body).contains(&domain::code::format_coupon_code(&issued)));
    assert!(!text(&m.body).contains("/g/"), "text_code에는 URL 없음");
}

impl T {
    async fn vendor_find(&self, tr: &str) -> String {
        use integrations::voucher::CouponVendor;
        self.vendor.find(tr).await.unwrap().unwrap().0.code
    }
}

#[sqlx::test(migrator = "infra::db::MIGRATOR")]
async fn payment_timeout_is_recovered(pool: PgPool) {
    let t = setup(pool.clone()).await;
    let who = verify_phone(&t, BUYER).await;
    let o = orders::create_order(&t.ctx, &who, gift(CAFE, &["010-3333-4444"]))
        .await
        .unwrap();
    t.pg.push_fault(Fault::ProcessThenTimeout);
    let out = payments::confirm(&t.ctx, &who, "pk_3", &o.order_no, o.total)
        .await
        .unwrap();
    assert_eq!(
        out,
        ConfirmOutcome::Confirming {
            order_no: o.order_no.clone()
        },
        "202 → 결제 확인 중"
    );
    assert_eq!(
        scalar::<String>(&pool, "SELECT status FROM payments").await,
        "confirming"
    );
    // S9: 복구가 PG를 조회해 승인으로 맞춘다
    assert_eq!(
        payments::recover_payment(&t.ctx, &o.order_no)
            .await
            .unwrap(),
        Recovery::Paid
    );
    assert_eq!(
        payments::recover_payment(&t.ctx, &o.order_no)
            .await
            .unwrap(),
        Recovery::NothingToDo
    );
    assert_eq!(
        scalar::<String>(&pool, "SELECT status FROM orders").await,
        "paid"
    );
    // 클라이언트가 같은 결제를 다시 확인해도 한 번만 처리
    assert!(matches!(
        payments::confirm(&t.ctx, &who, "pk_3", &o.order_no, o.total).await,
        Ok(ConfirmOutcome::Paid { .. })
    ));
    assert_eq!(
        scalar::<i64>(&pool, "SELECT count(*) FROM coupons").await,
        1
    );
}

#[sqlx::test(migrator = "infra::db::MIGRATOR")]
async fn payment_rules(pool: PgPool) {
    let t = setup(pool.clone()).await;
    let who = verify_phone(&t, BUYER).await;
    let o = orders::create_order(&t.ctx, &who, gift(SURF, &["010-3333-4444"]))
        .await
        .unwrap();
    // BR-03 금액 대조
    let e = payments::confirm(&t.ctx, &who, "pk", &o.order_no, 1)
        .await
        .unwrap_err();
    assert!(matches!(e, ProcessError::Rule(409, "AMOUNT_MISMATCH", _)));
    // 카드사 거절 → 실패 + 재고 복원
    t.pg.push_fault(Fault::Error(ErrorKind::Permanent, "REJECT_CARD_COMPANY"));
    let e = payments::confirm(&t.ctx, &who, "pk", &o.order_no, o.total)
        .await
        .unwrap_err();
    assert!(matches!(e, ProcessError::Rule(402, "PAYMENT_FAILED", _)));
    assert_eq!(
        scalar::<String>(&pool, "SELECT status FROM orders").await,
        "payment_failed"
    );
    assert_eq!(
        scalar::<i32>(
            &pool,
            &format!("SELECT stock FROM products WHERE id = '{SURF}'")
        )
        .await,
        200
    );

    // BR-04 만료: 결제 시작 전이면 PG 조회 없이 만료 + 재고 복원
    let o2 = orders::create_order(&t.ctx, &who, gift(SURF, &["010-3333-4444"]))
        .await
        .unwrap();
    sqlx::query("UPDATE orders SET payment_due_at = now() - interval '1 s' WHERE order_no = $1")
        .bind(&o2.order_no)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(payments::expire_pending(&t.ctx).await.unwrap(), 1);
    assert_eq!(
        scalar::<i32>(
            &pool,
            &format!("SELECT stock FROM products WHERE id = '{SURF}'")
        )
        .await,
        200
    );
    let e = payments::confirm(&t.ctx, &who, "pk9", &o2.order_no, o2.total)
        .await
        .unwrap_err();
    assert!(matches!(e, ProcessError::Rule(409, "ORDER_EXPIRED", _)));
}

#[sqlx::test(migrator = "infra::db::MIGRATOR")]
async fn order_validation(pool: PgPool) {
    let t = setup(pool.clone()).await;
    let who = verify_phone(&t, BUYER).await;
    let code = |r: Result<orders::OrderCreated, ProcessError>| match r {
        Err(ProcessError::Rule(_, c, _)) => c,
        other => panic!("{other:?}"),
    };
    // 인증한 번호와 다른 구매자 (BR-12)
    let mut r = gift(SURF, &["010-3333-4444"]);
    r.buyer_phone = "010-9999-0000".into();
    assert_eq!(
        code(orders::create_order(&t.ctx, &who, r).await),
        "BUYER_MISMATCH"
    );
    // 필수 약관 (BR-06)
    let mut r = gift(SURF, &["010-3333-4444"]);
    r.agreed_term_ids.pop();
    assert_eq!(
        code(orders::create_order(&t.ctx, &who, r).await),
        "TERMS_REQUIRED"
    );
    // 받는 분 중복 (BR-01)
    assert_eq!(
        code(
            orders::create_order(&t.ctx, &who, gift(SURF, &["010-3333-4444", "01033334444"])).await
        ),
        "DUPLICATE_RECIPIENT"
    );
    // 비회원 한도 (BR-09): 99,000 × 3 = 297,000 → 1회 한도 안, 그다음 주문은 일일 한도 초과
    let mut r = gift(DINING, &[]);
    r.purpose = Purpose::SelfUse;
    r.coupon.as_mut().unwrap().quantity = 3;
    orders::create_order(&t.ctx, &who, r.clone()).await.unwrap();
    assert_eq!(
        code(orders::create_order(&t.ctx, &who, r).await),
        "GUEST_LIMIT_EXCEEDED"
    );
    // 판매 중지 상품
    sqlx::query(&format!(
        "UPDATE products SET status = 'paused' WHERE id = '{CAFE}'"
    ))
    .execute(&pool)
    .await
    .unwrap();
    assert_eq!(
        code(orders::create_order(&t.ctx, &who, gift(CAFE, &["010-3333-4444"])).await),
        "PRODUCT_NOT_ON_SALE"
    );
    // 재고 부족 (BR-04)
    sqlx::query(&format!(
        "UPDATE products SET stock = 1 WHERE id = '{SURF}'"
    ))
    .execute(&pool)
    .await
    .unwrap();
    assert_eq!(
        code(
            orders::create_order(
                &t.ctx,
                &who,
                gift(SURF, &["010-3333-4444", "010-5555-6666"])
            )
            .await
        ),
        "OUT_OF_STOCK"
    );
}

#[sqlx::test(migrator = "infra::db::MIGRATOR")]
async fn issue_failure_refunds_automatically(pool: PgPool) {
    let t = setup(pool.clone()).await;
    let who = verify_phone(&t, BUYER).await;
    let o = orders::create_order(
        &t.ctx,
        &who,
        gift(CAFE, &["010-3333-4444", "010-5555-6666"]),
    )
    .await
    .unwrap();
    payments::confirm(&t.ctx, &who, "pk_5", &o.order_no, o.total)
        .await
        .unwrap();
    // 벤더가 계속 실패 → 8회 재시도 후 dead (BR-22)
    t.vendor.fail_next_issues(1000);
    for _ in 0..8 {
        sqlx::query("UPDATE outbox SET next_run_at = now() WHERE status = 'pending'")
            .execute(&pool)
            .await
            .unwrap();
        jobs::run_ready(&t.ctx, 50).await.unwrap();
    }
    assert_eq!(
        scalar::<i64>(
            &pool,
            "SELECT count(*) FROM coupons WHERE status = 'issue_failed'"
        )
        .await,
        2
    );
    // on_dead → refunds(issue_failed) → payment.cancel → PG 부분취소 ×2 → 주문 전액 환불
    jobs::drain(&t.ctx).await.unwrap();
    assert_eq!(
        scalar::<i64>(
            &pool,
            "SELECT count(*) FROM refunds WHERE status = 'completed'"
        )
        .await,
        2
    );
    assert_eq!(
        scalar::<String>(&pool, "SELECT status FROM orders").await,
        "refunded"
    );
    assert_eq!(
        scalar::<String>(&pool, "SELECT status FROM payments").await,
        "cancelled"
    );
    assert_eq!(
        scalar::<i64>(&pool, "SELECT sum(amount)::bigint FROM ledger_entries").await,
        0,
        "원장 합계 0"
    );
    let refund_msgs = t
        .sms
        .sent()
        .into_iter()
        .filter(|m| text(&m.body).contains("환불이 완료"))
        .count();
    assert_eq!(refund_msgs, 2, "M-08 환불 안내");
}

#[sqlx::test(migrator = "infra::db::MIGRATOR")]
async fn message_send_is_not_duplicated_after_lost_response(pool: PgPool) {
    let t = setup(pool.clone()).await;
    let who = verify_phone(&t, BUYER).await;
    let o = orders::create_order(&t.ctx, &who, gift(CAFE, &["010-3333-4444"]))
        .await
        .unwrap();
    payments::confirm(&t.ctx, &who, "pk_6", &o.order_no, o.total)
        .await
        .unwrap();
    jobs::run_ready(&t.ctx, 1).await.unwrap(); // coupon.issue만
    let before = t.sms.sent().len();
    // 발송사가 접수해 놓고 응답을 잃음 (BR-28)
    t.sms.push_fault(ErrorKind::Unknown, "TIMEOUT", true);
    loop {
        sqlx::query("UPDATE outbox SET next_run_at = now() WHERE status = 'pending'")
            .execute(&pool)
            .await
            .unwrap();
        if jobs::run_ready(&t.ctx, 50).await.unwrap() == 0 {
            break;
        }
    }
    let to_recipient = t.sms.sent()[before..]
        .iter()
        .filter(|m| m.to == "01033334444")
        .count();
    assert_eq!(to_recipient, 1, "재시도는 조회 먼저 → 한 통만");
    assert_eq!(
        scalar::<String>(
            &pool,
            "SELECT status FROM notifications WHERE template_code LIKE 'M-01-%'"
        )
        .await,
        "accepted"
    );
}

#[sqlx::test(migrator = "infra::db::MIGRATOR")]
async fn otp_rules(pool: PgPool) {
    let t = setup(pool.clone()).await;
    let p = domain::phone::Phone::parse(BUYER).unwrap();
    let s = auth::send_otp(&t.ctx, &p, OtpPurpose::Purchase)
        .await
        .unwrap();
    // 60초 안 재전송 금지 (BR-11)
    assert!(matches!(
        auth::send_otp(&t.ctx, &p, OtpPurpose::Purchase).await,
        Err(ProcessError::Rule(429, "OTP_TOO_SOON", _))
    ));
    // 5번 틀리면 무효 (BR-10)
    for _ in 0..5 {
        assert!(matches!(
            auth::verify_otp(&t.ctx, s.verification_id, "000000").await,
            Err(ProcessError::Rule(400, "OTP_INVALID", _))
        ));
    }
    let code: String = text(&t.sms.last_to(p.as_str()).unwrap().body)
        .chars()
        .filter(|c| c.is_ascii_digit())
        .collect();
    assert!(
        auth::verify_otp(&t.ctx, s.verification_id, &code)
            .await
            .is_err(),
        "5회 실패 후에는 맞는 번호도 무효"
    );
    // 만료
    sqlx::query("UPDATE phone_verifications SET created_at = now() - interval '2 min'")
        .execute(&pool)
        .await
        .unwrap();
    let s2 = auth::send_otp(&t.ctx, &p, OtpPurpose::Purchase)
        .await
        .unwrap();
    sqlx::query("UPDATE phone_verifications SET expires_at = now() - interval '1 s' WHERE id = $1")
        .bind(s2.verification_id)
        .execute(&pool)
        .await
        .unwrap();
    let code: String = text(&t.sms.last_to(p.as_str()).unwrap().body)
        .chars()
        .filter(|c| c.is_ascii_digit())
        .collect();
    assert!(matches!(
        auth::verify_otp(&t.ctx, s2.verification_id, &code).await,
        Err(ProcessError::Rule(400, "OTP_EXPIRED", _))
    ));
}
