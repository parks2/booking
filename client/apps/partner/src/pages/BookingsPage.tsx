import { Link, useSearchParams } from "react-router-dom";
import { errorMessage, PARTNER_BOOKING_STATUS, usePartnerBookings, won } from "@yeogi/api";
import { fmtDate, untilText } from "./bookingText";

const TABS: [string, string][] = [
  ["", "전체"],
  ["awaiting_approval", "승인 대기"],
  ["confirmed", "확정"],
  ["completed", "이용 완료"],
  ["cancelled", "취소·거절"],
];

/** 내 숙소 예약: 승인 대기 먼저, 체크인 날짜 순. 날짜(체크인)로 거르기 */
export function BookingsPage() {
  const [sp, setSp] = useSearchParams();
  const status = sp.get("status") ?? "";
  const from = sp.get("from") ?? "";
  const to = sp.get("to") ?? "";
  const page = Math.max(1, Number(sp.get("page") ?? 1) || 1);
  const q = usePartnerBookings({ status, from, to, page });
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
      <h1 style={{ margin: 0 }}>예약</h1>
      <div className="tabs" role="tablist" aria-label="예약 상태">
        {TABS.map(([v, label]) => (
          <button key={v} role="tab" aria-selected={status === v} className={status === v ? "on" : ""} onClick={() => set("status", v)}>{label}</button>
        ))}
      </div>
      <div className="row" style={{ gap: 8 }}>
        <label className="field small" style={{ flex: 1 }}>체크인 부터<input type="date" value={from} onChange={(e) => set("from", e.target.value)} /></label>
        <label className="field small" style={{ flex: 1 }}>까지<input type="date" value={to} onChange={(e) => set("to", e.target.value)} /></label>
      </div>
      {q.isPending ? (
        <p className="muted">불러오는 중…</p>
      ) : q.isError ? (
        <p className="err">{errorMessage(q.error)}</p>
      ) : q.data.items.length === 0 ? (
        <p className="panel muted">조건에 맞는 예약이 없어요.</p>
      ) : (
        <ul className="cards" aria-label="예약 목록">
          {q.data.items.map((b) => (
            <li key={b.bookingNo}>
              <Link to={`/bookings/${b.bookingNo}`} className="card-link">
                <span className="row between">
                  <strong>{fmtDate(b.checkIn)} ~ {fmtDate(b.checkOut)} · {b.nights}박</strong>
                  <span className={`badge${b.status === "awaiting_approval" ? " warn" : b.status === "confirmed" ? " ok" : ""}`}>
                    {PARTNER_BOOKING_STATUS[b.status] ?? b.status}
                  </span>
                </span>
                <span>{b.roomName} · {b.guestName} · {b.guests}명</span>
                <span className="small muted">
                  {b.bookingNo} · {won(b.amount)}
                  {b.status === "awaiting_approval" && b.approvalDueAt && <strong className="err"> · {untilText(b.approvalDueAt)}</strong>}
                  {b.checkedInAt && " · 체크인 완료"}
                  {b.noShow === "reported" && " · 노쇼 확인 중"}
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
