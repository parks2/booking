import { Link } from "react-router-dom";
import { kstText, orderStatusLabel, useMyOrders, usePhoneAuth, won } from "@yeogi/api";
import { store } from "../checkout/store";
import { Bar } from "../components/Bar";
import { PhoneGate, SignedAs } from "../components/PhoneGate";
import { ErrorState, Loading } from "../components/States";
import { Expired } from "./TripsPage";

const tone = (s: string) => (s === "paid" ? "done" : s === "pending_payment" || s === "partially_refunded" ? "warn" : "fail");

/** 휴대폰 번호로 주문 조회 — 내가 산 주문 (선물 포함) */
export function OrdersPage() {
  const auth = usePhoneAuth(store);
  const orders = useMyOrders(auth.guest?.token);
  return (
    <div className="screen flow">
      <Bar title="주문 조회" />
      {!auth.guest ? (
        <PhoneGate auth={auth} title="휴대폰 번호로 주문 조회" lead="주문할 때 쓴 번호로 인증하면 주문 내역과 취소를 볼 수 있어요." />
      ) : orders.isPending ? (
        <Loading />
      ) : orders.isError ? (
        (orders.error as { status?: number }).status === 401 ? (
          <Expired onAgain={auth.signOut} />
        ) : (
          <ErrorState onRetry={() => orders.refetch()} />
        )
      ) : (
        <>
          <SignedAs auth={auth} />
          {orders.data.length === 0 && <div className="state">이 번호로 한 주문이 없어요.</div>}
          {orders.data.map((o) => (
            <Link key={o.orderNo} className="box" to={`/orders/${o.orderNo}`}>
              <div className="line sum">
                <span className="muted small">
                  {kstText(o.createdAt, false)} · {o.orderNo}
                </span>
                <span className={`badge ${tone(o.status)}`}>{orderStatusLabel(o.status)}</span>
              </div>
              <strong>{o.title}</strong>
              <div className="sum">
                <span className="muted small">
                  {[
                    o.bookingCount ? `예약 ${o.bookingCount}` : null,
                    o.purpose === "gift" ? `선물 ${o.recipientCount}명` : o.couponCount ? `쿠폰 ${o.couponCount}장` : null,
                  ]
                    .filter(Boolean)
                    .join(" · ")}
                </span>
                <span className="price">
                  {won(o.total)}
                  {o.refundedTotal > 0 && <s>환불 {won(o.refundedTotal)}</s>}
                </span>
              </div>
              {o.status === "pending_payment" && <p className="err">결제가 끝나지 않은 주문이에요. 결제 기한이 지나면 자동으로 취소돼요.</p>}
            </Link>
          ))}
        </>
      )}
    </div>
  );
}
