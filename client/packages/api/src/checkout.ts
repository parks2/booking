// 주문서·결제 화면의 순수 로직. 웹과 앱이 같은 규칙으로 보여 준다 (vitest로 검증)
import type { Schemas } from "./client";

export type OrderView = Schemas["OrderView"];
export type QuoteView = Schemas["QuoteView"];
export type PolicyRule = Schemas["PolicyRuleView"];
export type Term = Schemas["Term"];
export type StayGroup = Schemas["StayGroup"];
export type OfferView = Schemas["OfferView"];

/** 선물 받는 사람은 주문당 최대 50명 (BR-20) */
export const MAX_RECIPIENTS = 50;
export const MAX_MESSAGE = 200;
/** 예약 품목은 주문당 3개까지 (서버 TOO_MANY_BOOKINGS) */
export const MAX_BOOKINGS = 3;

/** 메시지 카드 템플릿 (Recipients 목업) */
export const MESSAGE_CARDS = [
  { code: "thanks", label: "고마워요", text: "늘 고마워요. 작은 선물이에요." },
  { code: "birthday", label: "생일 축하", text: "생일 축하해요! 즐거운 하루 보내요." },
  { code: "trip", label: "좋은 여행", text: "좋은 여행 되세요!" },
  { code: "cheer", label: "응원해요", text: "늘 응원해요. 힘내요!" },
] as const;

const PHONE = /^01[016789]\d{7,8}$/;

/** 숫자만 남긴다. +82 10… 도 010…으로 */
export function normalizePhone(input: string): string {
  let d = input.replace(/\D/g, "");
  if (d.startsWith("8210")) d = `0${d.slice(2)}`;
  return d;
}

export function isPhone(input: string): boolean {
  return PHONE.test(normalizePhone(input));
}

export function formatPhone(input: string): string {
  const d = normalizePhone(input);
  if (d.length === 11) return `${d.slice(0, 3)}-${d.slice(3, 7)}-${d.slice(7)}`;
  if (d.length === 10) return `${d.slice(0, 3)}-${d.slice(3, 6)}-${d.slice(6)}`;
  return d;
}

/**
 * 여러 번호를 한 번에 붙여 넣을 때: 쉼표·줄바꿈·세미콜론으로 나누고,
 * 한 덩어리가 번호가 아니면 공백으로 한 번 더 나눈다 ("010 1234 5678"과 "010.. 010.." 모두 받는다).
 * 같은 번호는 한 번만, 형식이 틀린 건 따로 돌려준다.
 */
export function parsePhones(text: string): { valid: string[]; invalid: string[] } {
  const valid: string[] = [];
  const invalid: string[] = [];
  const take = (raw: string) => {
    const d = normalizePhone(raw);
    if (!PHONE.test(d)) return false;
    if (!valid.includes(d)) valid.push(d);
    return true;
  };
  for (const chunk of text.split(/[,;\n]+/)) {
    const c = chunk.trim();
    if (!c || take(c)) continue;
    for (const part of c.split(/\s+/)) if (part && !take(part)) invalid.push(part);
  }
  return { valid, invalid };
}

/** 약관 종류 → 화면 이름 */
export function termLabel(kind: string): string {
  switch (kind) {
    case "service":
      return "이용약관";
    case "privacy":
      return "개인정보 수집·이용";
    case "refund":
      return "쿠폰 취소·환불 규정";
    case "travel_terms":
      return "여행 상품 약관";
    case "privacy_third_party":
      return "숙소·렌터카에 이용자 이름·연락처 제공";
    case "marketing":
      return "혜택 알림 받기";
    case "privacy_recipient_refund":
      return "환불 계좌 정보 수집·이용";
    default:
      return kind;
  }
}

/** 주문 구성에 따라 동의받아야 하는 필수 약관 (서버 orders.rs와 같은 규칙) */
export function requiredTerms(terms: Term[], has: { coupon: boolean; booking: boolean }): Term[] {
  const kinds = ["service", "privacy"];
  if (has.coupon) kinds.push("refund");
  if (has.booking) kinds.push("travel_terms", "privacy_third_party");
  return terms.filter((t) => t.required && kinds.includes(t.kind)).sort((a, b) => kinds.indexOf(a.kind) - kinds.indexOf(b.kind));
}

const DAYS = ["일", "월", "화", "수", "목", "금", "토"];

/** 한국 시간 기준 "12.20(토) 15:00" */
export function kstText(iso: string, withTime = true): string {
  const t = new Date(new Date(iso).getTime() + 9 * 3600_000);
  const md = `${t.getUTCMonth() + 1}.${String(t.getUTCDate()).padStart(2, "0")}(${DAYS[t.getUTCDay()]})`;
  if (!withTime) return md;
  return `${md} ${String(t.getUTCHours()).padStart(2, "0")}:${String(t.getUTCMinutes()).padStart(2, "0")}`;
}

/** 숙소·렌터카 기간 "12.20(토) 15:00 – 12.21(일) 11:00" */
export function periodText(startAt: string, endAt: string): string {
  return `${kstText(startAt)} – ${kstText(endAt)}`;
}

/** 서버 정책 구간(until 이전 취소 시 refundBps)을 사람이 읽는 문장으로 */
export function policyLines(rules: PolicyRule[]): string[] {
  if (rules.length === 0) return ["예약 후 취소·환불이 안 돼요"];
  const sorted = [...rules].sort((a, b) => a.until.localeCompare(b.until));
  // 서버의 until은 "그 시각 전까지" 취소하면 refundBps 환불
  const lines = sorted.map((r) => {
    const pct = r.refundBps >= 10_000 ? "전액 환불" : `${Math.floor(r.refundBps / 100)}% 환불`;
    return `${kstText(r.until)} 전까지 ${pct}`;
  });
  lines.push("이후 환불 불가");
  return lines;
}

/** 쿠폰 취소 규정 한 줄 (BR-40·42) */
export const COUPON_POLICY = "받은 날부터 7일 안 전액 취소, 만료 후 90~95% 환불";

export function bookingStatusLabel(status: string): string {
  switch (status) {
    case "pending_payment":
      return "결제 대기";
    case "booking":
    case "needs_review":
      return "확정 중";
    case "awaiting_approval":
      return "숙소 승인 대기";
    case "confirmed":
      return "예약 확정";
    case "cancel_requested":
      return "취소 중";
    case "cancelled":
    case "cancelled_by_supplier":
      return "취소됨";
    case "failed":
      return "확정 실패 · 전액 환불";
    case "expired":
      return "결제 시간 만료";
    default:
      return "이용 완료";
  }
}

/** 확정을 기다리는 예약인가 (ConfirmWait 화면) */
export function bookingPending(status: string): boolean {
  return status === "pending_payment" || status === "booking" || status === "needs_review" || status === "awaiting_approval";
}

export function deliveryLabel(delivery: string): string {
  switch (delivery) {
    case "delivered":
      return "발송 완료";
    case "failed":
      return "발송 실패";
    default:
      return "발송 중";
  }
}

/** 더 기다릴 게 없으면 주문 폴링을 멈춘다 */
export function orderSettled(o: OrderView): boolean {
  if (o.status === "failed") return true;
  if (o.paymentStatus === "confirming" || o.status === "awaiting_payment") return false;
  if (o.bookings.some((b) => bookingPending(b.status))) return false;
  return o.recipients.every((r) => r.delivery === "delivered" || r.delivery === "failed");
}

/** 결제 후 첫 화면: 확정 대기 예약이 있으면 ConfirmWait, 아니면 Complete */
export function afterPayScreen(o: OrderView): "confirm-wait" | "complete" {
  return o.bookings.some((b) => bookingPending(b.status)) ? "confirm-wait" : "complete";
}

/** Idempotency-Key: 같은 버튼을 두 번 눌러도 같은 키를 보내야 하므로 화면이 한 번 만들어 들고 있는다 */
export function newIdempotencyKey(): string {
  const c = (globalThis as { crypto?: { randomUUID?: () => string } }).crypto;
  if (c?.randomUUID) return c.randomUUID();
  // React Native 구버전 등 randomUUID가 없을 때
  return "xxxxxxxx-xxxx-4xxx-yxxx-xxxxxxxxxxxx".replace(/[xy]/g, (ch) => {
    const r = (Math.random() * 16) | 0;
    return (ch === "x" ? r : (r & 0x3) | 0x8).toString(16);
  });
}

/** 오늘(KST) 기준 n일 뒤 "YYYY-MM-DD" */
export function kstDateAfter(days: number, now = new Date()): string {
  const t = new Date(now.getTime() + 9 * 3600_000 + days * 86_400_000);
  return t.toISOString().slice(0, 10);
}

export function nights(checkIn: string, checkOut: string): number {
  return Math.round((Date.parse(checkOut) - Date.parse(checkIn)) / 86_400_000);
}

export const MAX_SELF_QUANTITY = 10;

/** 주문서에 담긴 것. 웹은 sessionStorage에 넣어 토스 결제창에서 돌아와도 이어진다 */
export type CheckoutDraft = {
  purpose: "self" | "gift";
  coupon?: { productId: string; name: string; brand: string; unitPrice: number; validDays: number; quantity: number };
  bookings: { quote: QuoteView; guestName?: string }[];
  recipients: string[];
  messageCard?: { templateCode: string; senderName: string; message: string };
};

export function couponCount(d: CheckoutDraft): number {
  if (!d.coupon) return 0;
  return d.purpose === "gift" ? d.recipients.length : d.coupon.quantity;
}

export function draftTotals(d: CheckoutDraft): { booking: number; coupon: number; total: number } {
  const booking = d.bookings.reduce((s, b) => s + b.quote.amount, 0);
  const coupon = d.coupon ? d.coupon.unitPrice * couponCount(d) : 0;
  return { booking, coupon, total: booking + coupon };
}

export type CreateOrderRequest = Schemas["CreateOrderRequest"];

/** 화면 상태 → POST /orders 본문 */
export function toOrderRequest(
  d: CheckoutDraft,
  buyer: { name: string; phone: string },
  agreedTermIds: string[],
): CreateOrderRequest {
  const items: CreateOrderRequest["items"] = [];
  if (d.coupon) {
    items.push({ type: "coupon", productId: d.coupon.productId, quantity: d.purpose === "gift" ? 1 : d.coupon.quantity });
  }
  for (const b of d.bookings) {
    items.push({
      type: b.quote.kind,
      quantity: 1,
      quoteId: b.quote.quoteId,
      guest: { name: (b.guestName ?? buyer.name).trim() },
    });
  }
  return {
    purpose: d.purpose,
    items,
    buyer: { name: buyer.name.trim(), phone: normalizePhone(buyer.phone) },
    agreedTermIds,
    recipients: d.purpose === "gift" ? d.recipients.map((phone) => ({ phone })) : [],
    messageCard: d.purpose === "gift" ? (d.messageCard ?? null) : null,
  };
}

/** 결제 전에 막을 것 (서버도 같은 검사를 한다). 문제없으면 null */
export function draftProblem(d: CheckoutDraft): string | null {
  if (!d.coupon && d.bookings.length === 0) return "담긴 상품이 없어요";
  if (d.bookings.length > MAX_BOOKINGS) return `예약은 한 번에 ${MAX_BOOKINGS}개까지예요`;
  if (d.purpose === "gift") {
    if (d.bookings.length > 0) return "예약은 선물할 수 없어요";
    if (d.recipients.length === 0) return "받는 분 번호를 넣어 주세요";
    if (d.recipients.length > MAX_RECIPIENTS) return `받는 분은 ${MAX_RECIPIENTS}명까지예요`;
    const card = d.messageCard;
    if (card && (card.senderName.length > 20 || card.message.length > MAX_MESSAGE))
      return "카드는 보내는 사람 20자, 메시지 200자까지예요";
  }
  if (d.coupon && d.purpose === "self" && (d.coupon.quantity < 1 || d.coupon.quantity > MAX_SELF_QUANTITY))
    return `나에게 구매는 ${MAX_SELF_QUANTITY}개까지예요`;
  const expired = d.bookings.find((b) => Date.parse(b.quote.expiresAt) <= Date.now());
  if (expired) return "예약 견적 시간이 지났어요. 다시 골라 주세요";
  return null;
}
