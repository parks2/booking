// 결제창 열기. PAYMENT_PROVIDER와 맞춰 VITE_PAYMENT_PROVIDER=mock(기본)|toss
import type { Placed } from "@yeogi/api";

export const provider = (import.meta.env.VITE_PAYMENT_PROVIDER ?? "mock") as "mock" | "toss";

type TossWidget = {
  requestPayment(req: {
    method: "CARD";
    amount: { currency: "KRW"; value: number };
    orderId: string;
    orderName: string;
    customerName?: string;
    successUrl: string;
    failUrl: string;
  }): Promise<void>;
};
type TossSdk = (clientKey: string) => { payment(o: { customerKey: string }): TossWidget };
declare global {
  interface Window {
    TossPayments?: TossSdk & { ANONYMOUS: string };
  }
}

function loadToss(): Promise<NonNullable<Window["TossPayments"]>> {
  if (window.TossPayments) return Promise.resolve(window.TossPayments);
  return new Promise((resolve, reject) => {
    const s = document.createElement("script");
    s.src = "https://js.tosspayments.com/v2/standard";
    s.onload = () => (window.TossPayments ? resolve(window.TossPayments) : reject(new Error("toss sdk")));
    s.onerror = () => reject(new Error("toss sdk"));
    document.head.appendChild(s);
  });
}

/**
 * 결제창으로 떠난다. 성공·실패 모두 /pay/success·/pay/fail로 돌아온다 (토스 리다이렉트 규약).
 * mock: 개발용 가짜 결제창(/pay/mock)이 같은 규약으로 돌려보낸다.
 */
export async function openPayment(p: Placed, navigate: (to: string) => void): Promise<void> {
  const q = new URLSearchParams({ orderId: p.orderNo, amount: String(p.amount), orderName: p.orderName });
  if (provider === "mock") return navigate(`/pay/mock?${q}`);
  const clientKey = import.meta.env.VITE_TOSS_CLIENT_KEY;
  if (!clientKey) throw new Error("VITE_TOSS_CLIENT_KEY가 없어요");
  const toss = await loadToss();
  await toss(clientKey)
    .payment({ customerKey: toss.ANONYMOUS })
    .requestPayment({
      method: "CARD",
      amount: { currency: "KRW", value: p.amount },
      orderId: p.orderNo,
      orderName: p.orderName,
      customerName: p.buyerName,
      successUrl: `${location.origin}/pay/success`,
      failUrl: `${location.origin}/pay/fail`,
    });
}
