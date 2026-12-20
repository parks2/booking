//! 가맹점 월 정산 (BR-60·61): 끝난 달만, 사용된 직접 발행 쿠폰만, 쿠폰은 한 번만, draft 재계산,
//! 정산 계좌(예금주 확인) → 확정 → 다른 재무 담당이 지급 완료 → 원장, CSV
use chrono::{DateTime, Datelike, Duration, NaiveDate, Utc};
use domain::order::Purpose;
use infra::crypto::Crypto;
use infra::process::admin_auth::{create_admin, AdminUser, Role};
use infra::process::auth::{self, Purpose as OtpPurpose};
use infra::process::orders::{self, CouponItemInput, CreateOrder};
use infra::process::paging::PageParams;
use infra::process::settlements::{self as st, SettleAccountInput, SettlementFilter};
use infra::process::{jobs, payments, ProcessError, Settings};
use infra::Ctx;
use integrations::messaging::{Body, MockMessenger};
use integrations::voucher::MockVendor;
use integrations::Integrations;
use sqlx::PgPool;
use std::sync::Arc;
use uuid::Uuid;

const SEED: &str = include_str!("../../../seeds/dev.sql");
const SURF: &str = "01940000-0000-7000-8004-000000000001"; // 속초 서핑 스쿨, 수수료 10%
const KAYAK: &str = "01940000-0000-7000-8004-000000000002"; // 협재 카약 클럽, 수수료 12%
const CAFE: &str = "01940000-0000-7000-8004-000000000003"; // 벤더
const SURF_SCHOOL: &str = "01940000-0000-7000-8003-000000000001";
const KAYAK_CLUB: &str = "01940000-0000-7000-8003-000000000002";
const TERMS: [&str; 3] = [
    "01940000-0000-7000-8006-000000000001",
    "01940000-0000-7000-8006-000000000002",
    "01940000-0000-7000-8006-000000000003",
];
const BUYER: &str = "010-1111-2222";

struct T {
    ctx: Ctx,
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
    let ext = Integrations::builder()
        .messenger(sms.clone())
        .vendor("mock", Arc::new(MockVendor::new()))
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
    T { ctx, hash }
}

async fn buy(t: &T, product: &str) -> Uuid {
    let o = orders::create_order(
        &t.ctx,
        &t.hash,
        CreateOrder {
            purpose: Purpose::SelfUse,
            coupon: Some(CouponItemInput {
                product_id: id(product),
                quantity: 1,
            }),
            bookings: vec![],
            recipients: vec![],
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
        "SELECT c.id FROM coupons c JOIN order_items oi ON oi.id = c.order_item_id JOIN orders o ON o.id = oi.order_id WHERE o.order_no = $1",
    )
    .bind(&o.order_no)
    .fetch_one(&t.ctx.pool)
    .await
    .unwrap()
    .0
}

async fn use_at(t: &T, c: Uuid, at: DateTime<Utc>) {
    sqlx::query("UPDATE coupons SET status = 'used', used_at = $2 WHERE id = $1")
        .bind(c)
        .bind(at)
        .execute(&t.ctx.pool)
        .await
        .unwrap();
}

async fn unit_price(t: &T, product: &str) -> i64 {
    sqlx::query_as::<_, (i64,)>("SELECT sale_price FROM products WHERE id = $1")
        .bind(id(product))
        .fetch_one(&t.ctx.pool)
        .await
        .unwrap()
        .0
}

async fn admin(t: &T, email: &str, role: Role) -> AdminUser {
    create_admin(&t.ctx, email, role).await.unwrap().user
}

/// 지난달 (KST) "YYYY-MM"과 첫날·마지막 날
fn last_month(now: DateTime<Utc>) -> (String, NaiveDate, NaiveDate) {
    let today = domain::time::kst_date(now);
    let this_start = today.with_day(1).unwrap();
    let end = this_start - Duration::days(1);
    let start = end.with_day(1).unwrap();
    (start.format("%Y-%m").to_string(), start, end)
}

/// KST 날짜·시각 → UTC
fn kst(d: NaiveDate, h: u32) -> DateTime<Utc> {
    (d.and_hms_opt(h, 0, 0).unwrap() - Duration::hours(9)).and_utc()
}

#[sqlx::test(migrator = "infra::db::MIGRATOR")]
async fn br60_monthly_settlement_flow(pool: PgPool) {
    let t = setup(pool).await;
    let ops = admin(&t, "ops@example.com", Role::Ops).await;
    let fin1 = admin(&t, "fin1@example.com", Role::Finance).await;
    let fin2 = admin(&t, "fin2@example.com", Role::Finance).await;
    let now = Utc::now();
    let (month, start, end) = last_month(now);
    let surf_price = unit_price(&t, SURF).await;
    let kayak_price = unit_price(&t, KAYAK).await;

    let s1 = buy(&t, SURF).await;
    let s2 = buy(&t, SURF).await;
    let s3 = buy(&t, SURF).await;
    let k1 = buy(&t, KAYAK).await;
    let cafe = buy(&t, CAFE).await;
    let this_month = buy(&t, SURF).await;
    let _unused = buy(&t, SURF).await;
    use_at(&t, s1, kst(start, 0)).await; // 첫날 0시(KST) 포함
    use_at(&t, s2, kst(end, 23)).await; // 마지막 날 23시 포함
    use_at(&t, k1, kst(start + Duration::days(3), 12)).await;
    use_at(&t, cafe, kst(start + Duration::days(3), 12)).await; // 벤더 쿠폰은 제외
    use_at(&t, this_month, kst(end + Duration::days(1), 0)).await; // 다음 달 0시는 제외

    // 권한·월 검사
    assert_eq!(
        code(st::generate(&t.ctx, &ops, &month, now).await.unwrap_err()),
        "FORBIDDEN"
    );
    assert_eq!(
        code(
            st::generate(&t.ctx, &fin1, "2026-13", now)
                .await
                .unwrap_err()
        ),
        "INVALID_MONTH"
    );
    let this = domain::time::kst_date(now).format("%Y-%m").to_string();
    assert_eq!(
        code(st::generate(&t.ctx, &fin1, &this, now).await.unwrap_err()),
        "MONTH_NOT_CLOSED"
    );

    let g = st::generate(&t.ctx, &fin1, &month, now).await.unwrap();
    assert_eq!((g.created, g.regenerated, g.locked), (2, 0, 0));
    let surf = g
        .settlements
        .iter()
        .find(|s| s.merchant_id == id(SURF_SCHOOL))
        .unwrap();
    assert_eq!(
        (
            surf.used_count,
            surf.gross_amount,
            surf.commission_bps,
            surf.commission,
            surf.payout_amount
        ),
        (
            2,
            surf_price * 2,
            1000,
            surf_price * 2 / 10,
            surf_price * 2 - surf_price * 2 / 10
        )
    );
    assert_eq!(
        (surf.period_start, surf.period_end, surf.status.as_str()),
        (start, end, "draft")
    );
    let kayak = g
        .settlements
        .iter()
        .find(|s| s.merchant_id == id(KAYAK_CLUB))
        .unwrap();
    assert_eq!(
        (kayak.gross_amount, kayak.commission),
        (kayak_price, kayak_price * 1200 / 10_000)
    );
    let d = st::detail(&t.ctx, &ops, surf.id).await.unwrap();
    assert_eq!(
        d.items.iter().map(|i| i.commission).sum::<i64>(),
        surf.commission
    );
    assert!(!d.items.iter().any(|i| i.coupon_id == Some(this_month)));

    // 한 장 더 사용 확인 → draft 다시 계산
    use_at(&t, s3, kst(start + Duration::days(10), 15)).await;
    let g = st::generate(&t.ctx, &fin1, &month, now).await.unwrap();
    assert_eq!((g.created, g.regenerated), (0, 2));
    let surf = g
        .settlements
        .iter()
        .find(|s| s.merchant_id == id(SURF_SCHOOL))
        .unwrap()
        .clone();
    assert_eq!(surf.used_count, 3);

    // 확정: 정산 계좌가 있어야
    assert_eq!(
        code(st::confirm(&t.ctx, &fin1, surf.id).await.unwrap_err()),
        "NO_SETTLE_ACCOUNT"
    );
    let acct = |account: &str| SettleAccountInput {
        bank_code: "004".into(),
        account: account.into(),
        holder: "속초 서핑 스쿨".into(),
        manual_confirmed: false,
    };
    assert_eq!(
        code(
            st::set_settle_account(&t.ctx, &ops, id(SURF_SCHOOL), &acct("110-1234-5678"))
                .await
                .unwrap_err()
        ),
        "FORBIDDEN"
    );
    assert_eq!(
        code(
            st::set_settle_account(&t.ctx, &fin1, id(SURF_SCHOOL), &acct("110-1234-0000"))
                .await
                .unwrap_err()
        ),
        "HOLDER_MISMATCH"
    );
    assert_eq!(
        code(
            st::set_settle_account(&t.ctx, &fin1, id(SURF_SCHOOL), &acct("110-1234-9999"))
                .await
                .unwrap_err()
        ),
        "ACCOUNT_NOT_FOUND"
    );
    let v = st::set_settle_account(&t.ctx, &fin2, id(SURF_SCHOOL), &acct("110-1234-5678"))
        .await
        .unwrap();
    assert_eq!(
        (
            v.bank_name.as_str(),
            v.account_masked.as_str(),
            v.changed_by.as_deref()
        ),
        ("KB국민은행", "*******5678", Some("fin2@example.com"))
    );
    // 계좌를 바꾼 사람은 24시간 동안 확정하지 못한다 (다른 재무가 확인하고 확정). 작성 중 정산에 최근 변경이 보인다
    assert_eq!(
        code(st::confirm(&t.ctx, &fin2, surf.id).await.unwrap_err()),
        "ACCOUNT_CHANGED_BY_SELF"
    );
    let d = st::detail(&t.ctx, &ops, surf.id).await.unwrap();
    assert_eq!(
        d.summary.account_changed_by.as_deref(),
        Some("fin2@example.com")
    );
    assert!(d.summary.account_changed_at.is_some());
    let c = st::confirm(&t.ctx, &fin1, surf.id).await.unwrap();
    assert_eq!(c.summary.status, "confirmed");
    assert_eq!(c.summary.confirmed_by.as_deref(), Some("fin1@example.com"));
    assert_eq!(c.summary.account_masked.as_deref(), Some("*******5678"));
    assert_eq!(
        code(st::confirm(&t.ctx, &fin1, surf.id).await.unwrap_err()),
        "SETTLEMENT_STATE"
    );

    // 이체 목록: 확정분만, 계좌 원문
    let (_, csv) = st::transfers_csv(&t.ctx, &fin2, &month).await.unwrap();
    assert!(
        csv.contains("속초 서핑 스쿨") && csv.contains("11012345678") && !csv.contains("협재"),
        "{csv}"
    );
    assert_eq!(
        code(st::transfers_csv(&t.ctx, &ops, &month).await.unwrap_err()),
        "FORBIDDEN"
    );
    // 확정 뒤 가맹점 계좌를 바꿔도 이체 목록은 확정 때 계좌 그대로
    st::set_settle_account(&t.ctx, &fin1, id(SURF_SCHOOL), &acct("220-9876-5432"))
        .await
        .unwrap();
    let (_, csv) = st::transfers_csv(&t.ctx, &fin2, &month).await.unwrap();
    assert!(
        csv.contains("11012345678") && !csv.contains("22098765432"),
        "{csv}"
    );

    // 지급 완료: 확정한 사람은 못 한다
    assert_eq!(
        code(st::mark_paid(&t.ctx, &fin1, surf.id).await.unwrap_err()),
        "SAME_ADMIN"
    );
    let p = st::mark_paid(&t.ctx, &fin2, surf.id).await.unwrap();
    assert_eq!(
        (p.summary.status.as_str(), p.summary.paid_by.as_deref()),
        ("paid", Some("fin2@example.com"))
    );
    let (ledger,): (i64,) = sqlx::query_as(
        "SELECT COALESCE(sum(amount), 0)::bigint FROM ledger_entries WHERE settlement_id = $1 AND entry_type = 'merchant_payout'",
    )
    .bind(surf.id)
    .fetch_one(&t.ctx.pool)
    .await
    .unwrap();
    assert_eq!(ledger, -surf.payout_amount);

    // 확정·지급된 가맹점은 다시 만들어도 그대로. 늦게 사용 확인된 쿠폰은 그 달에 들어가지 않고 다음 정산으로 이월
    let late = buy(&t, SURF).await;
    use_at(&t, late, kst(start + Duration::days(20), 9)).await;
    let g = st::generate(&t.ctx, &fin1, &month, now).await.unwrap();
    assert_eq!(
        (g.created, g.regenerated, g.locked, g.carried_over),
        (0, 1, 1, 0)
    );
    let (in_items,): (i64,) =
        sqlx::query_as("SELECT count(*) FROM merchant_settlement_items WHERE coupon_id = $1")
            .bind(late)
            .fetch_one(&t.ctx.pool)
            .await
            .unwrap();
    assert_eq!(in_items, 0);

    // 목록·명세 CSV
    let month_filter = SettlementFilter {
        month: Some(month.clone()),
        ..Default::default()
    };
    let all = st::list(&t.ctx, &ops, &month_filter, &Default::default())
        .await
        .unwrap();
    assert_eq!((all.items.len(), all.total), (2, 2));
    // 한 쪽에 1건씩 나눠도 합계는 조건 전체
    let one = st::list(
        &t.ctx,
        &ops,
        &month_filter,
        &PageParams {
            page: Some(2),
            size: Some(1),
        },
    )
    .await
    .unwrap();
    assert_eq!((one.items.len(), one.total, one.page), (1, 2, 2));
    assert_eq!(
        (one.gross_amount, one.commission, one.payout_amount),
        (
            all.items.iter().map(|s| s.gross_amount).sum::<i64>(),
            all.items.iter().map(|s| s.commission).sum::<i64>(),
            all.items.iter().map(|s| s.payout_amount).sum::<i64>()
        )
    );
    assert_eq!(one.items[0].id, all.items[1].id);
    let paid = st::list(
        &t.ctx,
        &ops,
        &SettlementFilter {
            status: Some("paid".into()),
            ..Default::default()
        },
        &Default::default(),
    )
    .await
    .unwrap();
    assert_eq!(paid.items.len(), 1);
    let (name, csv) = st::items_csv(&t.ctx, &ops, surf.id).await.unwrap();
    assert!(name.starts_with(&format!("settlement-{month}")), "{name}");
    assert_eq!(csv.lines().count(), 1 + 1 + 3 + 1, "{csv}");
    assert!(
        csv.contains(&format!("합계,3건,,{},", surf_price * 3)),
        "{csv}"
    );

    let (audits,): (Vec<String>,) = sqlx::query_as(
        "SELECT array_agg(DISTINCT action) FROM admin_audit_logs WHERE action LIKE 'settlement.%' OR action = 'merchant.settle_account'",
    )
    .fetch_one(&t.ctx.pool)
    .await
    .unwrap();
    for a in [
        "settlement.generate",
        "settlement.confirm",
        "settlement.paid",
        "settlement.export_transfers",
        "merchant.settle_account",
    ] {
        assert!(audits.contains(&a.to_string()), "{a} 없음: {audits:?}");
    }

    // 이월: 이번 달이 끝난 뒤 이번 달 정산을 만들면, 늦게 확인된 지난달 서핑 쿠폰(지난달 정산 확정)이 들어간다.
    // 카약은 지난달 정산이 아직 작성 중이라 이월하지 않고, 지난달을 다시 만들 때 들어간다
    let k_late = buy(&t, KAYAK).await;
    use_at(&t, k_late, kst(start + Duration::days(25), 9)).await;
    let this_start = end + Duration::days(1);
    let next_start = (this_start + Duration::days(32)).with_day(1).unwrap();
    let later = kst(next_start, 12);
    let g2 = st::generate(&t.ctx, &fin1, &this, later).await.unwrap();
    assert_eq!((g2.created, g2.carried_over), (1, 1), "{g2:?}");
    let next = &g2.settlements[0];
    assert_eq!(
        (next.merchant_id, next.used_count, next.carried_count),
        (id(SURF_SCHOOL), 2, 1)
    );
    let d = st::detail(&t.ctx, &ops, next.id).await.unwrap();
    let flags: Vec<(Uuid, bool)> = d
        .items
        .iter()
        .map(|i| (i.coupon_id.unwrap(), i.carried_over))
        .collect();
    assert_eq!(flags, vec![(late, true), (this_month, false)]);
    let (_, csv2) = st::items_csv(&t.ctx, &ops, next.id).await.unwrap();
    assert!(
        csv2.contains(&format!("이월({month} 사용, 늦게 확인)")),
        "{csv2}"
    );
    assert!(csv2.contains("이월 1건 포함"), "{csv2}");
    let (k_in,): (i64,) =
        sqlx::query_as("SELECT count(*) FROM merchant_settlement_items WHERE coupon_id = $1")
            .bind(k_late)
            .fetch_one(&t.ctx.pool)
            .await
            .unwrap();
    assert_eq!(k_in, 0);
    let g3 = st::generate(&t.ctx, &fin1, &month, later).await.unwrap();
    assert_eq!((g3.regenerated, g3.locked, g3.carried_over), (1, 0, 0));
    let kayak = g3
        .settlements
        .iter()
        .find(|s| s.merchant_id == id(KAYAK_CLUB))
        .unwrap();
    assert_eq!(kayak.used_count, 2);
    // 다시 만들어도 같은 쿠폰을 두 번 넣지 않는다
    let g4 = st::generate(&t.ctx, &fin1, &this, later).await.unwrap();
    assert_eq!((g4.regenerated, g4.carried_over), (1, 1));
}
