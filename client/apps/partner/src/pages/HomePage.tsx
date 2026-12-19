import { Link } from "react-router-dom";
import { PARTNER_SETTLEMENT_STATUS, usePartnerMe, useMySettlements, won } from "@yeogi/api";

/** 홈: 대표는 최근 정산 한눈에. 쿠폰 확인·예약 화면은 다음 구간 */
export function HomePage() {
  const me = usePartnerMe();
  const owner = me.data?.role === "owner";
  return (
    <div className="stack">
      <h1>안녕하세요, {me.data?.name}님</h1>
      {owner ? <LatestSettlement /> : <p className="panel muted">정산은 대표 계정에서 볼 수 있어요.</p>}
      <p className="small muted">쿠폰 확인·예약 관리 화면은 준비 중이에요.</p>
    </div>
  );
}

function LatestSettlement() {
  const q = useMySettlements("", 1);
  const s = q.data?.items[0];
  return (
    <section className="panel stack" aria-label="최근 정산">
      <h2 style={{ margin: 0 }}>최근 정산</h2>
      {q.isPending ? (
        <p className="muted">불러오는 중…</p>
      ) : !s ? (
        <p className="muted">아직 확정된 정산이 없어요. 매달 초 지난달 정산이 확정되면 여기에 보여요.</p>
      ) : (
        <Link to={`/settlements/${s.id}`} className="card-link">
          <span>{s.periodStart.slice(0, 7)} · {PARTNER_SETTLEMENT_STATUS[s.status] ?? s.status}</span>
          <strong className="big num">{won(s.payoutAmount)}</strong>
          <span className="small muted">{s.usedCount}건 · 판매 {won(s.grossAmount)} − 수수료 {won(s.commission)}</span>
        </Link>
      )}
      <Link to="/settlements" className="small">정산 전체 보기 →</Link>
    </section>
  );
}
