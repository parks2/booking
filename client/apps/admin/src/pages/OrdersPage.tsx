import { useState } from "react";
import { Link, useSearchParams } from "react-router-dom";
import { errorMessage, ORDER_STATUS_LABELS, useAdminOrders, won } from "@yeogi/api";
import { Pager, pageOf } from "../Pager";

/** 주문 조회 (F-801): 주문번호·휴대폰 번호(구매자·받는 분)·구매자 이름 */
export function OrdersPage() {
  const [params, setParams] = useSearchParams();
  const q = params.get("q") ?? "";
  const status = params.get("status") ?? "";
  const [draft, setDraft] = useState(q);
  const list = useAdminOrders(q, status, pageOf(params));
  return (
    <>
      <h1>주문</h1>
      <form className="toolbar" onSubmit={(e) => { e.preventDefault(); setParams({ q: draft.trim(), status }); }}>
        <input value={draft} onChange={(e) => setDraft(e.target.value)} placeholder="주문번호 · 휴대폰 번호 · 구매자 이름" aria-label="주문 검색" style={{ width: 320 }} />
        <select value={status} onChange={(e) => setParams({ q, status: e.target.value })} aria-label="주문 상태">
          <option value="">모든 상태</option>
          {Object.entries(ORDER_STATUS_LABELS).map(([k, v]) => <option key={k} value={k}>{v}</option>)}
        </select>
        <button className="btn primary">찾기</button>
        <span className="muted small">검색은 감사 로그에 남아요.</span>
      </form>
      {list.isPending ? (
        <p className="muted">불러오는 중…</p>
      ) : list.isError ? (
        <p className="err">{errorMessage(list.error)}</p>
      ) : list.data.items.length === 0 ? (
        <p className="muted panel">찾는 주문이 없어요.</p>
      ) : (
        <table aria-label="주문 목록">
          <thead><tr><th>주문번호</th><th>상품</th><th>구매자</th><th>종류</th><th>금액</th><th>상태</th><th>주문 시각</th></tr></thead>
          <tbody>
            {list.data.items.map((o) => (
              <tr key={o.orderNo}>
                <td><Link to={`/orders/${o.orderNo}`}><strong>{o.orderNo}</strong></Link></td>
                <td>{o.itemName}{o.couponCount > 1 && <span className="muted small"> · 쿠폰 {o.couponCount}장</span>}</td>
                <td className="small">{o.buyerName ?? "—"}<br /><span className="muted">{o.buyerPhoneMasked}</span></td>
                <td>{o.purpose === "gift" ? "선물" : "본인"}</td>
                <td>{won(o.total)}{o.refundedTotal > 0 && <span className="small muted"><br />환불 {won(o.refundedTotal)}</span>}</td>
                <td><span className="badge">{ORDER_STATUS_LABELS[o.status] ?? o.status}</span></td>
                <td className="small muted">{new Date(o.createdAt).toLocaleString("ko-KR")}</td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
      <Pager data={list.data} onPage={(p) => setParams({ q, status, page: String(p) })} />
    </>
  );
}
