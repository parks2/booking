import { describe, expect, it } from "vitest";
import { daysLeft, groupCode, splitTrips, validText, type Trips } from "./mine";

const now = new Date("2026-12-18T03:00:00Z"); // KST 12.18 12:00

describe("내 이용권", () => {
  it("사용 가능 / 지난 내역", () => {
    const b = (bookingNo: string, status: string, endAt: string) => ({
      bookingNo,
      kind: "stay",
      status,
      itemName: "",
      optionName: "",
      startAt: "2026-12-01T06:00:00Z",
      endAt,
      amount: 1,
    });
    const c = (couponId: string, status: string) => ({
      couponId,
      status,
      productName: "",
      brand: "",
      validUntil: "2027-01-01",
      receivedAt: "",
    });
    const t: Trips = {
      serverTime: now.toISOString(),
      bookings: [b("B1", "confirmed", "2026-12-26T02:00:00Z"), b("B2", "confirmed", "2026-12-02T02:00:00Z"), b("B3", "cancelled", "2026-12-26T02:00:00Z")],
      coupons: [c("c1", "active"), c("c2", "used"), c("c3", "refund_pending")],
    };
    const s = splitTrips(t);
    expect(s.upcoming.bookings.map((x) => x.bookingNo)).toEqual(["B1"]);
    expect(s.past.bookings.map((x) => x.bookingNo)).toEqual(["B2", "B3"]);
    expect(s.upcoming.coupons.map((x) => x.couponId)).toEqual(["c1", "c3"]);
    expect(s.past.coupons.map((x) => x.couponId)).toEqual(["c2"]);
  });
  it("유효기간 D-day는 한국 날짜로", () => {
    expect(daysLeft("2026-12-18", now)).toBe(0);
    expect(daysLeft("2026-12-25", now)).toBe(7);
    expect(validText("2026-12-25", now)).toBe("2026.12.25까지 · D-7");
    expect(validText("2026-12-17", now)).toBe("2026.12.17까지였어요");
    // KST 자정 직후(UTC 전날 15:00)도 오늘로 본다
    expect(daysLeft("2026-12-19", new Date("2026-12-18T15:30:00Z"))).toBe(0);
  });
  it("코드 묶기", () => {
    expect(groupCode("123456789012")).toBe("1234-5678-9012");
  });
});
