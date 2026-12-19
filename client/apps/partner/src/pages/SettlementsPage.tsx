import { Link, useSearchParams } from "react-router-dom";
import { errorMessage, PARTNER_SETTLEMENT_STATUS, useMySettlements, won } from "@yeogi/api";

/** 내 가맹점 월 정산 목록 (확정·지급분). 작성 중인 달은 금액이 바뀔 수 있어 확정되면 보여요 */
export function SettlementsPage() {
  const [sp, setSp] = useSearchParams();
  const year = sp.get("year") ?? "";
  const page = Math.max(1, Number(sp.get("page") ?? 1) || 1);
  const q = useMySettlements(year, page);
  const thisYear = new Date().getFullYear();
  const set = (k: string, v: string) => {
    const n = new URLSearchParams(sp);
    if (v) n.set(k, v);
    else n.delete(k);
    if (k !== "page") n.delete("page");
    setSp(n, { replace: true });
  };
  const pages = q.data ? Math.max(1, Math.ceil(q.data.total / q.data.size)) : 1;
  return (
    <div className="stack">
      <div className="row between">
        <h1 style={{ margin: 0 }}>정산</h1>
        <select value={year} onChange={(e) => set("year", e.target.value)} aria-label="연도">
          <option value="">전체 연도</option>
          {[thisYear, thisYear - 1, thisYear - 2].map((y) => <option key={y} value={y}>{y}년</option>)}
        </select>
      </div>
      <p className="small muted">매달 초 지난달 사용된 쿠폰과 이용 완료된 예약을 모아 수수료를 뺀 금액을 등록된 계좌로 보내 드려요.</p>
      {q.isPending ? (
        <p className="muted">불러오는 중…</p>
      ) : q.isError ? (
        <p className="err">{errorMessage(q.error)}</p>
      ) : q.data.items.length === 0 ? (
        <p className="panel muted">{year ? `${year}년` : "아직"} 확정된 정산이 없어요.</p>
      ) : (
        <ul className="cards" aria-label="정산 목록">
          {q.data.items.map((s) => (
            <li key={s.id}>
              <Link to={`/settlements/${s.id}`} className="card-link">
                <span className="row between">
                  <strong>{s.periodStart.slice(0, 4)}년 {Number(s.periodStart.slice(5, 7))}월</strong>
                  <span className={`badge${s.status === "paid" ? " ok" : " warn"}`}>{PARTNER_SETTLEMENT_STATUS[s.status] ?? s.status}</span>
                </span>
                <strong className="big num">{won(s.payoutAmount)}</strong>
                <span className="small muted">
                  {s.usedCount}건{s.bookingCount > 0 && ` (예약 ${s.bookingCount})`} · 판매 {won(s.grossAmount)} − 수수료 {won(s.commission)}
                </span>
              </Link>
            </li>
          ))}
        </ul>
      )}
      {q.data && pages > 1 && (
        <div className="row pager">
          <button className="btn" disabled={page <= 1} onClick={() => set("page", String(page - 1))}>이전</button>
          <span className="small">{page} / {pages}</span>
          <button className="btn" disabled={page >= pages} onClick={() => set("page", String(page + 1))}>다음</button>
        </div>
      )}
    </div>
  );
}
