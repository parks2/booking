import { Link } from "react-router-dom";
import { PARTNER_SETTLEMENT_STATUS, useBookingToday, useMySettlements, usePartnerMe, useRedemptions, won } from "@yeogi/api";

/** 홈: 쿠폰 확인 바로 가기, 오늘 사용 처리, 대표는 최근 정산 */
export function HomePage() {
  const me = usePartnerMe();
  const owner = me.data?.role === "owner";
  return (
    <div className="stack">
      <h1>안녕하세요, {me.data?.name}님</h1>
      <Link to="/coupons" className="btn primary big-btn" style={{ display: "flex", alignItems: "center", justifyContent: "center" }}>쿠폰 확인</Link>
      <TodayBookings />
      <TodayRedemptions />
      {owner ? <LatestSettlement /> : <p className="panel muted small">정산은 대표 계정에서 볼 수 있어요.</p>}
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

function TodayRedemptions() {
  const q = useRedemptions("");
  return (
    <section className="panel" aria-label="오늘 사용 처리">
      <Link to="/redemptions" className="card-link">
        <span>오늘 사용 처리</span>
        <strong className="big num">{q.data ? `${q.data.count}건` : "…"}</strong>
        <span className="small muted">{q.data ? won(q.data.amount) : ""}</span>
      </Link>
    </section>
  );
}

/** 숙소가 있는 가맹점: 승인 대기·오늘 체크인 */
function TodayBookings() {
  const q = useBookingToday();
  const t = q.data;
  if (!t?.hasStay) return null;
  return (
    <section className="panel stack" aria-label="오늘 예약">
      {t.awaiting > 0 && (
        <Link to="/bookings?status=awaiting_approval" className="notice" style={{ display: "block" }}>
          <strong className="err">승인 대기 {t.awaiting}건</strong>
          {t.nextDueAt && <span className="small"> · 가장 빠른 마감 {new Date(t.nextDueAt).toLocaleTimeString("ko-KR", { timeZone: "Asia/Seoul", hour: "2-digit", minute: "2-digit" })}</span>}
        </Link>
      )}
      <Link to="/bookings" className="card-link">
        <span>오늘 체크인</span>
        <strong className="big num">{t.checkedIn} / {t.checkIns}건</strong>
        <span className="small muted">처리 / 예정</span>
      </Link>
    </section>
  );
}
