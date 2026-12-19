//! 가맹점 사용 불가 일괄 환불 (BR-43a): 미리보기 → 신청(장수 확인) → 가맹점 정지·판매 중지 →
//! 쿠폰마다 100% PG 취소(벤더 쿠폰은 벤더 취소 먼저) → 구매자·선물 받은 분 안내, 묶음 진행 상황
use domain::order::Purpose;
use infra::crypto::Crypto;
use infra::process::admin_auth::{create_admin, AdminUser, Role};
use infra::process::admin_refunds::{self, RefundFilter};
use infra::process::auth::{self, Purpose as OtpPurpose};
use infra::process::merchant_refunds::{self as mr, RefundAllInput};
use infra::process::orders::{self, CouponItemInput, CreateOrder, RecipientInput};
use infra::process::{jobs, payments, ProcessError, Settings};
use infra::Ctx;
use integrations::messaging::{Body, MockMessenger};
use integrations::voucher::MockVendor;
use integrations::Integrations;
use sqlx::PgPool;
use std::sync::Arc;
use uuid::Uuid;

const SEED: &str = include_str!("../../../seeds/dev.sql");
const SURF: &str = "01940000-0000-7000-8004-000000000001"; // 직접 발행 45,000원, 속초 서핑 스쿨
const CAFE: &str = "01940000-0000-7000-8004-000000000003"; // 벤더 14,500원
const SURF_SCHOOL: &str = "01940000-0000-7000-8003-000000000001";
const KAYAK_CLUB: &str = "01940000-0000-7000-8003-000000000002";
const TERMS: [&str; 3] = [
    "01940000-0000-7000-8006-000000000001",
    "01940000-0000-7000-8006-000000000002",
    "01940000-0000-7000-8006-000000000003",
];
const BUYER: &str = "010-1111-2222";
const FRIEND: &str = "010-3333-4444";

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

fn code(e: ProcessError) -> &'static str {
    match e {
        ProcessError::Rule(_, c, _) => c,
        other => panic!("업무 오류가 아님: {other}"),
    }
}

fn id(s: &str) -> Uuid {
    Uuid::parse_str(s).unwrap()
}

async fn setup(pool: PgPool) -> T {
    sqlx::raw_sql(SEED).execute(&pool).await.unwrap();
    let sms = Arc::new(MockMessenger::new());
    let vendor = Arc::new(MockVendor::new());
    let ext = Integrations::builder()
        .messenger(sms.clone())
        .vendor("mock", vendor.clone())
        .build();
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

/// 구매 → 결제 → 발급. 받는 분이 없으면 나에게. 쿠폰 ID들
async fn buy(t: &T, product: &str, gift_to: &[&str]) -> Vec<Uuid> {
    let o = orders::create_order(
        &t.ctx,
        &t.hash,
        CreateOrder {
            purpose: if gift_to.is_empty() {
                Purpose::SelfUse
            } else {
                Purpose::Gift
            },
            coupon: Some(CouponItemInput {
                product_id: id(product),
                quantity: 1,
            }),
            bookings: vec![],
            recipients: gift_to
                .iter()
                .map(|p| RecipientInput {
                    name: Some("받는분".into()),
                    phone: p.to_string(),
                })
                .collect(),
            message_card: None,
            buyer_name: "김민지".into(),
            buyer_phone: BUYER.into(),
            agreed_term_ids: TERMS.iter().map(|s| id(s)).collect(),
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
    sqlx::query_as::<_, (Uuid,)>(
        "SELECT c.id FROM coupons c JOIN order_items oi ON oi.id = c.order_item_id JOIN orders o ON o.id = oi.order_id
         WHERE o.order_no = $1 ORDER BY c.id",
    )
    .bind(&o.order_no)
    .fetch_all(&t.ctx.pool)
    .await
    .unwrap()
    .into_iter()
    .map(|r| r.0)
    .collect()
}

async fn admin(t: &T, email: &str, role: Role) -> AdminUser {
    create_admin(&t.ctx, email, role).await.unwrap().user
}

async fn coupon_status(t: &T, c: Uuid) -> String {
    sqlx::query_as::<_, (String,)>("SELECT status FROM coupons WHERE id = $1")
        .bind(c)
        .fetch_one(&t.ctx.pool)
        .await
        .unwrap()
        .0
}

#[sqlx::test(migrator = "infra::db::MIGRATOR")]
async fn br43a_merchant_refund_all(pool: PgPool) {
    let t = setup(pool).await;
    let ops = admin(&t, "ops@example.com", Role::Ops).await;
    let cs = admin(&t, "cs@example.com", Role::Cs).await;

    // 직접 쿠폰: 나에게 1장, 친구에게 1장, 이미 사용한 1장 / 벤더 쿠폰을 이 가맹점에 묶어 1장
    let mine = buy(&t, SURF, &[]).await[0];
    let gift = buy(&t, SURF, &[FRIEND]).await[0];
    let used = buy(&t, SURF, &[]).await[0];
    sqlx::query("UPDATE coupons SET status = 'used', used_at = now() WHERE id = $1")
        .bind(used)
        .execute(&t.ctx.pool)
        .await
        .unwrap();
    sqlx::query("UPDATE products SET merchant_id = $1 WHERE id = $2")
        .bind(id(SURF_SCHOOL))
        .bind(id(CAFE))
        .execute(&t.ctx.pool)
        .await
        .unwrap();
    let cafe = buy(&t, CAFE, &[]).await[0];
    // 다른 가맹점 쿠폰은 건드리지 않는다
    let kayak = buy(&t, "01940000-0000-7000-8004-000000000002", &[]).await[0];

    let p = mr::preview(&t.ctx, &cs, id(SURF_SCHOOL)).await.unwrap();
    assert_eq!(
        (p.coupon_count, p.total_amount, p.vendor_coupons),
        (3, 45_000 * 2 + 14_500, 1)
    );
    assert_eq!(p.merchant.status, "active");
    assert!(p.batches.is_empty());
    let list = mr::list(&t.ctx, &cs, Some("서핑"), &Default::default())
        .await
        .unwrap()
        .items;
    assert_eq!((list.len(), list[0].active_coupons), (1, 3));

    // 권한·사유·장수 확인
    let input = |reason: &str, n: i64| RefundAllInput {
        reason: reason.into(),
        expected_count: n,
        skip_vendor_cancel: false,
    };
    assert_eq!(
        code(
            mr::refund_all(&t.ctx, &cs, id(SURF_SCHOOL), &input("폐업", 3))
                .await
                .unwrap_err()
        ),
        "FORBIDDEN"
    );
    assert_eq!(
        code(
            mr::refund_all(&t.ctx, &ops, id(SURF_SCHOOL), &input("폐", 3))
                .await
                .unwrap_err()
        ),
        "REASON_REQUIRED"
    );
    assert_eq!(
        code(
            mr::refund_all(&t.ctx, &ops, id(SURF_SCHOOL), &input("폐업 확인", 4))
                .await
                .unwrap_err()
        ),
        "COUNT_CHANGED"
    );
    assert_eq!(
        coupon_status(&t, mine).await,
        "active",
        "거절되면 아무것도 바뀌지 않는다"
    );

    let before = t.sms.sent().len();
    let b = mr::refund_all(&t.ctx, &ops, id(SURF_SCHOOL), &input("폐업 확인 (전화)", 3))
        .await
        .unwrap();
    assert_eq!(
        (b.coupon_count, b.total_amount, b.in_progress),
        (3, 104_500, 3)
    );
    assert_eq!(b.requested_by, "ops@example.com");
    let (m_status,): (String,) = sqlx::query_as("SELECT status FROM merchants WHERE id = $1")
        .bind(id(SURF_SCHOOL))
        .fetch_one(&t.ctx.pool)
        .await
        .unwrap();
    assert_eq!(m_status, "suspended");
    let (paused,): (i64,) = sqlx::query_as(
        "SELECT count(*) FROM products WHERE merchant_id = $1 AND status = 'paused'",
    )
    .bind(id(SURF_SCHOOL))
    .fetch_one(&t.ctx.pool)
    .await
    .unwrap();
    assert_eq!(paused, 2, "서핑·카페 상품 판매 중지");

    jobs::drain(&t.ctx).await.unwrap();
    for c in [mine, gift, cafe] {
        assert_eq!(coupon_status(&t, c).await, "cancelled");
    }
    assert_eq!(coupon_status(&t, used).await, "used");
    assert_eq!(coupon_status(&t, kayak).await, "active");
    let (vc,): (String,) = sqlx::query_as("SELECT vendor_cancel FROM refunds WHERE coupon_id = $1")
        .bind(cafe)
        .fetch_one(&t.ctx.pool)
        .await
        .unwrap();
    assert_eq!(vc, "succeeded", "벤더 쿠폰은 벤더 취소 후 카드 취소");
    let (ledger, recovery): (i64, i64) = sqlx::query_as(
        "SELECT COALESCE(sum(amount) FILTER (WHERE l.entry_type <> 'vendor_recovery'), 0)::bigint,
                COALESCE(sum(amount) FILTER (WHERE l.entry_type = 'vendor_recovery'), 0)::bigint
         FROM ledger_entries l JOIN refunds r ON r.id = l.refund_id WHERE r.batch_id = $1",
    )
    .bind(b.id)
    .fetch_one(&t.ctx.pool)
    .await
    .unwrap();
    assert_eq!(ledger, -104_500);
    assert_eq!(recovery, 13_000, "벤더 쿠폰 매입가 회수 (BR-93)");

    // 안내: 구매자 3건(M-08-merchant), 선물 받은 분 1건(M-11-merchant). 나에게 산 쿠폰은 구매자 안내만
    let new: Vec<(String, String)> = t.sms.sent()[before..]
        .iter()
        .map(|m| (m.to.clone(), text(&m.body)))
        .collect();
    let to_buyer = new
        .iter()
        .filter(|(to, s)| to == "01011112222" && s.contains("전액 환불했어요"))
        .count();
    assert_eq!(to_buyer, 3);
    let to_friend: Vec<&String> = new
        .iter()
        .filter(|(to, _)| to == "01033334444")
        .map(|(_, s)| s)
        .collect();
    assert_eq!(to_friend.len(), 1);
    assert!(
        to_friend[0].contains("보내신 분께 전액 환불"),
        "{}",
        to_friend[0]
    );

    // 묶음 진행 상황·필터
    let p = mr::preview(&t.ctx, &cs, id(SURF_SCHOOL)).await.unwrap();
    assert_eq!(p.coupon_count, 0);
    let b2 = &p.batches[0];
    assert_eq!(
        (
            b2.completed,
            b2.completed_amount,
            b2.in_progress,
            b2.needs_review
        ),
        (3, 104_500, 0, 0)
    );
    let rows = admin_refunds::list(
        &t.ctx,
        &cs,
        &RefundFilter {
            status: Some("all".into()),
            batch: Some(b.id),
            ..Default::default()
        },
        &Default::default(),
    )
    .await
    .unwrap()
    .items;
    assert_eq!(rows.len(), 3);
    assert!(rows
        .iter()
        .all(|r| r.kind == "merchant_unavailable" && r.refund_rate_bps == 10000));
    // 다시 신청할 것이 없다
    assert_eq!(
        code(
            mr::refund_all(&t.ctx, &ops, id(SURF_SCHOOL), &input("폐업 확인", 0))
                .await
                .unwrap_err()
        ),
        "NOTHING_TO_REFUND"
    );
    let (audits,): (i64,) = sqlx::query_as(
        "SELECT count(*) FROM admin_audit_logs WHERE action = 'refund.merchant_all' AND target_id = $1",
    )
    .bind(SURF_SCHOOL)
    .fetch_one(&t.ctx.pool)
    .await
    .unwrap();
    assert_eq!(audits, 1);
}

#[sqlx::test(migrator = "infra::db::MIGRATOR")]
async fn br43a_vendor_used_rejected_and_pending_skipped(pool: PgPool) {
    let t = setup(pool).await;
    let fin = admin(&t, "fin@example.com", Role::Finance).await;
    sqlx::query("UPDATE products SET merchant_id = $1 WHERE id = $2")
        .bind(id(KAYAK_CLUB))
        .bind(id(CAFE))
        .execute(&t.ctx.pool)
        .await
        .unwrap();
    let a = buy(&t, CAFE, &[]).await[0];
    let b = buy(&t, CAFE, &[]).await[0];
    // a는 벤더에서 이미 사용됨
    let (tr,): (String,) = sqlx::query_as("SELECT vendor_tr_id FROM coupons WHERE id = $1")
        .bind(a)
        .fetch_one(&t.ctx.pool)
        .await
        .unwrap();
    t.vendor.mark_used(&tr);
    let batch = mr::refund_all(
        &t.ctx,
        &fin,
        id(KAYAK_CLUB),
        &RefundAllInput {
            reason: "벤더 통보로 사용 불가".into(),
            expected_count: 2,
            skip_vendor_cancel: false,
        },
    )
    .await
    .unwrap();
    jobs::drain(&t.ctx).await.unwrap();
    assert_eq!(coupon_status(&t, a).await, "used");
    assert_eq!(coupon_status(&t, b).await, "cancelled");
    let p = mr::preview(&t.ctx, &fin, id(KAYAK_CLUB)).await.unwrap();
    let s = p.batches.iter().find(|x| x.id == batch.id).unwrap();
    assert_eq!((s.completed, s.rejected), (1, 1));
}

const MOCK_VENDOR: &str = "01940000-0000-7000-8002-000000000001";

fn vinput(reason: &str, n: i64, skip: bool) -> RefundAllInput {
    RefundAllInput {
        reason: reason.into(),
        expected_count: n,
        skip_vendor_cancel: skip,
    }
}

#[sqlx::test(migrator = "infra::db::MIGRATOR")]
async fn br43a_vendor_refund_all(pool: PgPool) {
    let t = setup(pool).await;
    let ops = admin(&t, "ops@example.com", Role::Ops).await;
    let a = buy(&t, CAFE, &[FRIEND]).await[0];
    let b = buy(&t, "01940000-0000-7000-8004-000000000006", &[]).await[0]; // 베이커리
    let surf = buy(&t, SURF, &[]).await[0]; // 직접 발행: 벤더 범위 밖
    let (tr,): (String,) = sqlx::query_as("SELECT vendor_tr_id FROM coupons WHERE id = $1")
        .bind(b)
        .fetch_one(&t.ctx.pool)
        .await
        .unwrap();
    t.vendor.mark_used(&tr);

    let vs = mr::vendor_list(&t.ctx, &ops).await.unwrap();
    assert_eq!((vs.len(), vs[0].active_coupons, vs[0].active), (1, 2, true));
    let p = mr::vendor_preview(&t.ctx, &ops, id(MOCK_VENDOR))
        .await
        .unwrap();
    assert_eq!(
        (p.coupon_count, p.total_amount),
        (
            2,
            14_500
                + p.products
                    .iter()
                    .find(|x| x.name.contains("식빵"))
                    .unwrap()
                    .amount
        )
    );
    assert_eq!(
        code(
            mr::vendor_refund_all(
                &t.ctx,
                &ops,
                id(MOCK_VENDOR),
                &vinput("벤더 영업 중단", 3, false)
            )
            .await
            .unwrap_err()
        ),
        "COUNT_CHANGED"
    );
    let batch = mr::vendor_refund_all(
        &t.ctx,
        &ops,
        id(MOCK_VENDOR),
        &vinput("벤더 영업 중단 통보", 2, false),
    )
    .await
    .unwrap();
    assert!(!batch.skip_vendor_cancel);
    let (active,): (bool,) = sqlx::query_as("SELECT active FROM vendors WHERE id = $1")
        .bind(id(MOCK_VENDOR))
        .fetch_one(&t.ctx.pool)
        .await
        .unwrap();
    assert!(!active, "벤더 판매 스위치를 끈다");
    let (on_sale,): (i64,) =
        sqlx::query_as("SELECT count(*) FROM products WHERE vendor_id = $1 AND status = 'on_sale'")
            .bind(id(MOCK_VENDOR))
            .fetch_one(&t.ctx.pool)
            .await
            .unwrap();
    assert_eq!(on_sale, 0);

    jobs::drain(&t.ctx).await.unwrap();
    assert_eq!(coupon_status(&t, a).await, "cancelled");
    assert_eq!(
        coupon_status(&t, b).await,
        "used",
        "벤더가 사용됨으로 답하면 거절"
    );
    assert_eq!(coupon_status(&t, surf).await, "active");
    let p = mr::vendor_preview(&t.ctx, &ops, id(MOCK_VENDOR))
        .await
        .unwrap();
    assert_eq!((p.batches[0].completed, p.batches[0].rejected), (1, 1));
    assert!(t
        .sms
        .sent()
        .iter()
        .any(|m| m.to == "01033334444" && text(&m.body).contains("보내신 분께 전액 환불")));
    let (n,): (i64,) = sqlx::query_as(
        "SELECT count(*) FROM admin_audit_logs WHERE action = 'refund.vendor_all' AND target_id = $1",
    )
    .bind(MOCK_VENDOR)
    .fetch_one(&t.ctx.pool)
    .await
    .unwrap();
    assert_eq!(n, 1);
}

#[sqlx::test(migrator = "infra::db::MIGRATOR")]
async fn br43a_vendor_insolvent_skip_pin_cancel(pool: PgPool) {
    let t = setup(pool).await;
    let ops = admin(&t, "ops@example.com", Role::Ops).await;
    let fin = admin(&t, "fin@example.com", Role::Finance).await;
    let a = buy(&t, CAFE, &[]).await[0];
    let b = buy(&t, CAFE, &[]).await[0];
    // 벤더가 사라져 사용 여부를 확인할 수 없다 (생략하면 벤더 쪽 사용 기록과 상관없이 환불된다)
    let (tr,): (String,) = sqlx::query_as("SELECT vendor_tr_id FROM coupons WHERE id = $1")
        .bind(b)
        .fetch_one(&t.ctx.pool)
        .await
        .unwrap();
    t.vendor.mark_used(&tr);

    assert_eq!(
        code(
            mr::vendor_refund_all(&t.ctx, &ops, id(MOCK_VENDOR), &vinput("벤더 도산", 2, true))
                .await
                .unwrap_err()
        ),
        "FORBIDDEN",
        "생략은 재무만"
    );
    assert_eq!(
        code(
            mr::refund_all(&t.ctx, &fin, id(SURF_SCHOOL), &vinput("폐업 확인", 0, true))
                .await
                .unwrap_err()
        ),
        "SKIP_NOT_ALLOWED"
    );
    let batch = mr::vendor_refund_all(
        &t.ctx,
        &fin,
        id(MOCK_VENDOR),
        &vinput("벤더 도산(파산 공고)", 2, true),
    )
    .await
    .unwrap();
    assert!(batch.skip_vendor_cancel);
    jobs::drain(&t.ctx).await.unwrap();
    for c in [a, b] {
        assert_eq!(coupon_status(&t, c).await, "cancelled");
    }
    let vc: Vec<(String, String)> =
        sqlx::query_as("SELECT vendor_cancel, status FROM refunds WHERE batch_id = $1")
            .bind(batch.id)
            .fetch_all(&t.ctx.pool)
            .await
            .unwrap();
    assert!(
        vc.iter().all(|(v, s)| v == "skipped" && s == "completed"),
        "{vc:?}"
    );
}
