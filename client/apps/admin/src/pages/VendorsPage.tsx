import { Link } from "react-router-dom";
import { errorMessage, useAdminVendors } from "@yeogi/api";

/** 벤더 목록: 판매 스위치와 사용 가능 쿠폰 수. 도산 등으로 쓸 수 없으면 벤더 화면에서 일괄 환불 (BR-43a) */
export function VendorsPage() {
  const list = useAdminVendors();
  return (
    <>
      <h1>벤더</h1>
      {list.isPending ? (
        <p className="muted">불러오는 중…</p>
      ) : list.isError ? (
        <p className="err">{errorMessage(list.error)}</p>
      ) : list.data.length === 0 ? (
        <p className="muted panel">등록된 벤더가 없어요.</p>
      ) : (
        <table aria-label="벤더 목록">
          <thead><tr><th>벤더</th><th>코드</th><th>판매</th><th>상품</th><th>사용 가능 쿠폰</th></tr></thead>
          <tbody>
            {list.data.map((v) => (
              <tr key={v.id}>
                <td><Link to={`/vendors/${v.id}`}><strong>{v.name}</strong></Link></td>
                <td className="small mono">{v.code}</td>
                <td><span className={`badge${v.active ? " ok" : " warn"}`}>{v.active ? "판매 중" : "판매 중지"}</span></td>
                <td className="mono">{v.productCount}</td>
                <td className="mono">{v.activeCoupons.toLocaleString("ko-KR")}장</td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
    </>
  );
}
