//! 주문 생성 (05-api §2.3 POST /orders, 시퀀스 S1·S10 앞부분)
//! 검증: BR-01·02(받는 분·수량), BR-06(필수 약관), BR-09(비회원 한도), 판매 상태, 직접 상품 재고(BR-04)
//! 예약 품목: 유효한 견적(BR-82), 선물 불가(BR-88), 쿠폰과 혼합(BR-89), 여행 약관·제3자 제공 동의(BR-94)
use super::bookings::{self, BookingItemInput};
use super::{Ctx, PResult, ProcessError};
use chrono::{DateTime, Utc};
use domain::order::{check_guest_limit, coupon_count, GuestLimits, OrderShapeError, Purpose};
use domain::phone::Phone;
use sqlx::{Acquire, Postgres, Transaction};
use uuid::Uuid;

#[derive(Debug, Clone)]
pub struct RecipientInput {
    pub name: Option<String>,
    pub phone: String,
}

#[derive(Debug, Clone)]
pub struct MessageCardInput {
    pub template_code: String,
    pub sender_name: String,
    pub message: String,
}

#[derive(Debug, Clone)]
pub struct CouponItemInput {
    pub product_id: Uuid,
    pub quantity: i32,
}

#[derive(Debug, Clone)]
pub struct CreateOrder {
    pub purpose: Purpose,
    /// 1단계: 쿠폰 상품은 주문당 1종
    pub coupon: Option<CouponItemInput>,
    /// 예약 품목 (숙소·렌터카, 최대 3건)
    pub bookings: Vec<BookingItemInput>,
    pub recipients: Vec<RecipientInput>,
    pub message_card: Option<MessageCardInput>,
    pub buyer_name: String,
    pub buyer_phone: String,
    pub agreed_term_ids: Vec<Uuid>,
}

#[derive(Debug, Clone)]
pub struct OrderCreated {
    pub order_id: Uuid,
    pub order_no: String,
    pub subtotal: i64,
    pub discount: i64,
    pub total: i64,
    pub payment_due_at: DateTime<Utc>,
    pub order_name: String,
}

/// 모든 주문에 필요한 약관 종류
pub const BASE_TERM_KINDS: &[&str] = &["service", "privacy"];
/// 쿠폰이 있으면 추가
pub const COUPON_TERM_KINDS: &[&str] = &["refund"];
/// 예약이 있으면 추가 (BR-94)
pub const BOOKING_TERM_KINDS: &[&str] = &["travel_terms", "privacy_third_party"];

fn shape_error(e: OrderShapeError) -> ProcessError {
    let code = match e {
        OrderShapeError::RecipientCount => "RECIPIENT_COUNT",
        OrderShapeError::DuplicateRecipient => "DUPLICATE_RECIPIENT",
        OrderShapeError::SelfQuantity | OrderShapeError::MaxPerOrder(_) => "QUANTITY",
        OrderShapeError::GuestPerOrderLimit(_) | OrderShapeError::GuestDailyLimit(_) => {
            "GUEST_LIMIT_EXCEEDED"
        }
    };
    let status = if code == "GUEST_LIMIT_EXCEEDED" {
        409
    } else {
        400
    };
    ProcessError::rule(status, code, e.to_string())
}

#[derive(sqlx::FromRow)]
struct ProductRow {
    source: String,
    name: String,
    brand: String,
    sale_price: i64,
    valid_days: i32,
    max_per_order: Option<i32>,
}

/// `principal_phone_hash`: 게스트 토큰의 번호. 구매자 번호와 같아야 한다 (BR-12)
pub async fn create_order(
    ctx: &Ctx,
    principal_phone_hash: &[u8],
    req: CreateOrder,
) -> PResult<OrderCreated> {
    if req.coupon.is_none() && req.bookings.is_empty() {
        return Err(ProcessError::rule(400, "EMPTY_ORDER", "담은 상품이 없어요"));
    }
    if req.bookings.len() > 3 {
        return Err(ProcessError::rule(
            400,
            "TOO_MANY_BOOKINGS",
            "예약은 주문당 3건까지예요",
        ));
    }
    if req.purpose == Purpose::Gift && !req.bookings.is_empty() {
        return Err(ProcessError::rule(
            422,
            "GIFT_NOT_ALLOWED",
            "예약은 선물할 수 없어요",
        ));
    }
    if req.purpose == Purpose::Gift && req.coupon.is_none() {
        return Err(ProcessError::rule(
            400,
            "EMPTY_ORDER",
            "선물할 쿠폰을 담아 주세요",
        ));
    }
    let buyer = Phone::parse(&req.buyer_phone)
        .map_err(|e| ProcessError::rule(400, "INVALID_PHONE", e.to_string()))?;
    let buyer_hash = ctx.crypto.hash(buyer.as_str());
    if buyer_hash != principal_phone_hash {
        return Err(ProcessError::rule(
            403,
            "BUYER_MISMATCH",
            "인증한 번호와 구매자 번호가 달라요",
        ));
    }
    let buyer_name = req.buyer_name.trim();
    if buyer_name.is_empty() || buyer_name.chars().count() > 20 {
        return Err(ProcessError::rule(
            400,
            "BUYER_NAME",
            "구매자 이름을 확인해 주세요",
        ));
    }
    let recipients: Vec<(Option<String>, Phone)> = match req.purpose {
        Purpose::Gift => req
            .recipients
            .iter()
            .map(|r| {
                Phone::parse(&r.phone)
                    .map(|p| {
                        (
                            r.name
                                .as_ref()
                                .map(|n| n.trim().to_string())
                                .filter(|n| !n.is_empty()),
                            p,
                        )
                    })
                    .map_err(|_| {
                        ProcessError::rule(
                            400,
                            "INVALID_PHONE",
                            format!(
                                "받는 분 번호를 확인해 주세요: {}",
                                r.phone.chars().take(3).collect::<String>()
                            ),
                        )
                    })
            })
            .collect::<PResult<_>>()?,
        // 나에게 구매: 구매자가 받는 분
        Purpose::SelfUse => vec![(Some(buyer_name.to_string()), buyer.clone())],
    };
    if let (Purpose::Gift, Some(card)) = (req.purpose, &req.message_card) {
        if card.sender_name.chars().count() > 20 || card.message.chars().count() > 200 {
            return Err(ProcessError::rule(
                400,
                "MESSAGE_CARD",
                "카드는 보내는 사람 20자, 메시지 200자까지예요",
            ));
        }
        super::banned_words::check_customer(ctx, &[&card.sender_name, &card.message]).await?;
    }

    let mut tx = ctx.pool.begin().await?;
    let coupon = match &req.coupon {
        Some(c) => {
            let product: ProductRow = sqlx::query_as(
                "SELECT source, name, brand, sale_price, valid_days, max_per_order FROM products
                 WHERE id = $1 AND status = 'on_sale'
                   AND (sale_starts_at IS NULL OR sale_starts_at <= now()) AND (sale_ends_at IS NULL OR sale_ends_at > now())",
            )
            .bind(c.product_id)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or_else(|| ProcessError::rule(409, "PRODUCT_NOT_ON_SALE", "판매가 끝난 상품이에요"))?;
            let phones: Vec<Phone> = recipients.iter().map(|(_, p)| p.clone()).collect();
            let n = coupon_count(
                req.purpose,
                c.quantity,
                if req.purpose == Purpose::Gift {
                    &phones
                } else {
                    &[]
                },
                product.max_per_order,
            )
            .map_err(shape_error)?;
            Some((c.product_id, product, n))
        }
        None => None,
    };
    let prepared = bookings::prepare(&mut tx, &req.bookings, &buyer).await?;
    let coupon_subtotal = coupon
        .as_ref()
        .map(|(_, p, n)| p.sale_price * *n as i64)
        .unwrap_or(0);
    let subtotal = coupon_subtotal + prepared.iter().map(|b| b.amount()).sum::<i64>();
    let total = subtotal;

    // BR-09 비회원 한도: 오늘(KST) 이 번호로 결제했거나 결제 중인 금액
    let (today,): (i64,) = sqlx::query_as(
        "SELECT COALESCE(sum(total - refunded_total), 0)::bigint FROM orders
         WHERE buyer_phone_hash = $1 AND created_at >= $2 AND status IN ('pending_payment', 'paid', 'partially_refunded')",
    )
    .bind(&buyer_hash)
    .bind(domain::time::kst_day_start(Utc::now()))
    .fetch_one(&mut *tx)
    .await?;
    check_guest_limit(GuestLimits::default(), total, today).map_err(shape_error)?;

    // BR-06 필수 약관: 종류별 현재 시행 버전에 모두 동의
    let required: Vec<(Uuid,)> = sqlx::query_as(
        "SELECT DISTINCT ON (kind) id FROM terms
         WHERE required AND kind = ANY($1) AND effective_at <= now()
         ORDER BY kind, effective_at DESC",
    )
    .bind(
        BASE_TERM_KINDS
            .iter()
            .chain(if coupon.is_some() {
                COUPON_TERM_KINDS
            } else {
                &[]
            })
            .chain(if prepared.is_empty() {
                &[]
            } else {
                BOOKING_TERM_KINDS
            })
            .copied()
            .collect::<Vec<_>>(),
    )
    .fetch_all(&mut *tx)
    .await?;
    if required
        .iter()
        .any(|(id,)| !req.agreed_term_ids.contains(id))
    {
        return Err(ProcessError::rule(
            400,
            "TERMS_REQUIRED",
            "필수 약관에 동의해 주세요",
        ));
    }

    // BR-04 직접 계약 상품은 주문할 때 재고를 잡는다
    if let Some((product_id, product, n)) = &coupon {
        if product.source == "direct" {
            let ok =
                sqlx::query("UPDATE products SET stock = stock - $2 WHERE id = $1 AND stock >= $2")
                    .bind(product_id)
                    .bind(n)
                    .execute(&mut *tx)
                    .await?
                    .rows_affected();
            if ok == 0 {
                return Err(ProcessError::rule(
                    409,
                    "OUT_OF_STOCK",
                    "남은 수량이 부족해요",
                ));
            }
        }
    }

    let order_id = Uuid::now_v7();
    let due = Utc::now() + chrono::Duration::minutes(ctx.settings.payment_window_minutes);
    let order_no = insert_order(
        &mut tx,
        ctx,
        order_id,
        &req,
        buyer_name,
        &buyer,
        &buyer_hash,
        subtotal,
        total,
        due,
    )
    .await?;

    if let Some((product_id, product, n)) = &coupon {
        sqlx::query(
            "INSERT INTO order_items (id, order_id, item_type, product_id, unit_price, quantity, product_name, valid_days)
             VALUES ($1, $2, 'coupon', $3, $4, $5, $6, $7)",
        )
        .bind(Uuid::now_v7())
        .bind(order_id)
        .bind(product_id)
        .bind(product.sale_price)
        .bind(n)
        .bind(format!("{} {}", product.brand, product.name))
        .bind(product.valid_days)
        .execute(&mut *tx)
        .await?;
        // 받는 분은 쿠폰이 있을 때만 (예약의 투숙객은 bookings에)
        for (name, phone) in &recipients {
            sqlx::query(
                "INSERT INTO order_recipients (id, order_id, name, phone_enc, phone_hash, phone_masked) VALUES ($1, $2, $3, $4, $5, $6)",
            )
            .bind(Uuid::now_v7())
            .bind(order_id)
            .bind(name)
            .bind(ctx.crypto.encrypt_str(phone.as_str()))
            .bind(ctx.crypto.hash(phone.as_str()))
            .bind(phone.masked())
            .execute(&mut *tx)
            .await?;
        }
    }
    bookings::insert_for_order(&mut tx, ctx, order_id, &prepared).await?;
    if let (Purpose::Gift, Some(card)) = (req.purpose, &req.message_card) {
        sqlx::query("INSERT INTO message_cards (id, order_id, template_code, sender_name, message) VALUES ($1, $2, $3, $4, $5)")
            .bind(Uuid::now_v7())
            .bind(order_id)
            .bind(&card.template_code)
            .bind(card.sender_name.trim())
            .bind(card.message.trim())
            .execute(&mut *tx)
            .await?;
    }
    for (term_id,) in &required {
        sqlx::query("INSERT INTO term_agreements (id, term_id, phone_hash, order_id) VALUES ($1, $2, $3, $4)")
            .bind(Uuid::now_v7())
            .bind(term_id)
            .bind(&buyer_hash)
            .bind(order_id)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;

    let mut names: Vec<String> = Vec::new();
    if let Some((_, product, n)) = &coupon {
        names.push(if *n > 1 {
            format!("{} {}장", product.name, n)
        } else {
            product.name.clone()
        });
    }
    names.extend(prepared.iter().map(|b| b.name()));
    let order_name = match names.len() {
        1 => names.remove(0),
        n => format!("{} 외 {}건", names[0], n - 1),
    };
    Ok(OrderCreated {
        order_id,
        order_no,
        subtotal,
        discount: 0,
        total,
        payment_due_at: due,
        order_name,
    })
}

#[allow(clippy::too_many_arguments)]
async fn insert_order(
    tx: &mut Transaction<'_, Postgres>,
    ctx: &Ctx,
    order_id: Uuid,
    req: &CreateOrder,
    buyer_name: &str,
    buyer: &Phone,
    buyer_hash: &[u8],
    subtotal: i64,
    total: i64,
    due: DateTime<Utc>,
) -> PResult<String> {
    // 주문번호가 겹치면 다시 뽑는다 (SAVEPOINT로 트랜잭션은 유지)
    for _ in 0..5 {
        let order_no = domain::code::order_no(Utc::now(), &mut rand::thread_rng());
        let mut sp = (&mut **tx).begin().await?;
        let r = sqlx::query(
            "INSERT INTO orders (id, order_no, channel, buyer_name, buyer_phone_enc, buyer_phone_hash, buyer_phone_masked,
                                 purpose, subtotal, discount, total, status, payment_due_at)
             VALUES ($1, $2, 'b2c', $3, $4, $5, $6, $7, $8, 0, $9, 'pending_payment', $10)",
        )
        .bind(order_id)
        .bind(&order_no)
        .bind(buyer_name)
        .bind(ctx.crypto.encrypt_str(buyer.as_str()))
        .bind(buyer_hash)
        .bind(buyer.masked())
        .bind(req.purpose.as_str())
        .bind(subtotal)
        .bind(total)
        .bind(due)
        .execute(&mut *sp)
        .await;
        match r {
            Ok(_) => {
                sp.commit().await?;
                return Ok(order_no);
            }
            Err(sqlx::Error::Database(e)) if e.is_unique_violation() => {
                sp.rollback().await?;
                continue;
            }
            Err(e) => return Err(e.into()),
        }
    }
    Err(ProcessError::Other(anyhow::anyhow!("주문번호 생성 실패")))
}

/// 주문 상세 (GET /orders/{orderNo})
#[derive(Debug, Clone, serde::Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct OrderView {
    pub order_no: String,
    pub status: String,
    pub payment_status: Option<String>,
    pub purpose: String,
    pub total: i64,
    pub refunded_total: i64,
    pub payment_due_at: DateTime<Utc>,
    pub items: Vec<OrderItemView>,
    pub recipients: Vec<RecipientView>,
    pub bookings: Vec<bookings::BookingSummary>,
    pub refunds: Vec<RefundView>,
    pub server_time: DateTime<Utc>,
}

#[derive(Debug, Clone, serde::Serialize, sqlx::FromRow, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct RefundView {
    pub refund_id: Uuid,
    pub kind: String,
    pub status: String,
    pub refund_amount: i64,
    pub coupon_id: Option<Uuid>,
    pub booking_id: Option<Uuid>,
    pub created_at: DateTime<Utc>,
    pub completed_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, serde::Serialize, sqlx::FromRow, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct OrderItemView {
    pub product_id: Option<Uuid>,
    pub product_name: String,
    pub unit_price: i64,
    pub quantity: i32,
}

#[derive(Debug, Clone, serde::Serialize, sqlx::FromRow, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct RecipientView {
    pub recipient_masked: String,
    pub coupon_id: Option<Uuid>,
    pub coupon_status: Option<String>,
    /// pending | accepted | delivered | failed
    pub delivery: String,
    pub channel: Option<String>,
}

/// 주문자(번호 해시)나 주문 열람 토큰 주인만 볼 수 있다. 다른 사람 주문은 404로 답한다
pub async fn order_view(
    ctx: &Ctx,
    order_no: &str,
    phone_hash: Option<&[u8]>,
) -> PResult<OrderView> {
    let not_found = || ProcessError::rule(404, "NOT_FOUND", "주문을 찾을 수 없어요");
    let row: Option<(Uuid, String, String, i64, i64, DateTime<Utc>, Vec<u8>, Option<String>)> = sqlx::query_as(
        "SELECT o.id, o.status, o.purpose, o.total, o.refunded_total, o.payment_due_at, o.buyer_phone_hash, p.status
         FROM orders o LEFT JOIN payments p ON p.order_id = o.id WHERE o.order_no = $1",
    )
    .bind(order_no)
    .fetch_optional(&ctx.pool)
    .await?;
    let (id, status, purpose, total, refunded, due, owner, pay_status) =
        row.ok_or_else(not_found)?;
    if let Some(h) = phone_hash {
        if h != owner.as_slice() {
            return Err(not_found());
        }
    }
    let items: Vec<OrderItemView> = sqlx::query_as(
        "SELECT product_id, product_name, unit_price, quantity FROM order_items WHERE order_id = $1 ORDER BY id",
    )
    .bind(id)
    .fetch_all(&ctx.pool)
    .await?;
    // 받는 분별 쿠폰과 최신 쿠폰 도착 문자 상태
    let recipients: Vec<RecipientView> = sqlx::query_as(
        "SELECT r.phone_masked AS recipient_masked, c.id AS coupon_id, c.status AS coupon_status,
                CASE n.status WHEN 'accepted' THEN 'accepted' WHEN 'delivered' THEN 'delivered'
                              WHEN 'failed' THEN 'failed' ELSE 'pending' END AS delivery,
                n.channel_used AS channel
         FROM order_recipients r
         LEFT JOIN coupons c ON c.recipient_id = r.id
         LEFT JOIN LATERAL (
           SELECT status, channel_used FROM notifications
           WHERE coupon_id = c.id AND template_code LIKE 'M-0_-%' ORDER BY created_at DESC LIMIT 1) n ON true
         WHERE r.order_id = $1 ORDER BY r.id, c.id",
    )
    .bind(id)
    .fetch_all(&ctx.pool)
    .await?;
    Ok(OrderView {
        order_no: order_no.into(),
        status,
        payment_status: pay_status,
        purpose,
        total,
        refunded_total: refunded,
        payment_due_at: due,
        items,
        recipients,
        bookings: bookings::for_order(ctx, id).await?,
        refunds: sqlx::query_as(
            "SELECT id AS refund_id, kind, status, refund_amount, coupon_id, booking_id, created_at, completed_at
             FROM refunds WHERE order_id = $1 ORDER BY created_at",
        )
        .bind(id)
        .fetch_all(&ctx.pool)
        .await?,
        server_time: Utc::now(),
    })
}
