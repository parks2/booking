// 내 주문·내 이용권 화면 규칙 (웹·앱 공용)
import type { Schemas } from "./client";

export type Trips = Schemas["Trips"];
export type TripCoupon = Schemas["TripCoupon"];
export type TripBooking = Schemas["TripBooking"];
export type OrderSummary = Schemas["OrderSummary"];
export type BookingView = Schemas["BookingView"];
export type CouponPage = Schemas["CouponPage"];

const DONE_BOOKING = ["cancelled", "cancelled_by_supplier", "failed", "completed", "no_show"];

/** 사용 가능(앞으로 쓸 것) / 지난 내역으로 나눈다 */
export function splitTrips(t: Trips, now = new Date(t.serverTime)) {
  const live = (b: TripBooking) => !DONE_BOOKING.includes(b.status) && Date.parse(b.endAt) > now.getTime();
  const usable = (c: TripCoupon) => c.status === "active" || c.status === "issuing" || c.status === "refund_pending";
  return {
    upcoming: { bookings: t.bookings.filter(live), coupons: t.coupons.filter(usable) },
    past: { bookings: t.bookings.filter((b) => !live(b)), coupons: t.coupons.filter((c) => !usable(c)) },
  };
}

export function couponStatusLabel(status: string): string {
  switch (status) {
    case "issuing":
      return "발급 중";
    case "active":
      return "사용 가능";
    case "used":
      return "사용 완료";
    case "expired":
      return "기간 만료";
    case "refund_pending":
      return "취소 처리 중";
    case "cancelled":
    case "refunded":
      return "취소됨";
    default:
      return "발급 실패";
  }
}

export function orderStatusLabel(status: string): string {
  switch (status) {
    case "pending_payment":
      return "결제 대기";
    case "paid":
      return "결제 완료";
    case "partially_refunded":
      return "일부 취소";
    case "refunded":
      return "전체 취소";
    case "payment_failed":
      return "결제 실패";
    default:
      return "결제 시간 만료";
  }
}

/** 유효기간 D-day (한국 날짜 기준). 0 = 오늘까지 */
export function daysLeft(validUntil: string, now = new Date()): number {
  const today = new Date(now.getTime() + 9 * 3600_000).toISOString().slice(0, 10);
  return Math.round((Date.parse(validUntil) - Date.parse(today)) / 86_400_000);
}

export function validText(validUntil: string, now = new Date()): string {
  const d = daysLeft(validUntil, now);
  const date = validUntil.replaceAll("-", ".");
  if (d < 0) return `${date}까지였어요`;
  if (d === 0) return `${date}까지 · 오늘 마감`;
  return `${date}까지 · D-${d}`;
}

/** 청약철회 버튼을 보여 줄 쿠폰 (서버가 최종 판단: 7일·미사용, BR-40) */
export function withdrawable(couponStatus: string | null | undefined): boolean {
  return couponStatus === "active";
}

/** 받는 분 쿠폰 페이지 동작 이름 */
export function couponActionLabel(type: string): string {
  switch (type) {
    case "resend":
      return "문자로 다시 받기";
    case "extend":
      return "유효기간 연장";
    case "withdraw":
      return "구매 취소";
    case "refund":
      return "환불 신청";
    default:
      return type;
  }
}

/** "1234-5678-9012" 처럼 읽기 쉽게 (서버 codeFormatted가 없을 때) */
export function groupCode(code: string): string {
  return code.replace(/(.{4})(?=.)/g, "$1-");
}
