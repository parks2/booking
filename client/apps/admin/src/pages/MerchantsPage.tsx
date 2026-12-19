import { useState } from "react";
import { Link } from "react-router-dom";
import { errorMessage, MERCHANT_STATUS_LABELS, useAdminMerchants } from "@yeogi/api";
import { Pager } from "../Pager";

/** 가맹점 목록: 사용 가능 쿠폰 수를 보고, 폐업 등으로 쓸 수 없으면 가맹점 화면에서 일괄 환불 (BR-43a) */
export function MerchantsPage() {
  const [input, setInput] = useState("");
  const [q, setQ] = useState("");
  const [page, setPage] = useState(1);
  const list = useAdminMerchants(q, page);
  return (
    <>
      <h1>가맹점</h1>
      <form className="toolbar" onSubmit={(e) => { e.preventDefault(); setQ(input.trim()); setPage(1); }}>
        <input value={input} onChange={(e) => setInput(e.target.value)} placeholder="이름 또는 사업자번호" aria-label="가맹점 검색" />
        <button className="btn">검색</button>
      </form>
      {list.isPending ? (
        <p className="muted">불러오는 중…</p>
      ) : list.isError ? (
        <p className="err">{errorMessage(list.error)}</p>
      ) : list.data.items.length === 0 ? (
        <p className="muted panel">해당하는 가맹점이 없어요.</p>
      ) : (
        <table aria-label="가맹점 목록">
          <thead><tr><th>가맹점</th><th>사업자번호</th><th>상태</th><th>상품</th><th>사용 가능 쿠폰</th></tr></thead>
          <tbody>
            {list.data.items.map((m) => (
              <tr key={m.id}>
                <td><Link to={`/merchants/${m.id}`}><strong>{m.name}</strong></Link><br /><span className="small muted">{m.address}</span></td>
                <td className="small mono">{m.businessNo}</td>
                <td><span className={`badge${m.status === "active" ? " ok" : " warn"}`}>{MERCHANT_STATUS_LABELS[m.status] ?? m.status}</span></td>
                <td className="mono">{m.productCount}</td>
                <td className="mono">{m.activeCoupons.toLocaleString("ko-KR")}장</td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
      <Pager data={list.data} onPage={setPage} />
    </>
  );
}
