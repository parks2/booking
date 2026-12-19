import { Link, useSearchParams } from "react-router-dom";
import { errorMessage, HOLDER_CHECK_LABELS, REFUND_KIND_LABELS, REFUND_STATUS_LABELS, useAdminRefunds, won } from "@yeogi/api";
import { Pager, pageOf } from "../Pager";

/** 환불 목록: 기본은 진행 중. 청약철회 3영업일 기한이 다가온 건은 '기한' 표시 (BR-40) */
export function RefundsPage() {
  const [params, setParams] = useSearchParams();
  const status = params.get("status") ?? "open";
  const kind = params.get("kind") ?? "";
  const overdue = params.get("overdue") === "1";
  const batch = params.get("batch") ?? "";
  const list = useAdminRefunds(status, kind, overdue, batch, pageOf(params));
  const set = (k: string, v: string) => {
    const n = new URLSearchParams(params);
    if (v) n.set(k, v);
    else n.delete(k);
    if (k !== "page") n.delete("page"); // 조건이 바뀌면 첫 쪽부터
    setParams(n);
  };
  return (
    <>
      <h1>환불</h1>
      <div className="toolbar">
        <select value={status} onChange={(e) => set("status", e.target.value)} aria-label="환불 상태">
          <option value="open">진행 중 전체</option>
          {Object.entries(REFUND_STATUS_LABELS).map(([k, v]) => <option key={k} value={k}>{v}</option>)}
          <option value="all">모든 상태</option>
        </select>
        <select value={kind} onChange={(e) => set("kind", e.target.value)} aria-label="환불 종류">
          <option value="">모든 종류</option>
          {Object.entries(REFUND_KIND_LABELS).map(([k, v]) => <option key={k} value={k}>{v}</option>)}
        </select>
        {batch && <button className="btn" onClick={() => set("batch", "")}>일괄 환불 묶음만 보는 중 ✕</button>}
        <label className="small"><input type="checkbox" checked={overdue} onChange={(e) => set("overdue", e.target.checked ? "1" : "")} /> 기한 임박만</label>
        <span className="muted small">계좌 환불은 승인 → 예금주 확인 → 이체 후 [지급 완료]. 10만원 이상은 승인자와 다른 사람이 지급해요.</span>
      </div>
      {list.isPending ? (
        <p className="muted">불러오는 중…</p>
      ) : list.isError ? (
        <p className="err">{errorMessage(list.error)}</p>
      ) : list.data.items.length === 0 ? (
        <p className="muted panel">해당하는 환불이 없어요.</p>
      ) : (
        <table aria-label="환불 목록">
          <thead><tr><th>접수</th><th>종류</th><th>상품 · 주문</th><th>환불 금액</th><th>계좌</th><th>상태</th><th>기한</th></tr></thead>
          <tbody>
            {list.data.items.map((r) => (
              <tr key={r.id}>
                <td className="small"><Link to={`/refunds/${r.id}`}>{new Date(r.createdAt).toLocaleString("ko-KR")}</Link></td>
                <td>{REFUND_KIND_LABELS[r.kind] ?? r.kind}</td>
                <td className="small">{r.productName}<br /><Link to={`/orders/${r.orderNo}`} className="muted">{r.orderNo}</Link></td>
                <td>{won(r.refundAmount)}{r.refundRateBps < 10000 && <span className="muted small"> ({r.refundRateBps / 100}%)</span>}</td>
                <td className="small">
                  {r.method === "bank_transfer" ? (
                    <>{r.bankName} {r.accountMasked}<br /><span className="muted">{r.accountHolder} · {HOLDER_CHECK_LABELS[r.holderCheck ?? ""] ?? "—"}</span></>
                  ) : <span className="muted">카드 취소</span>}
                </td>
                <td><span className={`badge${r.status === "needs_review" ? " warn" : ""}`}>{REFUND_STATUS_LABELS[r.status] ?? r.status}</span></td>
                <td className="small">{r.overdue ? <strong className="err">기한 임박</strong> : r.dueAt ? new Date(r.dueAt).toLocaleDateString("ko-KR") : "—"}</td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
      <Pager data={list.data} onPage={(p) => set("page", String(p))} />
    </>
  );
}
