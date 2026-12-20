//! OpenAPI 스펙 (ADR-08). `api openapi` 명령으로 파일로 뽑아 TS 클라이언트 타입을 만든다.
use utoipa::OpenApi;

#[derive(OpenApi)]
#[openapi(
    info(title = "여기선물 API", version = "0.1.0"),
    paths(
        crate::catalog::home,
        crate::catalog::categories,
        crate::catalog::curation,
        crate::catalog::list_products,
        crate::catalog::product,
        crate::commerce::current_terms,
        crate::commerce::send_otp,
        crate::commerce::verify_otp,
        crate::commerce::create_order,
        crate::commerce::confirm_payment,
        crate::commerce::get_order,
        crate::booking::stays,
        crate::booking::cars,
        crate::booking::create_quote,
        crate::booking::get_booking,
        crate::booking::cancel_preview,
        crate::booking::cancel,
        crate::booking::supplier_webhook,
        crate::booking::flight_handoff,
        crate::coupon::withdraw,
        crate::coupon::page,
        crate::coupon::extend,
        crate::coupon::resend,
        crate::coupon::refund_preview,
        crate::coupon::refund_request,
        crate::coupon::refund_account,
        crate::coupon::banks,
        crate::mine::orders,
        crate::mine::trips,
        crate::partner::login,
        crate::partner::logout,
        crate::partner::me,
        crate::partner::change_password,
        crate::partner::settlements,
        crate::partner::settlement,
        crate::partner::settlement_csv,
        crate::partner::pin_status,
        crate::partner::set_pin,
        crate::partner::lookup,
        crate::partner::redeem,
        crate::partner::redeem_cancel,
        crate::partner::redemptions,
        crate::partner::bookings_today,
        crate::partner::bookings,
        crate::partner::booking,
        crate::partner::booking_reveal_phone,
        crate::partner::booking_approve,
        crate::partner::booking_reject,
        crate::partner::booking_check_in,
        crate::partner::booking_no_show,
        crate::partner::rooms,
        crate::partner::room_calendar,
        crate::partner::room_calendar_update,
        crate::partner::events,
        crate::partner::notices,
        crate::partner::notice_ack,
        crate::partner::staff,
        crate::partner::staff_create,
        crate::partner::staff_reset,
        crate::partner::staff_active,
        crate::partner::notify_settings,
        crate::partner::notify_settings_update,
        crate::partner::contacts,
        crate::partner::contact_create,
        crate::partner::contact_verify,
        crate::partner::contact_delete,
        crate::admin::merchant_partner_notices,
        crate::admin::send_merchant_partner_notice,
        crate::admin::record_refund_holder,
        crate::admin::message_templates,
        crate::admin::message_template,
        crate::admin::save_message_template,
        crate::admin::preview_message_template,
        crate::admin::terms,
        crate::admin::create_term,
        crate::admin::launch_check,
        crate::admin::no_show_reports,
        crate::admin::decide_no_show,
        crate::admin::merchant_accounts,
        crate::admin::create_merchant_account,
        crate::admin::reset_merchant_password,
        crate::admin::set_merchant_account_active,
        crate::admin::login,
        crate::admin::me,
        crate::admin::products,
        crate::admin::product,
        crate::admin::upload_image,
        crate::admin::upload_mms_image,
        crate::admin::product_mms_preview,
        crate::admin::product_test_send,
        crate::admin::product_delivery,
        crate::admin::product_detail,
        crate::admin::product_detail_review,
        crate::admin::product_detail_reject,
        crate::admin::product_detail_discard,
        crate::admin::partner_settlements,
        crate::admin::generate_partner_settlements,
        crate::admin::partner_settlement,
        crate::admin::partner_statement,
        crate::admin::confirm_partner_settlement,
        crate::admin::partner_settlement_paid,
        crate::admin::flight_affiliate,
        crate::admin::record_flight_affiliate,
        crate::admin::flight_affiliate_received,
        crate::admin::orders,
        crate::admin::order,
        crate::admin::coupons,
        crate::admin::coupon,
        crate::admin::reveal_coupon_code,
        crate::admin::resend_coupon,
        crate::admin::reissue_coupon_link,
        crate::admin::refunds,
        crate::admin::refund,
        crate::admin::approve_refund,
        crate::admin::verify_refund_holder,
        crate::admin::reveal_refund_account,
        crate::admin::mark_refund_paid,
        crate::admin::reject_refund,
        crate::admin::resolve_refund,
        crate::admin::expiry_notice_settings,
        crate::admin::update_expiry_notice_settings,
        crate::admin::run_expiry_notice,
        crate::admin::merchants,
        crate::admin::merchant_refund_preview,
        crate::admin::merchant_refund_all,
        crate::admin::vendors,
        crate::admin::vendor_refund_preview,
        crate::admin::vendor_refund_all,
        crate::admin::merchant_settle_account,
        crate::admin::set_merchant_settle_account,
        crate::admin::settlements,
        crate::admin::generate_settlements,
        crate::admin::settlement,
        crate::admin::confirm_settlement,
        crate::admin::mark_settlement_paid,
        crate::admin::settlement_csv,
        crate::admin::settlement_transfers_csv,
        crate::admin::notifications,
        crate::admin::otp_overview,
        crate::admin::logout,
        crate::admin::banned_word_list,
        crate::admin::banned_word_add,
        crate::admin::banned_word_remove,
        crate::admin::banned_word_check,
        crate::admin::templates,
        crate::admin::create_template,
        crate::admin::template,
        crate::admin::save_template,
        crate::admin::preview_template,
        crate::admin::test_send,
        crate::admin::publish,
        crate::admin::versions,
        crate::admin::republish,
    ),
    components(schemas(crate::error::Problem)),
    modifiers(&BearerAuth),
    tags((name = "catalog", description = "전시"), (name = "auth", description = "휴대폰 인증·약관"), (name = "orders", description = "주문·결제"), (name = "booking", description = "숙소·렌터카 예약, 항공 연결"), (name = "coupon", description = "받는 분 쿠폰 페이지·연장"), (name = "me", description = "휴대폰 번호로 내 주문·내 이용권"), (name = "admin", description = "운영 어드민 (/api/admin/v1)"))
)]
pub struct ApiDoc;

struct BearerAuth;

impl utoipa::Modify for BearerAuth {
    fn modify(&self, openapi: &mut utoipa::openapi::OpenApi) {
        use utoipa::openapi::security::{HttpAuthScheme, HttpBuilder, SecurityScheme};
        let components = openapi.components.get_or_insert_with(Default::default);
        components.add_security_scheme(
            "bearer",
            SecurityScheme::Http(
                HttpBuilder::new()
                    .scheme(HttpAuthScheme::Bearer)
                    .bearer_format("JWT")
                    .build(),
            ),
        );
    }
}

pub fn spec() -> utoipa::openapi::OpenApi {
    ApiDoc::openapi()
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    /// operationId가 겹치면 클라이언트 타입 생성기가 한쪽 응답 타입으로 덮어쓴다.
    #[test]
    fn operation_ids_are_unique() {
        let spec = super::spec();
        let mut seen = HashSet::new();
        for item in spec.paths.paths.values() {
            for op in [&item.get, &item.post, &item.put, &item.patch, &item.delete]
                .into_iter()
                .flatten()
            {
                let id = op.operation_id.clone().unwrap_or_default();
                assert!(seen.insert(id.clone()), "operationId 중복: {id}");
            }
        }
    }
}
