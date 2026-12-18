import { Link, useParams } from "react-router-dom";
import { COUPON_STATUS_LABELS, DELIVERY_MODE_LABELS, errorMessage, ORDER_STATUS_LABELS, useAdminOrder, won } from "@yeogi/api";
import { NotificationTable } from "./Notifications";

export function OrderPage() {
  const { orderNo = "" } = useParams();
  const o = useAdminOrder(orderNo);
  if (o.isPending) return <p className="muted">불러오는 중…</p>;
  if (o.isError) return <p className="err">{errorMessage(o.error)}</p>;
  const d = o.data;
  return (
    <>
      <p className="small"><Link to="/orders">← 주문</Link></p>
      <h1>{d.orderNo} <span className="badge">{ORDER_STATUS_LABELS[d.status] ?? d.status}</span></h1>
      <div className="grid2">
        <section className="panel">
          <h2>주문</h2>
          <dl className="kv">
            <dt>종류</dt><dd>{d.purpose === "gift" ? "선물" : "본인 구매"}{d.cardSender && ` · 카드 보낸 사람 ${d.cardSender}`}</dd>
            <dt>구매자</dt><dd>{d.buyerName ?? "—"} · {d.buyerPhoneMasked}</dd>
            <dt>주문 시각</dt><dd>{new Date(d.createdAt).toLocaleString("ko-KR")}</dd>
            <dt>상품</dt>
            <dd>{d.items.map((i, k) => <div key={k}>{i.productName} · {won(i.unitPrice)} × {i.quantity}</div>)}</dd>
            <dt>금액</dt><dd>{won(d.total)}{d.discount > 0 && ` (할인 ${won(d.discount)})`}{d.refundedTotal > 0 && ` · 환불 ${won(d.refundedTotal)}`}</dd>
          </dl>
        </section>
        <section className="panel">
          <h2>결제</h2>
          {d.payment ? (
            <dl className="kv">
              <dt>결제사</dt><dd>{d.payment.provider}{d.payment.method && ` · ${d.payment.method}`}</dd>
              <dt>상태</dt><dd>{d.payment.status}</dd>
              <dt>금액</dt><dd>{won(d.payment.amount)}{d.payment.cancelledAmount > 0 && ` · 취소 ${won(d.payment.cancelledAmount)}`}</dd>
              <dt>승인</dt><dd>{d.payment.approvedAt ? new Date(d.payment.approvedAt).toLocaleString("ko-KR") : "—"}</dd>
            </dl>
          ) : (
            <p className="muted">결제 기록이 없어요. 기한 {new Date(d.paymentDueAt).toLocaleString("ko-KR")}</p>
          )}
        </section>
      </div>
      <h2 style={{ marginTop: 20 }}>쿠폰 ({d.coupons.length})</h2>
      {d.coupons.length === 0 ? (
        <p className="muted">발급된 쿠폰이 없어요.</p>
      ) : (
        <table aria-label="쿠폰 목록">
          <thead><tr><th>받는 분</th><th>쿠폰번호</th><th>상태</th><th>발송 방식</th><th>유효기간</th><th /></tr></thead>
          <tbody>
            {d.coupons.map((c) => (
              <tr key={c.id}>
                <td className="small">{c.recipientName ?? "—"}<br /><span className="muted">{c.recipientPhoneMasked}</span></td>
                <td className="small mono">{c.codeMasked ?? "—"}</td>
                <td><span className="badge">{COUPON_STATUS_LABELS[c.status] ?? c.status}</span></td>
                <td className="small">{DELIVERY_MODE_LABELS[c.deliveryMode] ?? c.deliveryMode}</td>
                <td className="small">~{c.validUntil}</td>
                <td><Link className="btn" to={`/coupons/${c.id}`}>쿠폰 보기</Link></td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
      <h2 style={{ marginTop: 20 }}>발송 이력</h2>
      <NotificationTable items={d.notifications} />
    </>
  );
}
