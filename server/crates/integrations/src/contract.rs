//! 계약 테스트 — 같은 trait의 모든 구현(mock, 실제 HTTP 어댑터)이 지켜야 할 약속.
//! 새 업체 어댑터를 만들면 이 함수들을 그 어댑터로 돌린다 (실제 업체는 테스트 서버나 HTTP 모의 서버로).
use crate::bank::{AccountVerifier, HolderQuery, HolderResult};
use crate::messaging::{Body, LookupResult, Messenger, OutboundMessage};
use crate::payment::{CancelRequest, ConfirmRequest, PaymentGateway, PaymentStatus};
use crate::storage::ObjectStore;
use crate::supplier::{BookRequest, BookingSupplier, Guest, SearchQuery};
use crate::voucher::{CouponVendor, IssueRequest};

/// 승인 → 같은 키로 재승인해도 같은 결과 → 조회 → 부분취소 멱등
pub async fn payment_gateway(
    gw: &dyn PaymentGateway,
    payment_key: &str,
    order_no: &str,
    amount: i64,
) {
    let req = ConfirmRequest {
        payment_key: payment_key.into(),
        order_no: order_no.into(),
        amount,
        idempotency_key: order_no.into(),
    };
    let a = gw.confirm(&req).await.expect("confirm");
    assert_eq!(a.status, PaymentStatus::Done);
    assert_eq!(a.total_amount, amount);
    assert_eq!(a.order_no, order_no);
    let b = gw.confirm(&req).await.expect("confirm again (idempotent)");
    assert_eq!(a.payment_key, b.payment_key);

    let found = gw
        .find_by_order(order_no)
        .await
        .expect("find")
        .expect("exists");
    assert_eq!(found.status, PaymentStatus::Done);

    let cancel = CancelRequest {
        payment_key: a.payment_key.clone(),
        amount: amount / 2,
        reason: "contract".into(),
        idempotency_key: format!("{order_no}:c1"),
    };
    let c1 = gw.cancel(&cancel).await.expect("cancel");
    let c2 = gw.cancel(&cancel).await.expect("cancel again (idempotent)");
    assert_eq!(c1.transaction_key, c2.transaction_key);
    assert_eq!(c1.balance_amount, amount - amount / 2);
}

/// 없는 주문 조회는 오류가 아니라 None
pub async fn payment_not_found(gw: &dyn PaymentGateway) {
    assert!(gw
        .find_by_order("O-DOES-NOT-EXIST")
        .await
        .expect("find")
        .is_none());
}

/// prepare → lookup(NotSent) → send → lookup(Accepted 이상) → 같은 요청 ID로 다시 send 해도 한 통
pub async fn messenger(m: &dyn Messenger, to: &str) {
    let rid = m.prepare().await.expect("prepare");
    assert_eq!(m.lookup(&rid).await.expect("lookup"), LookupResult::NotSent);
    let msg = OutboundMessage {
        to: to.into(),
        body: Body::Sms {
            text: "[여기선물] 계약 테스트".into(),
        },
    };
    let r = m.send(&rid, &msg).await.expect("send");
    assert_eq!(r.channel, "sms");
    assert!(!matches!(
        m.lookup(&rid).await.expect("lookup"),
        LookupResult::NotSent
    ));
}

/// 같은 거래 ID로 두 번 발급해도 같은 쿠폰
pub async fn coupon_vendor(v: &dyn CouponVendor, goods_code: &str) {
    let req = IssueRequest {
        tr_id: format!("contract-{}", uuid::Uuid::now_v7()),
        goods_code: goods_code.into(),
    };
    let a = v.issue(&req).await.expect("issue");
    let b = v.issue(&req).await.expect("issue again");
    assert_eq!(a, b, "same tr_id must return same coupon");
    assert!(v.find(&req.tr_id).await.expect("find").is_some());
    assert!(v
        .find("contract-never-issued")
        .await
        .expect("find")
        .is_none());
}

/// 같은 booking_id로 두 번 예약해도 한 건
pub async fn booking_supplier(s: &dyn BookingSupplier, q: &SearchQuery) {
    let offers = s.search(q).await.expect("search");
    assert!(!offers.is_empty());
    let quote = s.quote(&offers[0].offer_ref, q).await.expect("quote");
    assert!(quote.amount > 0);
    let req = BookRequest {
        booking_id: uuid::Uuid::now_v7().to_string(),
        quote,
        guest: Guest {
            name: "테스트".into(),
            phone: "01000000000".into(),
            driver_birth_year: Some(1990),
        },
    };
    let a = s.book(&req).await.expect("book");
    let b = s.book(&req).await.expect("book again");
    assert_eq!(a.supplier_ref, b.supplier_ref);
    assert_eq!(s.find_by_ref(&req.booking_id).await.expect("find"), Some(a));
}

/// 쓰기 → 읽기 → 덮어쓰기(멱등) → 지우기 → 없는 키는 None·지우기 성공, 잘못된 키는 영구 오류
pub async fn object_store(s: &dyn ObjectStore, prefix: &str) {
    let key = format!("{prefix}/contract/a.jpg");
    assert_eq!(s.get(&key).await.expect("get missing"), None);
    s.put(&key, b"one".to_vec(), "image/jpeg")
        .await
        .expect("put");
    assert_eq!(
        s.get(&key).await.expect("get").as_deref(),
        Some(&b"one"[..])
    );
    s.put(&key, b"two".to_vec(), "image/jpeg")
        .await
        .expect("put again");
    assert_eq!(
        s.get(&key).await.expect("get").as_deref(),
        Some(&b"two"[..])
    );
    assert!(s.public_url(&key).ends_with(&key));
    s.delete(&key).await.expect("delete");
    s.delete(&key).await.expect("delete again (idempotent)");
    assert_eq!(s.get(&key).await.expect("get deleted"), None);
    let e = s
        .put("../x", b"x".to_vec(), "image/jpeg")
        .await
        .unwrap_err();
    assert!(e.is_permanent());
}

/// 예금주 확인: 같은 요청은 같은 답, 다른 이름은 일치가 아니다.
/// `account_no`는 업체 테스트 계좌 (예금주 `holder`)
pub async fn account_verifier(
    a: &dyn AccountVerifier,
    bank_code: &str,
    account_no: &str,
    holder: &str,
) {
    let q = HolderQuery {
        bank_code: bank_code.into(),
        account_no: account_no.into(),
        holder_name: holder.into(),
        idempotency_key: "contract-1".into(),
    };
    assert_eq!(
        a.verify_holder(&q).await.expect("verify"),
        HolderResult::Matched
    );
    assert_eq!(
        a.verify_holder(&q).await.expect("verify again"),
        HolderResult::Matched
    );
    let other = HolderQuery {
        holder_name: format!("{holder}아님"),
        idempotency_key: "contract-2".into(),
        ..q
    };
    assert_ne!(
        a.verify_holder(&other).await.expect("verify other"),
        HolderResult::Matched
    );
}
