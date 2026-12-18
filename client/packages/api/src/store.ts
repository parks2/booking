// 주문서 상태 보관. 웹은 sessionStorage(토스 결제창 리다이렉트를 견딘다)·localStorage, 앱은 메모리를 넘긴다.
import type { CheckoutDraft } from "./checkout";

export interface KV {
  get(key: string): string | null;
  set(key: string, value: string): void;
  remove(key: string): void;
}

/** 앱(1단계 내부 테스트)과 테스트용 */
export function memoryKV(): KV {
  const m = new Map<string, string>();
  return {
    get: (k) => m.get(k) ?? null,
    set: (k, v) => void m.set(k, v),
    remove: (k) => void m.delete(k),
  };
}

export type GuestSession = { token: string; phone: string; expiresAt: number };
/** 결제창으로 떠나기 전 기록. 돌아와서 금액 대조·승인 멱등 키에 쓴다 */
export type PendingPayment = { orderNo: string; amount: number; confirmKey: string };
export type BuyerMemory = { name: string; phone: string };
/** 마지막 주문 시도. 같은 본문이면 같은 Idempotency-Key로 보내 주문이 두 건 생기지 않게 한다 */
export type OrderAttempt = { body: string; key: string; dueAt?: string };

function read<T>(kv: KV, key: string): T | null {
  const raw = kv.get(key);
  if (!raw) return null;
  try {
    return JSON.parse(raw) as T;
  } catch {
    kv.remove(key);
    return null;
  }
}

/**
 * session: 이번 결제 흐름 동안만 (주문서·인증 토큰·주문 열람 토큰)
 * durable: "다음에도 자동 입력" 구매자 정보, 최근 받는 사람
 */
export function checkoutStore(session: KV, durable: KV = session) {
  return {
    draft: () => read<CheckoutDraft>(session, "checkout.draft"),
    saveDraft: (d: CheckoutDraft) => session.set("checkout.draft", JSON.stringify(d)),
    clearDraft: () => {
      session.remove("checkout.draft");
      session.remove("checkout.attempt");
      session.remove("checkout.agreed");
    },

    /** 만료 1분 전부터는 없는 것으로 본다 */
    guest: (phone?: string): GuestSession | null => {
      const g = read<GuestSession>(session, "checkout.guest");
      if (!g || g.expiresAt - 60_000 < Date.now()) return null;
      if (phone !== undefined && g.phone !== phone) return null;
      return g;
    },
    saveGuest: (g: GuestSession) => session.set("checkout.guest", JSON.stringify(g)),
    /** 다른 번호로 보기·공용 기기에서 나가기 */
    clearGuest: () => session.remove("checkout.guest"),

    /** 결제 기한이 지난 시도는 버린다 (같은 키로 다시 보내면 만료된 주문이 돌아온다) */
    attempt: (): OrderAttempt | null => {
      const a = read<OrderAttempt>(session, "checkout.attempt");
      return a && (!a.dueAt || Date.parse(a.dueAt) > Date.now()) ? a : null;
    },
    saveAttempt: (a: OrderAttempt) => session.set("checkout.attempt", JSON.stringify(a)),
    agreed: () => read<string[]>(session, "checkout.agreed") ?? [],
    saveAgreed: (ids: string[]) => session.set("checkout.agreed", JSON.stringify(ids)),

    pending: (orderNo: string) => {
      const p = read<PendingPayment>(session, "checkout.pending");
      return p && p.orderNo === orderNo ? p : null;
    },
    savePending: (p: PendingPayment) => session.set("checkout.pending", JSON.stringify(p)),

    orderToken: (orderNo: string) => session.get(`order.token.${orderNo}`),
    saveOrderToken: (orderNo: string, token: string) => session.set(`order.token.${orderNo}`, token),

    /** 자동 입력을 켰으면 저장해 둔 값, 아니면 이번 결제 흐름에서 쓴 값 */
    buyer: () => read<BuyerMemory>(durable, "checkout.buyer") ?? read<BuyerMemory>(session, "checkout.buyer"),
    rememberBuyer: () => !!read<BuyerMemory>(durable, "checkout.buyer"),
    saveSessionBuyer: (b: BuyerMemory) => session.set("checkout.buyer", JSON.stringify(b)),
    saveBuyer: (b: BuyerMemory | null) =>
      b ? durable.set("checkout.buyer", JSON.stringify(b)) : durable.remove("checkout.buyer"),

    recentRecipients: () => read<string[]>(durable, "gift.recent") ?? [],
    rememberRecipients: (phones: string[]) => {
      const prev = read<string[]>(durable, "gift.recent") ?? [];
      const next = [...phones, ...prev.filter((p) => !phones.includes(p))].slice(0, 10);
      durable.set("gift.recent", JSON.stringify(next));
    },
  };
}

export type CheckoutStore = ReturnType<typeof checkoutStore>;
