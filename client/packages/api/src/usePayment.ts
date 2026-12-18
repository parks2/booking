// 결제창에서 돌아온 뒤: 금액 대조 → 승인(멱등) → 주문 열람 토큰 보관
import { useEffect, useRef, useState } from "react";
import { useConfirmPayment } from "./hooks";
import { errorMessage } from "./useCheckout";
import type { CheckoutStore } from "./store";

export type PaymentReturn = { paymentKey: string; orderId: string; amount: number };

export function usePaymentReturn(ret: PaymentReturn | null, store: CheckoutStore) {
  const confirm = useConfirmPayment();
  const [state, setState] = useState<
    { step: "confirming" } | { step: "done"; orderNo: string } | { step: "error"; message: string; retry: boolean }
  >({ step: "confirming" });
  const started = useRef(false);

  const run = async () => {
    if (!ret) return setState({ step: "error", message: "결제 정보를 찾지 못했어요", retry: false });
    // 이미 승인한 주문이면 다시 부르지 않는다 (새로고침)
    if (store.orderToken(ret.orderId)) return setState({ step: "done", orderNo: ret.orderId });
    const pending = store.pending(ret.orderId);
    const guest = store.guest();
    if (!pending || !guest) {
      return setState({ step: "error", message: "주문 정보를 찾지 못했어요. 휴대폰 번호로 주문을 조회해 주세요", retry: false });
    }
    // 결제창이 돌려준 금액이 주문 금액과 다르면 승인하지 않는다 (토스 권고)
    if (pending.amount !== ret.amount) {
      return setState({ step: "error", message: "결제 금액이 주문과 달라요. 결제는 승인되지 않았어요", retry: false });
    }
    setState({ step: "confirming" });
    try {
      const r = await confirm.mutateAsync({ ...ret, token: guest.token, idempotencyKey: pending.confirmKey });
      store.saveOrderToken(r.orderNo, r.orderAccessToken);
      store.clearDraft();
      setState({ step: "done", orderNo: r.orderNo });
    } catch (e) {
      const status = (e as { status?: number }).status ?? 0;
      // 402 결제 거절·409 이미 처리됨은 다시 눌러도 같다. 네트워크·5xx만 재시도
      setState({ step: "error", message: errorMessage(e), retry: status === 0 || status >= 500 });
    }
  };

  useEffect(() => {
    if (started.current) return;
    started.current = true;
    void run();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  return { state, retry: run };
}
