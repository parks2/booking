import { Link, useParams } from "react-router-dom";
import { errorMessage, PARTNER_SETTLEMENT_STATUS, usePartnerDownload, useMySettlement, won } from "@yeogi/api";

const kst = (iso: string) =>
  new Date(iso).toLocaleString("ko-KR", { timeZone: "Asia/Seoul", month: "numeric", day: "numeric", hour: "2-digit", minute: "2-digit" });

/** 정산 상세: 금액 요약, 지급 계좌, 쿠폰·예약 명세 (CSV로도) */
export function SettlementPage() {
  const { id = "" } = useParams();
  const q = useMySettlement(id);
  const dl = usePartnerDownload();
  if (q.isPending) return <p className="muted">불러오는 중…</p>;
  if (q.isError) return <p className="err">{errorMessage(q.error)}</p>;
  const s = q.data;
  return (
    <div className="stack">
      <p className="small"><Link to="/settlements">← 정산 목록</Link></p>
      <h1 style={{ margin: 0 }}>
        {s.periodStart.slice(0, 4)}년 {Number(s.periodStart.slice(5, 7))}월 정산{" "}
        <span className={`badge${s.status === "paid" ? " ok" : " warn"}`}>{PARTNER_SETTLEMENT_STATUS[s.status] ?? s.status}</span>
      </h1>
      <section className="panel" aria-label="정산 금액">
        <dl className="kv">
          <dt>기간</dt><dd>{s.periodStart} ~ {s.periodEnd}</dd>
          <dt>건수</dt>
          <dd>{s.usedCount}건{s.bookingCount > 0 && ` (숙소 예약 ${s.bookingCount}건)`}{s.carriedCount > 0 && ` · 이월 ${s.carriedCount}건 포함`}</dd>
          <dt>판매 금액</dt><dd className="num">{won(s.grossAmount)}</dd>
          <dt>수수료</dt><dd className="num">{won(s.commission)} ({s.commissionBps / 100}%)</dd>
          <dt>지급액</dt><dd className="num"><strong className="big">{won(s.payoutAmount)}</strong></dd>
          <dt>지급 계좌</dt><dd>{s.bankName ?? ""} {s.accountMasked ?? ""}</dd>
          <dt>{s.status === "paid" ? "지급일" : "확정일"}</dt><dd>{kst(s.paidAt ?? s.confirmedAt ?? "")}</dd>
        </dl>
        {s.status === "confirmed" && <p className="small muted" style={{ marginTop: 10 }}>확정된 금액이에요. 이체가 끝나면 '지급 완료'로 바뀌어요.</p>}
      </section>
      <div className="row between">
        <h2 style={{ margin: 0 }}>명세 {s.items.length}건</h2>
        <button className="btn" disabled={dl.isPending} onClick={() => dl.mutate(`/api/partner/v1/settlements/${s.id}/export.csv`)}>명세 CSV</button>
      </div>
      {dl.isError && <p className="err" role="alert">{errorMessage(dl.error)}</p>}
      <ul className="lines" aria-label="정산 명세">
        {s.items.map((it) => (
          <li key={it.couponId ?? it.bookingId}>
            <div className="line-main">
              <span>{it.productName}</span>
              <span className="small muted">
                {it.kind === "booking" ? `예약 ${it.bookingNo}` : `쿠폰 ${it.couponId?.slice(0, 8)}`} · {kst(it.usedAt)} {it.kind === "booking" ? "이용 완료" : "사용"}
                {it.carriedOver && <span className="badge warn" style={{ marginLeft: 6 }} title="지난 기간에 사용됐지만 그 달 정산 뒤에 확인돼 이번 정산에 넣었어요">이월</span>}
              </span>
            </div>
            <div className="line-amt num">
              <strong>{won(it.payout)}</strong>
              <span className="small muted">{won(it.amount)} − {won(it.commission)}</span>
            </div>
          </li>
        ))}
      </ul>
    </div>
  );
}
