import { useState } from "react";
import { Link, useSearchParams } from "react-router-dom";
import { COUPON_STATUS_LABELS, DELIVERY_MODE_LABELS, errorMessage, useAdminCoupons } from "@yeogi/api";

/** 쿠폰 조회 (F-801): 받는 분 휴대폰 번호 또는 쿠폰번호 */
export function CouponsPage() {
  const [params, setParams] = useSearchParams();
  const phone = params.get("phone") ?? "";
  const code = params.get("code") ?? "";
  const [by, setBy] = useState<"phone" | "code">(code ? "code" : "phone");
  const [draft, setDraft] = useState(phone || code);
  const list = useAdminCoupons(phone, code);
  return (
    <>
      <h1>쿠폰</h1>
      <form className="toolbar" onSubmit={(e) => { e.preventDefault(); setParams(by === "phone" ? { phone: draft.trim() } : { code: draft.trim() }); }}>
        <select value={by} onChange={(e) => setBy(e.target.value as "phone" | "code")} aria-label="검색 기준">
          <option value="phone">받는 분 휴대폰 번호</option>
          <option value="code">쿠폰번호</option>
        </select>
        <input value={draft} onChange={(e) => setDraft(e.target.value)} required aria-label="쿠폰 검색"
          placeholder={by === "phone" ? "010-0000-0000" : "쿠폰번호 (하이픈 무시)"} style={{ width: 260 }} />
        <button className="btn primary">찾기</button>
      </form>
      {!phone && !code ? (
        <p className="muted panel">받는 분 번호나 쿠폰번호로 찾아 주세요.</p>
      ) : list.isPending ? (
        <p className="muted">불러오는 중…</p>
      ) : list.isError ? (
        <p className="err">{errorMessage(list.error)}</p>
      ) : list.data.length === 0 ? (
        <p className="muted panel">찾는 쿠폰이 없어요.</p>
      ) : (
        <table aria-label="쿠폰 목록">
          <thead><tr><th>상품</th><th>받는 분</th><th>쿠폰번호</th><th>상태</th><th>발송 방식</th><th>유효기간</th><th>주문</th></tr></thead>
          <tbody>
            {list.data.map((c) => (
              <tr key={c.id}>
                <td><Link to={`/coupons/${c.id}`}><strong>{c.productName}</strong></Link></td>
                <td className="small">{c.recipientName ?? "—"}<br /><span className="muted">{c.recipientPhoneMasked}</span></td>
                <td className="small mono">{c.codeMasked ?? "—"}</td>
                <td><span className="badge">{COUPON_STATUS_LABELS[c.status] ?? c.status}</span></td>
                <td className="small">{DELIVERY_MODE_LABELS[c.deliveryMode] ?? c.deliveryMode}</td>
                <td className="small">~{c.validUntil}</td>
                <td className="small"><Link to={`/orders/${c.orderNo}`}>{c.orderNo}</Link></td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
    </>
  );
}
