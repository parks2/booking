import { useEffect } from "react";
import { Link, useNavigate, useSearchParams } from "react-router-dom";
import { newIdempotencyKey, usePaymentReturn, won } from "@yeogi/api";
import { store } from "../checkout/store";
import { Bar } from "../components/Bar";

/**
 * 개발용 가짜 결제창 (PAYMENT_PROVIDER=mock). 토스와 같은 리다이렉트 규약으로 돌려보낸다:
 * 성공 → /pay/success?paymentKey&orderId&amount, 실패 → /pay/fail?code&message&orderId
 */
export function MockPayPage() {
  const [q] = useSearchParams();
  const nav = useNavigate();
  const orderId = q.get("orderId") ?? "";
  const amount = Number(q.get("amount") ?? 0);
  const back = (path: string, extra: Record<string, string>) => nav(`${path}?${new URLSearchParams({ orderId, ...extra })}`, { replace: true });
  return (
    <div className="screen">
      <div className="mockpay" role="dialog" aria-label="테스트 결제창">
        <span className="badge warn">개발 환경 · 테스트 결제</span>
        <h1 className="title">{q.get("orderName")}</h1>
        <p className="price big">{won(amount)}</p>
        <p className="muted small">주문번호 {orderId}. 실제 카드사로 가지 않아요. 운영에서는 이 자리에 토스페이먼츠 결제창이 떠요.</p>
        <button className="btn wide" onClick={() => back("/pay/success", { paymentKey: `mock_${newIdempotencyKey()}`, amount: String(amount) })}>
          결제 승인
        </button>
        <button className="btn ghost wide" onClick={() => back("/pay/fail", { code: "PAY_PROCESS_CANCELED", message: "결제를 취소했어요" })}>
          취소
        </button>
        <button className="btn ghost wide" onClick={() => back("/pay/fail", { code: "REJECT_CARD_COMPANY", message: "카드사에서 결제를 거절했어요" })}>
          카드사 거절 흉내
        </button>
      </div>
    </div>
  );
}

/** 결제창 성공 리다이렉트 → 승인 → 완료 화면 */
export function PaySuccessPage() {
  const [q] = useSearchParams();
  const nav = useNavigate();
  const paymentKey = q.get("paymentKey");
  const orderId = q.get("orderId");
  const amount = Number(q.get("amount"));
  const { state, retry } = usePaymentReturn(paymentKey && orderId && amount ? { paymentKey, orderId, amount } : null, store);

  const doneNo = state.step === "done" ? state.orderNo : null;
  useEffect(() => {
    // 기록을 남기지 않고 넘어간다: 뒤로 가기로 승인 화면에 돌아오지 않게
    if (doneNo) nav(`/orders/${doneNo}?paid=1`, { replace: true });
  }, [doneNo, nav]);
  return (
    <div className="screen">
      <Bar title="결제" back={false} />
      {state.step === "error" ? (
        <div className="state">
          <p role="alert">{state.message}</p>
          {state.retry ? (
            <button className="btn ghost" onClick={retry}>
              다시 시도
            </button>
          ) : (
            <Link className="btn ghost" to="/checkout">
              주문서로 돌아가기
            </Link>
          )}
        </div>
      ) : (
        <div className="state" aria-busy="true">
          결제를 확인하고 있어요. 이 화면을 닫지 마세요…
        </div>
      )}
    </div>
  );
}

/** 결제창 실패·취소 리다이렉트. 주문서는 그대로 남아 있다 */
export function PayFailPage() {
  const [q] = useSearchParams();
  const canceled = q.get("code") === "PAY_PROCESS_CANCELED";
  return (
    <div className="screen">
      <Bar title="결제" back={false} />
      <div className="state">
        <p role="alert">{canceled ? "결제를 취소했어요. 돈은 나가지 않았어요." : (q.get("message") ?? "결제가 완료되지 않았어요.")}</p>
        <p className="muted small">주문서는 그대로 있어요. 결제 시간이 남아 있으면 다시 결제할 수 있어요.</p>
        <Link className="btn" to="/checkout" replace>
          주문서로 돌아가기
        </Link>
      </div>
    </div>
  );
}
