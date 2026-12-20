//! 문자·알림톡 (outbox `notification.send`, BR-25·25a·26·28).
//! `notifications.variables`에는 개인정보·쿠폰번호·토큰을 넣지 않는다 — 발송 시점에 원본에서 조립한다 (R-05).
use super::{Ctx, PResult, ProcessError};
use crate::outbox;
use domain::outbox::Topic;
use domain::template::{fit_sms, missing_var, render, sms_bytes, SMS_MAX_BYTES};
use integrations::messaging::{Body, Button, Fallback, LookupResult, OutboundMessage};
use integrations::ErrorKind;
use sqlx::{Postgres, Transaction};
use std::collections::HashMap;
use uuid::Uuid;

/// 템플릿 코드: 쿠폰 도착은 받는 사람(선물/본인) × 발송 방식(D8)
pub fn arrival_template(purpose: &str, delivery_mode: &str) -> String {
    let m = if purpose == "gift" { "M-01" } else { "M-02" };
    let mode = match delivery_mode {
        "mms_image" => "mms",
        "text_code" => "text",
        _ => "link",
    };
    format!("{m}-{mode}")
}

#[allow(clippy::too_many_arguments)]
async fn insert(
    tx: &mut Transaction<'_, Postgres>,
    template: &str,
    coupon_id: Option<Uuid>,
    order_id: Uuid,
    phone_sql: &str,
    phone_arg: Uuid,
    vars: serde_json::Value,
    dedupe_key: &str,
) -> PResult<Option<Uuid>> {
    insert_at(
        tx,
        template,
        coupon_id,
        Some(order_id),
        phone_sql,
        phone_arg,
        vars,
        dedupe_key,
        None,
    )
    .await
}

/// `not_before`가 있으면 그 시각까지 발송을 미룬다 (08~21시 창, BR-31)
#[allow(clippy::too_many_arguments)]
async fn insert_at(
    tx: &mut Transaction<'_, Postgres>,
    template: &str,
    coupon_id: Option<Uuid>,
    order_id: Option<Uuid>,
    phone_sql: &str,
    phone_arg: Uuid,
    vars: serde_json::Value,
    dedupe_key: &str,
    not_before: Option<chrono::DateTime<chrono::Utc>>,
) -> PResult<Option<Uuid>> {
    let id = Uuid::now_v7();
    let sql = format!(
        "INSERT INTO notifications (id, template_code, coupon_id, order_id, to_phone_enc, to_phone_masked, variables, dedupe_key, status, not_before)
         SELECT $1, $2, $3, $4, src.enc, src.masked, $6, $7, 'queued', $8 FROM ({phone_sql}) src
         ON CONFLICT (dedupe_key) DO NOTHING"
    );
    let n = sqlx::query(&sql)
        .bind(id)
        .bind(template)
        .bind(coupon_id)
        .bind(order_id)
        .bind(phone_arg)
        .bind(vars)
        .bind(dedupe_key)
        .bind(not_before)
        .execute(&mut **tx)
        .await?
        .rows_affected();
    if n == 1 {
        let job = outbox::enqueue(
            &mut **tx,
            Topic::NotificationSend,
            id,
            serde_json::json!({ "notificationId": id }),
        )
        .await?;
        if let Some(t) = not_before {
            sqlx::query("UPDATE outbox SET next_run_at = $2 WHERE id = $1")
                .bind(job)
                .bind(t)
                .execute(&mut **tx)
                .await?;
        }
    }
    Ok((n == 1).then_some(id))
}

/// M-01/M-02 쿠폰 도착 → 받는 분 (발송 방식은 쿠폰에 고정된 값, BR-25d)
pub async fn enqueue_coupon_arrival(
    tx: &mut Transaction<'_, Postgres>,
    _ctx: &Ctx,
    coupon_id: Uuid,
    purpose: &str,
) -> PResult<()> {
    let (mode, order_id): (String, Uuid) = sqlx::query_as(
        "SELECT c.delivery_mode, oi.order_id FROM coupons c JOIN order_items oi ON oi.id = c.order_item_id WHERE c.id = $1",
    )
    .bind(coupon_id)
    .fetch_one(&mut **tx)
    .await?;
    let template = arrival_template(purpose, &mode);
    let dedupe = format!("{template}:{coupon_id}:1");
    insert(
        tx,
        &template,
        Some(coupon_id),
        order_id,
        "SELECT r.phone_enc AS enc, r.phone_masked AS masked FROM coupons c JOIN order_recipients r ON r.id = c.recipient_id WHERE c.id = $5",
        coupon_id,
        serde_json::json!({}),
        &dedupe,
    )
    .await?;
    Ok(())
}

/// 쿠폰 도착 메시지 다시 보내기 (운영자·셀프 재발송): 같은 템플릿, 같은 번호·링크. `tag`로 매번 새 알림을 만든다
pub async fn enqueue_coupon_resend(
    tx: &mut Transaction<'_, Postgres>,
    coupon_id: Uuid,
    template: &str,
    tag: &str,
) -> PResult<Uuid> {
    let (order_id,): (Uuid,) = sqlx::query_as(
        "SELECT oi.order_id FROM coupons c JOIN order_items oi ON oi.id = c.order_item_id WHERE c.id = $1",
    )
    .bind(coupon_id)
    .fetch_one(&mut **tx)
    .await?;
    insert(
        tx,
        template,
        Some(coupon_id),
        order_id,
        "SELECT r.phone_enc AS enc, r.phone_masked AS masked FROM coupons c JOIN order_recipients r ON r.id = c.recipient_id WHERE c.id = $5",
        coupon_id,
        serde_json::json!({}),
        &format!("{template}:{coupon_id}:{tag}"),
    )
    .await?
    .ok_or_else(|| ProcessError::Other(anyhow::anyhow!("재발송 알림이 겹쳤어요")))
}

/// 주문 단위 안내 → 구매자 (M-03 선물 발송 완료 등)
pub async fn enqueue_order_notice(
    tx: &mut Transaction<'_, Postgres>,
    _ctx: &Ctx,
    order_id: Uuid,
    template: &str,
    round: i32,
) -> PResult<()> {
    insert(
        tx,
        template,
        None,
        order_id,
        "SELECT buyer_phone_enc AS enc, buyer_phone_masked AS masked FROM orders WHERE id = $5",
        order_id,
        serde_json::json!({}),
        &format!("{template}:{order_id}:{round}"),
    )
    .await?;
    Ok(())
}

/// 환불 완료 → 구매자. 예약 실패는 M-13, 예약 취소는 M-14, 나머지는 M-08
pub async fn enqueue_refund_notice(
    tx: &mut Transaction<'_, Postgres>,
    _ctx: &Ctx,
    refund_id: Uuid,
) -> PResult<()> {
    let (order_id, coupon_id, booking_id, kind): (Uuid, Option<Uuid>, Option<Uuid>, String) =
        sqlx::query_as("SELECT order_id, coupon_id, booking_id, kind FROM refunds WHERE id = $1")
            .bind(refund_id)
            .fetch_one(&mut **tx)
            .await?;
    let template = match kind.as_str() {
        "booking_failed" => "M-13",
        "booking_cancel" => "M-14",
        "merchant_unavailable" => "M-08-merchant",
        _ => "M-08",
    };
    let mut vars = serde_json::json!({ "refundId": refund_id });
    if let Some(b) = booking_id {
        vars["bookingId"] = serde_json::json!(b);
    }
    insert(
        tx,
        template,
        coupon_id,
        order_id,
        "SELECT buyer_phone_enc AS enc, buyer_phone_masked AS masked FROM orders WHERE id = $5",
        order_id,
        vars,
        &format!("{template}:{refund_id}:1"),
    )
    .await?;
    // 사용 불가 환불(BR-43a): 선물 받은 분에게도 쓸 수 없게 됐다고 알린다 (구매자 본인이 받은 쿠폰은 제외)
    if let (Some(coupon_id), "merchant_unavailable") = (coupon_id, kind.as_str()) {
        insert(
            tx,
            "M-11-merchant",
            Some(coupon_id),
            order_id,
            "SELECT r.phone_enc AS enc, r.phone_masked AS masked FROM coupons c
               JOIN order_recipients r ON r.id = c.recipient_id JOIN orders o ON o.id = r.order_id
             WHERE c.id = $5 AND r.phone_enc IS NOT NULL AND r.phone_hash <> o.buyer_phone_hash",
            coupon_id,
            serde_json::json!({}),
            &format!("M-11-merchant:{refund_id}:1"),
        )
        .await?;
    }
    Ok(())
}

/// 만료 통지 → 받는 분 (쿠폰 단위, M-04·05·06). 링크는 발송 방식과 관계없이 쿠폰 페이지 (BR-25f)
pub async fn enqueue_expiry_recipient(
    tx: &mut Transaction<'_, Postgres>,
    coupon_id: Uuid,
    template: &str,
    dedupe_key: &str,
    not_before: Option<chrono::DateTime<chrono::Utc>>,
) -> PResult<Option<Uuid>> {
    let (order_id,): (Uuid,) = sqlx::query_as(
        "SELECT oi.order_id FROM coupons c JOIN order_items oi ON oi.id = c.order_item_id WHERE c.id = $1",
    )
    .bind(coupon_id)
    .fetch_one(&mut **tx)
    .await?;
    insert_at(
        tx,
        template,
        Some(coupon_id),
        Some(order_id),
        "SELECT r.phone_enc AS enc, r.phone_masked AS masked FROM coupons c JOIN order_recipients r ON r.id = c.recipient_id
         WHERE c.id = $5 AND r.phone_enc IS NOT NULL",
        coupon_id,
        serde_json::json!({}),
        dedupe_key,
        not_before,
    )
    .await
}

/// 만료 통지 → 선물한 구매자 (주문 단위로 묶음, M-04-b·05-b·06-b). 변수에는 만료일·장수만
pub async fn enqueue_expiry_buyer(
    tx: &mut Transaction<'_, Postgres>,
    order_id: Uuid,
    template: &str,
    valid_until: chrono::NaiveDate,
    unused: i64,
    dedupe_key: &str,
    not_before: Option<chrono::DateTime<chrono::Utc>>,
) -> PResult<Option<Uuid>> {
    insert_at(
        tx,
        template,
        None,
        Some(order_id),
        "SELECT buyer_phone_enc AS enc, buyer_phone_masked AS masked FROM orders WHERE id = $5 AND buyer_phone_enc IS NOT NULL",
        order_id,
        serde_json::json!({ "validUntil": valid_until.to_string(), "unused": unused }),
        dedupe_key,
        not_before,
    )
    .await
}

/// 계좌 환불 안내 → 구매자 (M-08-bank 지급 완료, M-08-account 계좌 다시 입력, M-08-reject 거절). `tag`로 회차를 나눈다
pub async fn enqueue_refund_message(
    tx: &mut Transaction<'_, Postgres>,
    refund_id: Uuid,
    template: &str,
    tag: &str,
) -> PResult<()> {
    let (order_id, coupon_id): (Uuid, Option<Uuid>) =
        sqlx::query_as("SELECT order_id, coupon_id FROM refunds WHERE id = $1")
            .bind(refund_id)
            .fetch_one(&mut **tx)
            .await?;
    insert(
        tx,
        template,
        coupon_id,
        order_id,
        "SELECT buyer_phone_enc AS enc, buyer_phone_masked AS masked FROM orders WHERE id = $5",
        order_id,
        serde_json::json!({ "refundId": refund_id }),
        &format!("{template}:{refund_id}:{tag}"),
    )
    .await?;
    Ok(())
}

/// 예약 안내 → 구매자 (M-12 확정, M-16 공급사 사정 취소). 변수에는 예약 ID만 남긴다
pub async fn enqueue_booking_notice(
    tx: &mut Transaction<'_, Postgres>,
    _ctx: &Ctx,
    booking_id: Uuid,
    template: &str,
    round: i32,
) -> PResult<()> {
    let (order_id,): (Uuid,) = sqlx::query_as("SELECT order_id FROM bookings WHERE id = $1")
        .bind(booking_id)
        .fetch_one(&mut **tx)
        .await?;
    insert(
        tx,
        template,
        None,
        order_id,
        "SELECT buyer_phone_enc AS enc, buyer_phone_masked AS masked FROM orders WHERE id = $5",
        order_id,
        serde_json::json!({ "bookingId": booking_id }),
        &format!("{template}:{booking_id}:{round}"),
    )
    .await?;
    Ok(())
}

/// 가맹점 안내 문자 → 알림 번호 한 개 (M-17~22, BR-111·112). 변수에는 안내 ID만, 문구는 발송할 때 안내에서 읽는다
pub async fn enqueue_partner_sms(
    tx: &mut Transaction<'_, Postgres>,
    template: &str,
    notice_id: Uuid,
    contact_id: Uuid,
    not_before: Option<chrono::DateTime<chrono::Utc>>,
) -> PResult<Option<Uuid>> {
    insert_at(
        tx,
        template,
        None,
        None,
        "SELECT phone_enc AS enc, phone_masked AS masked FROM partner_contacts WHERE id = $5 AND phone_enc IS NOT NULL",
        contact_id,
        serde_json::json!({ "partnerNoticeId": notice_id }),
        &format!("partner:{notice_id}:{contact_id}"),
        not_before,
    )
    .await
}

#[derive(sqlx::FromRow)]
struct NotificationRow {
    template_code: String,
    coupon_id: Option<Uuid>,
    order_id: Option<Uuid>,
    to_phone_enc: Option<Vec<u8>>,
    variables: serde_json::Value,
    status: String,
    provider_request_id: Option<String>,
    channel: String,
    kakao_template_id: Option<String>,
    body: String,
    fallback_body: String,
}

/// 발송 시점에 변수 조립 (쿠폰번호·링크는 저장하지 않는다)
async fn build_vars(ctx: &Ctx, n: &NotificationRow) -> PResult<HashMap<&'static str, String>> {
    let mut v: HashMap<&'static str, String> = HashMap::new();
    v.insert("service", ctx.settings.service_name.clone());
    if let Some(order_id) = n.order_id {
        let (order_no, buyer_name, product, count, sender, card): (String, Option<String>, String, i64, Option<String>, Option<String>) =
            sqlx::query_as(
                "SELECT o.order_no, o.buyer_name, oi.product_name,
                        (SELECT count(*) FROM order_recipients WHERE order_id = o.id), mc.sender_name, mc.message
                 FROM orders o JOIN order_items oi ON oi.order_id = o.id LEFT JOIN message_cards mc ON mc.order_id = o.id
                 WHERE o.id = $1 ORDER BY oi.item_type <> 'coupon', oi.id LIMIT 1",
            )
            .bind(order_id)
            .fetch_one(&ctx.pool)
            .await?;
        v.insert("order_no", order_no);
        v.insert("product", product);
        v.insert("count", count.to_string());
        v.insert(
            "sender",
            sender.or(buyer_name).unwrap_or_else(|| "보내는 분".into()),
        );
        v.insert(
            "card",
            card.map(|c| c.lines().next().unwrap_or("").to_string())
                .unwrap_or_default(),
        );
    }
    if let Some(coupon_id) = n.coupon_id {
        let (code_enc, valid_until, token_version, short_name, place): (Option<Vec<u8>>, chrono::NaiveDate, i16, String, String) =
            sqlx::query_as(
                "SELECT c.code_enc, c.valid_until, c.token_version,
                        COALESCE(p.mms_display_name, p.name),
                        COALESCE(p.mms_usage_place, m.name, p.brand)
                 FROM coupons c JOIN products p ON p.id = c.product_id LEFT JOIN merchants m ON m.id = p.merchant_id
                 WHERE c.id = $1",
            )
            .bind(coupon_id)
            .fetch_one(&ctx.pool)
            .await?;
        if let Some(enc) = code_enc {
            let code = ctx
                .crypto
                .decrypt_str(&enc)
                .map_err(|e| ProcessError::Other(e.into()))?;
            v.insert("code_fmt", domain::code::format_coupon_code(&code));
            v.insert("code", code);
        }
        v.insert("until", valid_until.format("%m.%d").to_string());
        v.insert("until_full", valid_until.format("%Y.%m.%d").to_string());
        let left = (valid_until - domain::time::kst_date(chrono::Utc::now())).num_days();
        v.insert(
            "d_day",
            if left <= 0 {
                "오늘까지".into()
            } else {
                format!("{left}일 남음")
            },
        );
        v.insert("short_name", short_name);
        v.insert("place", place);
        v.insert(
            "link",
            format!(
                "{}/g/{}",
                ctx.settings.shop_base_url.trim_end_matches('/'),
                ctx.crypto.link_token(coupon_id, token_version)
            ),
        );
    }
    if let Some(until) = n
        .variables
        .get("validUntil")
        .and_then(|x| x.as_str())
        .and_then(|s| chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d").ok())
    {
        v.entry("until_full")
            .or_insert_with(|| until.format("%Y.%m.%d").to_string());
    }
    if let Some(unused) = n.variables.get("unused").and_then(|x| x.as_i64()) {
        v.insert("unused", unused.to_string());
    }
    if let Some(refund_id) = n
        .variables
        .get("refundId")
        .and_then(|x| x.as_str())
        .and_then(|s| Uuid::parse_str(s).ok())
    {
        let (amount, bank, account, reason): (i64, Option<String>, Option<String>, Option<String>) =
            sqlx::query_as(
                "SELECT refund_amount, bank_code, account_masked, reject_reason FROM refunds WHERE id = $1",
            )
            .bind(refund_id)
            .fetch_one(&ctx.pool)
            .await?;
        v.insert("amount", format!("{}원", group_digits(amount)));
        if let Some(b) = bank {
            v.insert(
                "bank",
                domain::bank::bank_name(&b).unwrap_or("은행").to_string(),
            );
        }
        if let Some(a) = account {
            v.insert("account", a);
        }
        if let Some(r) = reason {
            v.insert("reason", r);
        }
    }
    if let Some(booking_id) = n
        .variables
        .get("bookingId")
        .and_then(|x| x.as_str())
        .and_then(|s| Uuid::parse_str(s).ok())
    {
        let (no, item, option, start, end, amount): (String, String, String, chrono::DateTime<chrono::Utc>, chrono::DateTime<chrono::Utc>, i64) =
            sqlx::query_as("SELECT booking_no, item_name, option_name, start_at, end_at, amount FROM bookings WHERE id = $1")
                .bind(booking_id)
                .fetch_one(&ctx.pool)
                .await?;
        v.insert("booking_no", no);
        v.insert("item", item.clone());
        v.insert("option", option);
        v.insert("period", super::bookings::period_text(start, end));
        v.insert("product", item);
        v.entry("amount")
            .or_insert_with(|| format!("{}원", group_digits(amount)));
    }
    if let Some(notice_id) = n
        .variables
        .get("partnerNoticeId")
        .and_then(|x| x.as_str())
        .and_then(|s| Uuid::parse_str(s).ok())
    {
        let (title, body, merchant): (String, String, String) = sqlx::query_as(
            "SELECT n.title, n.body, m.name FROM partner_notices n JOIN merchants m ON m.id = n.merchant_id WHERE n.id = $1",
        )
        .bind(notice_id)
        .fetch_one(&ctx.pool)
        .await?;
        v.insert("title", title);
        v.insert("text", body);
        v.insert("merchant", merchant);
    }
    Ok(v)
}

fn group_digits(n: i64) -> String {
    let s = n.abs().to_string();
    let mut out = String::new();
    for (i, ch) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    if n < 0 {
        format!("-{out}")
    } else {
        out
    }
}

/// 템플릿 + 쿠폰 발송 방식 → 실제 메시지 (BR-25)
fn compose(ctx: &Ctx, n: &NotificationRow, vars: &HashMap<&'static str, String>) -> PResult<Body> {
    let text = render(&n.body, vars);
    let fallback = if n.fallback_body.is_empty() {
        String::new()
    } else {
        fit_sms(&n.fallback_body, vars, "short_name")
    };
    if let Some(missing) = missing_var(&text).or_else(|| missing_var(&fallback)) {
        return Err(ProcessError::External(
            integrations::IntegrationError::permanent(
                "template",
                "MISSING_VAR",
                format!("{} 템플릿 변수 없음: {missing}", n.template_code),
            ),
        ));
    }
    let subject = ctx.settings.service_name.clone();
    Ok(match n.channel.as_str() {
        "alimtalk" => Body::Alimtalk {
            template_id: n
                .kakao_template_id
                .clone()
                .unwrap_or_else(|| n.template_code.clone()),
            buttons: vars
                .get("link")
                .map(|l| {
                    vec![Button {
                        name: "쿠폰 보기".into(),
                        url: l.clone(),
                    }]
                })
                .unwrap_or_default(),
            fallback: (!fallback.is_empty()).then(|| Fallback {
                subject: (sms_bytes(&fallback) > SMS_MAX_BYTES).then(|| subject.clone()),
                text: fallback.clone(),
            }),
            text,
        },
        // 이미지 ID는 발송 직전에 채운다 (`with_mms_image`)
        "mms" => Body::Mms {
            subject,
            text,
            image_id: String::new(),
        },
        _ if sms_bytes(&text) <= SMS_MAX_BYTES => Body::Sms { text },
        _ => Body::Lms { subject, text },
    })
}

#[derive(sqlx::FromRow)]
struct MmsTemplateRow {
    canvas_w: i32,
    canvas_h: i32,
    barcode_format: String,
    layout: serde_json::Value,
    brand: String,
    mms_image_key: Option<String>,
}

/// 바코드 이미지 MMS (F-812, BR-25e·25g): 게시된 생성기 템플릿 + 쿠폰번호 → JPG → 발송사 업로드 → 이미지 ID.
/// 합성 이미지는 저장하지 않고 발송할 때마다 만든다. 템플릿·코드 문제(영구 실패)면 `None` → 대체 문자.
/// 업로드가 일시 장애면 오류를 돌려 outbox 재시도에 맡긴다.
async fn mms_image(
    ctx: &Ctx,
    n: &NotificationRow,
    vars: &HashMap<&'static str, String>,
) -> PResult<Option<String>> {
    let Some(coupon_id) = n.coupon_id else {
        tracing::warn!(template = %n.template_code, "MMS 이미지: 쿠폰 없는 알림");
        return Ok(None);
    };
    let row: Option<MmsTemplateRow> = sqlx::query_as(
        "SELECT v.canvas_w, v.canvas_h, v.barcode_format, v.layout, p.brand, p.mms_image_key
         FROM coupons c JOIN products p ON p.id = c.product_id
         LEFT JOIN vendors vd ON vd.id = p.vendor_id
         JOIN mms_image_templates t ON t.id = COALESCE(p.mms_template_id, vd.default_mms_template_id)
         JOIN mms_image_template_versions v ON v.template_id = t.id AND v.version = t.published_version
         WHERE c.id = $1",
    )
    .bind(coupon_id)
    .fetch_optional(&ctx.pool)
    .await?;
    let Some(row) = row else {
        tracing::warn!(coupon = %coupon_id, "MMS 이미지: 게시된 생성기 템플릿 없음 → 대체 문자");
        return Ok(None);
    };
    let Some(code) = vars.get("code").cloned() else {
        tracing::warn!(coupon = %coupon_id, "MMS 이미지: 쿠폰번호 없음 → 대체 문자");
        return Ok(None);
    };
    let get = |k: &str| vars.get(k).cloned().unwrap_or_default();
    let mvars = mms_render::Vars {
        brand: row.brand,
        display_name: get("short_name"),
        coupon_code: code,
        valid_until: get("until_full"),
        usage_place: get("place"),
        service_name: get("service"),
    };
    let template = mms_render::BarcodeFormat::parse(&row.barcode_format)
        .ok_or_else(|| {
            mms_render::RenderError::Layout(format!("바코드 형식: {}", row.barcode_format))
        })
        .and_then(|barcode_format| {
            Ok(mms_render::Template {
                canvas_w: u32::try_from(row.canvas_w).unwrap_or(0),
                canvas_h: u32::try_from(row.canvas_h).unwrap_or(0),
                barcode_format,
                layout: mms_render::Layout::from_json(&row.layout)?,
            })
        });
    let product_image = product_image(ctx, coupon_id, row.mms_image_key.as_deref()).await?;
    // 합성은 CPU 작업 → 블로킹 스레드. 상품 이미지를 못 읽으면 자리 표시로 다시 합성한다
    let rendered = match template {
        Ok(t) => tokio::task::spawn_blocking(move || {
            match mms_render::render(&t, &mvars, product_image.as_deref()) {
                Err(mms_render::RenderError::Image(e)) => {
                    tracing::warn!(error = %e, "MMS 상품 이미지를 읽지 못함 → 자리 표시");
                    mms_render::render(&t, &mvars, None)
                }
                r => r,
            }
        })
        .await
        .map_err(|e| ProcessError::Other(e.into()))?,
        Err(e) => Err(e),
    };
    let jpg = match rendered {
        Ok(r) => r.jpg,
        Err(e) => {
            tracing::error!(coupon = %coupon_id, code = e.code(), error = %e, "MMS 이미지 합성 실패 → 대체 문자");
            return Ok(None);
        }
    };
    match ctx.ext.messenger.upload_mms_image(&jpg).await {
        Ok(id) => Ok(Some(id)),
        Err(e) if e.is_permanent() => {
            tracing::error!(coupon = %coupon_id, code = %e.code, error = %e, "MMS 이미지 업로드 거절 → 대체 문자");
            Ok(None)
        }
        Err(e) => Err(ProcessError::External(e)),
    }
}

/// 업체 상품 이미지 (`products.mms_image_key`, 객체 저장소). 없거나 지워졌으면 `None` → 자리 표시.
/// 저장소 일시 장애는 오류로 돌려 재시도한다 (이미지 없이 보내지 않게)
async fn product_image(ctx: &Ctx, coupon_id: Uuid, key: Option<&str>) -> PResult<Option<Vec<u8>>> {
    let Some(key) = key.filter(|k| integrations::storage::is_stored_key(k)) else {
        return Ok(None);
    };
    match ctx.ext.storage.get(key).await {
        Ok(Some(b)) => Ok(Some(b)),
        Ok(None) => {
            tracing::warn!(coupon = %coupon_id, key, "MMS 상품 이미지가 저장소에 없음 → 자리 표시");
            Ok(None)
        }
        Err(e) if e.is_permanent() => {
            tracing::error!(coupon = %coupon_id, key, error = %e, "MMS 상품 이미지 읽기 거절 → 자리 표시");
            Ok(None)
        }
        Err(e) => Err(ProcessError::External(e)),
    }
}

/// `compose`가 만든 MMS 본문에 이미지 ID를 채운다. 이미지를 못 만들면 쿠폰번호 단문으로 대체 (D8 mms_image → SMS)
async fn with_mms_image(
    ctx: &Ctx,
    n: &NotificationRow,
    vars: &HashMap<&'static str, String>,
    body: Body,
) -> PResult<Body> {
    let Body::Mms { subject, text, .. } = body else {
        return Ok(body);
    };
    Ok(match mms_image(ctx, n, vars).await? {
        Some(image_id) => Body::Mms {
            subject,
            text,
            image_id,
        },
        None => Body::Sms {
            text: fit_sms(&n.fallback_body, vars, "short_name"),
        },
    })
}

async fn mark(
    ctx: &Ctx,
    id: Uuid,
    status: &str,
    channel: Option<&str>,
    msg_id: Option<&str>,
    fail: Option<&str>,
) -> PResult<()> {
    sqlx::query(
        "UPDATE notifications SET status = $2, channel_used = COALESCE($3, channel_used), provider_msg_id = COALESCE($4, provider_msg_id),
                fail_code = $5, accepted_at = CASE WHEN $2 IN ('accepted','delivered') THEN COALESCE(accepted_at, now()) ELSE accepted_at END,
                delivered_at = CASE WHEN $2 = 'delivered' THEN now() ELSE delivered_at END
         WHERE id = $1",
    )
    .bind(id)
    .bind(status)
    .bind(channel)
    .bind(msg_id)
    .bind(fail)
    .execute(&ctx.pool)
    .await?;
    if status == "delivered" {
        // 최초 도달 = 청약철회 기산일 (R-22)
        sqlx::query("UPDATE coupons SET delivered_at = now() WHERE id = (SELECT coupon_id FROM notifications WHERE id = $1) AND delivered_at IS NULL")
            .bind(id)
            .execute(&ctx.pool)
            .await?;
    }
    Ok(())
}

/// outbox `notification.send`. BR-28: 요청 ID를 먼저 커밋 → 발송. 재시도는 조회 먼저
pub async fn send(ctx: &Ctx, notification_id: Uuid) -> PResult<()> {
    let n: Option<NotificationRow> = sqlx::query_as(
        "SELECT n.template_code, n.coupon_id, n.order_id, n.to_phone_enc, n.variables, n.status, n.provider_request_id,
                t.channel, t.kakao_template_id, t.body, t.fallback_body
         FROM notifications n JOIN message_templates t ON t.code = n.template_code WHERE n.id = $1",
    )
    .bind(notification_id)
    .fetch_optional(&ctx.pool)
    .await?;
    let Some(n) = n else { return Ok(()) };
    let m = &ctx.ext.messenger;

    let request_id = match (n.status.as_str(), &n.provider_request_id) {
        ("queued", _) => {
            let rid = m.prepare().await?;
            let ok = sqlx::query(
                "UPDATE notifications SET status = 'sending', provider_request_id = $2, provider = $3, attempts = attempts + 1
                 WHERE id = $1 AND status = 'queued'",
            )
            .bind(notification_id)
            .bind(&rid)
            .bind(m.info().provider)
            .execute(&ctx.pool)
            .await?
            .rows_affected();
            if ok == 0 {
                return Ok(());
            }
            rid
        }
        ("sending", Some(rid)) => match m.lookup(rid).await? {
            LookupResult::NotSent => {
                sqlx::query("UPDATE notifications SET attempts = attempts + 1 WHERE id = $1")
                    .bind(notification_id)
                    .execute(&ctx.pool)
                    .await?;
                rid.clone()
            }
            LookupResult::Accepted { provider_msg_id } => {
                return mark(
                    ctx,
                    notification_id,
                    "accepted",
                    None,
                    provider_msg_id.as_deref(),
                    None,
                )
                .await;
            }
            LookupResult::Delivered => {
                return mark(ctx, notification_id, "delivered", None, None, None).await
            }
            LookupResult::Failed { code } => {
                return mark(ctx, notification_id, "failed", None, None, Some(&code)).await
            }
        },
        _ => return Ok(()), // 이미 끝남
    };

    let Some(enc) = n.to_phone_enc.as_ref() else {
        // 파기된 번호
        return mark(
            ctx,
            notification_id,
            "failed",
            None,
            None,
            Some("PII_PURGED"),
        )
        .await;
    };
    let to = ctx
        .crypto
        .decrypt_str(enc)
        .map_err(|e| ProcessError::Other(e.into()))?;
    let composed = match build_vars(ctx, &n).await {
        Ok(v) => match compose(ctx, &n, &v) {
            Ok(b) => with_mms_image(ctx, &n, &v, b).await,
            Err(e) => Err(e),
        },
        Err(e) => Err(e),
    };
    let body = match composed {
        Ok(b) => b,
        Err(ProcessError::External(e)) if e.is_permanent() => {
            mark(ctx, notification_id, "failed", None, None, Some(&e.code)).await?;
            return Err(ProcessError::External(e));
        }
        Err(e) => return Err(e),
    };
    match m.send(&request_id, &OutboundMessage { to, body }).await {
        Ok(r) => {
            mark(
                ctx,
                notification_id,
                "accepted",
                Some(r.channel),
                r.provider_msg_id.as_deref(),
                None,
            )
            .await
        }
        Err(e) if e.kind == ErrorKind::Permanent => {
            // 번호 오류 등 → 운영자 발송 실패 큐 (BR-28)
            mark(ctx, notification_id, "failed", None, None, Some(&e.code)).await?;
            Err(ProcessError::External(e))
        }
        // Retryable·Unknown: 'sending' 그대로 두고 재시도 → 다음 시도는 조회부터
        Err(e) => Err(ProcessError::External(e)),
    }
}

/// `notification.send` dead → 실패 처리 (운영자 큐)
pub async fn on_send_dead(ctx: &Ctx, notification_id: Uuid, last_error: &str) -> PResult<()> {
    sqlx::query("UPDATE notifications SET status = 'failed', fail_code = COALESCE(fail_code, left($2, 60)) WHERE id = $1 AND status IN ('queued','sending')")
        .bind(notification_id)
        .bind(last_error)
        .execute(&ctx.pool)
        .await?;
    Ok(())
}

/// 스케줄 `notifications.sync` (1분): 접수만 된 메시지의 도달 결과를 조회로 맞춘다.
/// 발송사 웹훅(05-api §4)을 붙여도 이 조회는 놓친 웹훅을 메우는 안전망으로 남긴다. 도달하면 청약철회 기산일이 정해진다 (R-22)
pub async fn sync_unresolved(ctx: &Ctx) -> PResult<usize> {
    let rows: Vec<(Uuid, String)> = sqlx::query_as(
        "SELECT id, provider_request_id FROM notifications
         WHERE status = 'accepted' AND provider_request_id IS NOT NULL
           AND accepted_at < now() - interval '1 minute' AND accepted_at > now() - interval '3 days'
         ORDER BY accepted_at LIMIT 200",
    )
    .fetch_all(&ctx.pool)
    .await?;
    let mut changed = 0;
    for (id, rid) in rows {
        match ctx.ext.messenger.lookup(&rid).await {
            Ok(LookupResult::Delivered) => {
                mark(ctx, id, "delivered", None, None, None).await?;
                changed += 1;
            }
            Ok(LookupResult::Failed { code }) => {
                mark(ctx, id, "failed", None, None, Some(&code)).await?;
                changed += 1;
            }
            Ok(_) => {}
            Err(e) => tracing::warn!(notification = %id, error = %e, "도달 결과 조회 실패"),
        }
    }
    Ok(changed)
}

/// 운영자 테스트 발송용: 메시지 템플릿(`code`)을 주어진 값으로 실제 발송과 같은 방법(`compose`)으로 조립한다.
/// MMS면 이미지 ID는 비어 있다 — 부르는 쪽이 합성·업로드해 채운다
pub(crate) async fn compose_sample(
    ctx: &Ctx,
    code: &str,
    vars: &HashMap<&'static str, String>,
) -> PResult<Body> {
    let row: Option<(String, Option<String>, String, String)> = sqlx::query_as(
        "SELECT channel, kakao_template_id, body, fallback_body FROM message_templates WHERE code = $1 AND active",
    )
    .bind(code)
    .fetch_optional(&ctx.pool)
    .await?;
    let Some((channel, kakao_template_id, body, fallback_body)) = row else {
        return Err(ProcessError::rule(
            422,
            "MESSAGE_TEMPLATE_MISSING",
            format!("메시지 템플릿 {code}이 없어요"),
        ));
    };
    let n = NotificationRow {
        template_code: code.to_string(),
        coupon_id: None,
        order_id: None,
        to_phone_enc: None,
        variables: serde_json::Value::Null,
        status: "queued".into(),
        provider_request_id: None,
        channel,
        kakao_template_id,
        body,
        fallback_body,
    };
    compose(ctx, &n, vars)
}

#[cfg(test)]
mod tests {
    #[test]
    fn digits() {
        assert_eq!(super::group_digits(1234567), "1,234,567");
        assert_eq!(super::group_digits(900), "900");
        assert_eq!(super::arrival_template("gift", "text_code"), "M-01-text");
        assert_eq!(super::arrival_template("self", "link"), "M-02-link");
    }
}
