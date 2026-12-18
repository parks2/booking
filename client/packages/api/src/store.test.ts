import { describe, expect, it } from "vitest";
import { checkoutStore, memoryKV } from "./store";

describe("checkoutStore", () => {
  it("인증 토큰은 같은 번호·유효기간 안에서만", () => {
    const s = checkoutStore(memoryKV());
    s.saveGuest({ token: "t", phone: "01011112222", expiresAt: Date.now() + 600_000 });
    expect(s.guest("01011112222")?.token).toBe("t");
    expect(s.guest("01033334444")).toBeNull();
    s.saveGuest({ token: "t", phone: "01011112222", expiresAt: Date.now() + 30_000 });
    expect(s.guest()).toBeNull();
  });
  it("최근 받는 사람은 앞으로, 10명까지", () => {
    const s = checkoutStore(memoryKV());
    s.rememberRecipients(["01000000001", "01000000002"]);
    s.rememberRecipients(["01000000002", "01000000003"]);
    expect(s.recentRecipients()).toEqual(["01000000002", "01000000003", "01000000001"]);
  });
  it("결제 대기 기록은 주문번호가 맞을 때만", () => {
    const s = checkoutStore(memoryKV());
    s.savePending({ orderNo: "Y1", amount: 100, confirmKey: "k" });
    expect(s.pending("Y1")?.amount).toBe(100);
    expect(s.pending("Y2")).toBeNull();
  });
});

describe("주문 시도", () => {
  it("결제 기한이 지난 시도는 버린다", () => {
    const s = checkoutStore(memoryKV());
    s.saveAttempt({ body: "{}", key: "k", dueAt: new Date(Date.now() + 60_000).toISOString() });
    expect(s.attempt()?.key).toBe("k");
    s.saveAttempt({ body: "{}", key: "k", dueAt: "2020-01-01T00:00:00Z" });
    expect(s.attempt()).toBeNull();
    s.saveAgreed(["a"]);
    s.clearDraft();
    expect(s.agreed()).toEqual([]);
  });
});
