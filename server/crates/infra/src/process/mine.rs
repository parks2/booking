//! 휴대폰 번호로 보는 내 주문·내 이용권 (가입 없이, 인증한 번호 기준. BR-12)
//! - 주문 조회: 내가 **산** 주문 (orders.buyer_phone_hash)
//! - 내 이용권: 내가 **받은** 쿠폰 (order_recipients.phone_hash) + 내가 예약자·투숙객인 예약
//!
//! 선물한 쿠폰의 링크 토큰은 구매자에게 주지 않는다: 쿠폰 코드는 받는 분 것이다 (R-02).
use super::{Ctx, PResult};
use chrono::{DateTime, NaiveDate, Utc};
use serde::Serialize;
use uuid::Uuid;

/// 목록 한 번에 보여 주는 개수. 더 오래된 건 고객센터 (1단계)
pub const LIST_LIMIT: i64 = 50;

#[derive(Debug, Clone, Serialize, sqlx::FromRow, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct OrderSummary {
    pub order_no: String,
    pub status: String,
    pub purpose: String,
    /// "서핑 입문 강습 외 1건"
    pub title: String,
    pub total: i64,
    pub refunded_total: i64,
    pub coupon_count: i64,
    pub booking_count: i64,
    pub recipient_count: i64,
    pub created_at: DateTime<Utc>,
}

/// 내가 산 주문. 결제하지 않고 끝난 주문(expired)은 빼고, 결제 기다리는 주문은 기한 안일 때만
pub async fn orders(ctx: &Ctx, phone_hash: &[u8]) -> PResult<Vec<OrderSummary>> {
    Ok(sqlx::query_as(
        "SELECT o.order_no, o.status, o.purpose,
                CASE WHEN n.cnt > 1 THEN n.first_name || ' 외 ' || (n.cnt - 1) || '건' ELSE n.first_name END AS title,
                o.total, o.refunded_total,
                (SELECT count(*) FROM coupons c JOIN order_items i ON i.id = c.order_item_id WHERE i.order_id = o.id) AS coupon_count,
                (SELECT count(*) FROM bookings b WHERE b.order_id = o.id) AS booking_count,
                (SELECT count(*) FROM order_recipients r WHERE r.order_id = o.id) AS recipient_count,
                o.created_at
         FROM orders o
         CROSS JOIN LATERAL (
           SELECT count(*) AS cnt,
                  (array_agg(product_name ORDER BY (item_type <> 'coupon'), id))[1] AS first_name
           FROM order_items WHERE order_id = o.id
         ) n
         WHERE o.buyer_phone_hash = $1
           AND o.status <> 'expired'
           AND (o.status <> 'pending_payment' OR o.payment_due_at > now())
         ORDER BY o.created_at DESC LIMIT $2",
    )
    .bind(phone_hash)
    .bind(LIST_LIMIT)
    .fetch_all(&ctx.pool)
    .await?)
}

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct TripCoupon {
    pub coupon_id: Uuid,
    pub status: String,
    pub product_name: String,
    pub brand: String,
    pub image_url: Option<String>,
    pub valid_until: NaiveDate,
    /// 받는 분 쿠폰 페이지 `/g/{token}` 토큰. 발급 전·취소·재발급으로 막힌 링크면 없다
    pub link_token: Option<String>,
    /// 선물이면 보낸 사람 이름 (메시지 카드)
    pub sender_name: Option<String>,
    /// 내가 산 쿠폰이면 주문번호 (청약철회는 구매자만, BR-40)
    pub order_no: Option<String>,
    pub received_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct TripBooking {
    pub booking_no: String,
    pub kind: String,
    pub status: String,
    pub item_name: String,
    pub option_name: String,
    pub start_at: DateTime<Utc>,
    pub end_at: DateTime<Utc>,
    pub amount: i64,
    pub free_cancel_until: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Trips {
    pub coupons: Vec<TripCoupon>,
    pub bookings: Vec<TripBooking>,
    pub server_time: DateTime<Utc>,
}

type CouponRow = (
    Uuid,
    String,
    String,
    String,
    Option<String>,
    NaiveDate,
    i16,
    Option<String>,
    Option<String>,
    String,
    Vec<u8>,
    DateTime<Utc>,
);

pub async fn trips(ctx: &Ctx, phone_hash: &[u8]) -> PResult<Trips> {
    let rows: Vec<CouponRow> = sqlx::query_as(
        "SELECT c.id, c.status, p.name, p.brand, p.image_url, c.valid_until, c.token_version, c.token_revoked_reason,
                CASE WHEN o.purpose = 'gift' THEN m.sender_name END, o.order_no, o.buyer_phone_hash,
                COALESCE(c.delivered_at, c.issued_at, c.created_at)
         FROM coupons c
         JOIN order_recipients r ON r.id = c.recipient_id
         JOIN orders o ON o.id = r.order_id
         JOIN products p ON p.id = c.product_id
         LEFT JOIN message_cards m ON m.order_id = o.id
         WHERE r.phone_hash = $1 AND c.status <> 'issue_failed'
         ORDER BY (c.status = 'active') DESC, c.valid_until, c.created_at DESC
         LIMIT $2",
    )
    .bind(phone_hash)
    .bind(LIST_LIMIT)
    .fetch_all(&ctx.pool)
    .await?;
    let coupons = rows
        .into_iter()
        .map(
            |(id, status, name, brand, image, until, ver, revoked, sender, order_no, buyer, at)| {
                // 쿠폰 페이지가 410을 줄 상태면 링크를 내주지 않는다 (coupon_page::page와 같은 기준)
                let linkable = revoked.is_none()
                    && !matches!(
                        status.as_str(),
                        "issuing" | "cancelled" | "refunded" | "issue_failed"
                    );
                TripCoupon {
                    coupon_id: id,
                    link_token: linkable.then(|| ctx.crypto.link_token(id, ver)),
                    status,
                    product_name: name,
                    brand,
                    image_url: super::media::display_url(ctx, image),
                    valid_until: until,
                    sender_name: sender,
                    order_no: (buyer.as_slice() == phone_hash).then_some(order_no),
                    received_at: at,
                }
            },
        )
        .collect();

    let bookings: Vec<TripBooking> = sqlx::query_as(
        "SELECT b.booking_no, b.kind, b.status, b.item_name, b.option_name, b.start_at, b.end_at, b.amount, b.free_cancel_until
         FROM bookings b JOIN orders o ON o.id = b.order_id
         WHERE (b.guest_phone_hash = $1 OR o.buyer_phone_hash = $1)
           AND b.status NOT IN ('pending_payment','expired')
         ORDER BY (b.end_at > now()) DESC,
                  CASE WHEN b.end_at > now() THEN b.start_at END ASC,
                  b.start_at DESC
         LIMIT $2",
    )
    .bind(phone_hash)
    .bind(LIST_LIMIT)
    .fetch_all(&ctx.pool)
    .await?;

    Ok(Trips {
        coupons,
        bookings,
        server_time: Utc::now(),
    })
}
