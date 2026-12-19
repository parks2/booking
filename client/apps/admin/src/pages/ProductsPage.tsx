import { useState } from "react";
import { Link } from "react-router-dom";
import { Img } from "../Img";
import { imageUri, useAdminProducts } from "@yeogi/api";
import { Pager, pageOf } from "../Pager";

const STATUS: Record<string, string> = { draft: "초안", on_sale: "판매 중", paused: "판매 중지", ended: "판매 종료", sold_out: "품절" };
export const MODE: Record<string, string> = { link: "쿠폰 페이지 링크", mms_image: "바코드 이미지", text_code: "문자 쿠폰번호" };

export function ProductsPage() {
  const [q, setQ] = useState("");
  const [typed, setTyped] = useState("");
  const [mode, setMode] = useState("");
  const [page, setPage] = useState(1);
  const list = useAdminProducts(q, mode, page);
  return (
    <>
      <h1>상품</h1>
      <form className="toolbar" onSubmit={(e) => { e.preventDefault(); setQ(typed.trim()); setPage(1); }}>
        <input placeholder="브랜드·상품명" value={typed} onChange={(e) => setTyped(e.target.value)} aria-label="검색어" />
        <select value={mode} onChange={(e) => { setMode(e.target.value); setPage(1); }} aria-label="발송 방식">
          <option value="">발송 방식 전체</option>
          {Object.entries(MODE).map(([k, v]) => (
            <option key={k} value={k}>{v}</option>
          ))}
        </select>
        <button className="btn">검색</button>
      </form>
      {list.isPending ? (
        <p className="muted">불러오는 중…</p>
      ) : list.isError ? (
        <p className="err">목록을 불러오지 못했어요.</p>
      ) : list.data.items.length === 0 ? (
        <p className="muted">상품이 없어요.</p>
      ) : (
        <table>
          <thead>
            <tr><th>사진</th><th>상품</th><th>상태</th><th>발송 방식</th><th>바코드 템플릿</th><th>MMS 이미지</th></tr>
          </thead>
          <tbody>
            {list.data.items.map((p) => {
              const img = imageUri(p.imageUrl);
              return (
                <tr key={p.id}>
                  <td><Img className="thumb" src={img} alt="" /></td>
                  <td>
                    <Link to={`/products/${p.id}`}><strong>{p.name}</strong></Link>
                    <div className="muted small">{p.brand} · {p.source === "vendor" ? "벤더" : "직접 계약"}</div>
                  </td>
                  <td><span className={`badge ${p.status === "on_sale" ? "ok" : ""}`}>{STATUS[p.status] ?? p.status}</span>{p.detailDraft && <> <span className="badge warn">상세 확인 대기</span></>}</td>
                  <td>{MODE[p.deliveryMode] ?? p.deliveryMode}</td>
                  <td>{p.mmsTemplateName ?? <span className="muted">—</span>}</td>
                  <td>{p.deliveryMode === "mms_image" ? (p.mmsImageUrl ? <span className="badge ok">있음</span> : <span className="badge warn">없음</span>) : <span className="muted">—</span>}</td>
                </tr>
              );
            })}
          </tbody>
        </table>
      )}
      <Pager data={list.data} onPage={setPage} />
    </>
  );
}
