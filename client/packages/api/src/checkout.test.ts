import { describe, expect, it } from "vitest";
import {
  afterPayScreen,
  draftProblem,
  draftTotals,
  formatPhone,
  kstText,
  orderSettled,
  parsePhones,
  periodText,
  policyLines,
  requiredTerms,
  toOrderRequest,
  type CheckoutDraft,
  type OrderView,
  type QuoteView,
} from "./checkout";

const quote = (over: Partial<QuoteView> = {}): QuoteView => ({
  quoteId: "q1",
  kind: "stay",
  itemName: "속초 바다뷰 호텔",
  optionName: "오션뷰 더블",
  startAt: "2026-12-20T06:00:00Z",
  endAt: "2026-12-21T02:00:00Z",
  guests: 2,
  amount: 128000,
  changed: false,
  cancelPolicy: [],
  expiresAt: new Date(Date.now() + 600_000).toISOString(),
  conditions: [],
  ...over,
});

const coupon = { productId: "p1", name: "서핑 입문 강습 1인", brand: "양양", unitPrice: 45000, validDays: 365, quantity: 1 };

describe("phones", () => {
  it("여러 번호 붙여 넣기", () => {
    const r = parsePhones("010-1111-2222, 01033334444\n+82 10 5555 6666\n010-1111-2222 0101");
    expect(r.valid).toEqual(["01011112222", "01033334444", "01055556666"]);
    expect(r.invalid).toEqual(["0101"]);
  });
  it("보기 좋게", () => {
    expect(formatPhone("01012345678")).toBe("010-1234-5678");
  });
});

describe("시간", () => {
  it("KST로 보여 준다", () => {
    expect(kstText("2026-12-20T06:00:00Z")).toBe("12.20(일) 15:00");
    expect(periodText("2026-12-20T06:00:00Z", "2026-12-21T02:00:00Z")).toBe("12.20(일) 15:00 – 12.21(월) 11:00");
  });
  it("취소 규정 문장", () => {
    expect(
      policyLines([
        { until: "2026-12-18T06:00:00Z", refundBps: 5000 },
        { until: "2026-12-17T06:00:00Z", refundBps: 10000 },
      ]),
    ).toEqual(["12.17(목) 15:00 전까지 전액 환불", "12.18(금) 15:00 전까지 50% 환불", "이후 환불 불가"]);
    expect(policyLines([])).toEqual(["예약 후 취소·환불이 안 돼요"]);
  });
});

describe("주문서", () => {
  it("합계와 요청 본문 (예약 + 쿠폰 나에게)", () => {
    const d: CheckoutDraft = { purpose: "self", coupon, bookings: [{ quote: quote() }], recipients: [] };
    expect(draftTotals(d)).toEqual({ booking: 128000, coupon: 45000, total: 173000 });
    const body = toOrderRequest(d, { name: " 김여기 ", phone: "010-1111-2222" }, ["t1"]);
    expect(body.buyer).toEqual({ name: "김여기", phone: "01011112222" });
    expect(body.items).toEqual([
      { type: "coupon", productId: "p1", quantity: 1 },
      { type: "stay", quantity: 1, quoteId: "q1", guest: { name: "김여기" } },
    ]);
    expect(body.recipients).toEqual([]);
    expect(body.messageCard).toBeNull();
  });
  it("선물은 받는 사람 수만큼", () => {
    const d: CheckoutDraft = {
      purpose: "gift",
      coupon,
      bookings: [],
      recipients: ["01011112222", "01033334444"],
      messageCard: { templateCode: "thanks", senderName: "민수", message: "고마워" },
    };
    expect(draftTotals(d).total).toBe(90000);
    const body = toOrderRequest(d, { name: "민수", phone: "01099998888" }, []);
    expect(body.recipients).toHaveLength(2);
    expect(body.items[0]).toEqual({ type: "coupon", productId: "p1", quantity: 1 });
    expect(draftProblem(d)).toBeNull();
  });
  it("막을 것", () => {
    expect(draftProblem({ purpose: "self", bookings: [], recipients: [] })).toBe("담긴 상품이 없어요");
    expect(draftProblem({ purpose: "gift", coupon, bookings: [{ quote: quote() }], recipients: ["01011112222"] })).toBe(
      "예약은 선물할 수 없어요",
    );
    expect(
      draftProblem({ purpose: "self", bookings: [{ quote: quote({ expiresAt: "2020-01-01T00:00:00Z" }) }], recipients: [] }),
    ).toMatch(/견적 시간/);
  });
  it("필수 약관은 주문 구성에 따라", () => {
    const terms = ["service", "privacy", "refund", "marketing", "travel_terms", "privacy_third_party"].map((kind) => ({
      id: kind,
      kind,
      version: "1",
      required: kind !== "marketing",
      bodyUrl: "",
    }));
    expect(requiredTerms(terms, { coupon: true, booking: false }).map((t) => t.kind)).toEqual(["service", "privacy", "refund"]);
    expect(requiredTerms(terms, { coupon: false, booking: true }).map((t) => t.kind)).toEqual([
      "service",
      "privacy",
      "travel_terms",
      "privacy_third_party",
    ]);
  });
});

describe("결제 후", () => {
  const order = (over: Partial<OrderView>): OrderView => ({
    orderNo: "Y1",
    status: "paid",
    purpose: "self",
    total: 1,
    refundedTotal: 0,
    paymentDueAt: "",
    items: [],
    recipients: [],
    bookings: [],
    refunds: [],
    serverTime: "",
    ...over,
  });
  const booking = (status: string) => ({
    bookingNo: "B1",
    kind: "stay",
    status,
    itemName: "",
    optionName: "",
    startAt: "",
    endAt: "",
    amount: 1,
  });
  it("확정 대기 예약이 있으면 ConfirmWait", () => {
    expect(afterPayScreen(order({ bookings: [booking("booking")] }))).toBe("confirm-wait");
    expect(afterPayScreen(order({ bookings: [booking("confirmed")] }))).toBe("complete");
  });
  it("발송·확정이 끝나면 폴링 멈춤", () => {
    expect(orderSettled(order({ recipients: [{ recipientMasked: "", delivery: "accepted" }] }))).toBe(false);
    expect(orderSettled(order({ recipients: [{ recipientMasked: "", delivery: "delivered" }], bookings: [booking("confirmed")] }))).toBe(
      true,
    );
    expect(orderSettled(order({ bookings: [booking("awaiting_approval")] }))).toBe(false);
  });
});
