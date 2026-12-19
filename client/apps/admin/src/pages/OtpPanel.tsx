import { errorMessage, OTP_BLOCK_REASON_LABELS, useOtpOverview } from "@yeogi/api";

/**
 * 인증 문자 현황: 남용(문자 펌핑) 감시. 한 IP에서 여러 번호로 보내거나 짧은 시간에 몰리면 막고 여기 남긴다.
 * IP는 원문 대신 해시 앞자리만 보여요. 한도는 서버 환경 변수로 바꿔요.
 */
export function OtpPanel() {
  const q = useOtpOverview();
  if (q.isPending) return null;
  if (q.isError) return <p className="err">{errorMessage(q.error)}</p>;
  const o = q.data;
  const reasons = Object.entries(o.blockedByReason);
  return (
    <section className="panel stack" aria-label="인증 문자 현황" style={{ marginBottom: 18 }}>
      <div className="toolbar" style={{ marginBottom: 0 }}>
        <h2 style={{ margin: 0 }}>인증 문자</h2>
        <span className="small muted">최근 1시간</span>
        <span>발송 <strong className="mono">{o.sentLastHour.toLocaleString("ko-KR")}</strong>건</span>
        <span>
          차단{" "}
          <strong className={`mono${o.blockedLastHour > 0 ? " err" : ""}`}>{o.blockedLastHour.toLocaleString("ko-KR")}</strong>건
          {reasons.length > 0 && (
            <span className="small muted"> ({reasons.map(([k, n]) => `${OTP_BLOCK_REASON_LABELS[k] ?? k} ${n}`).join(", ")})</span>
          )}
        </span>
      </div>
      <p className="small muted" style={{ margin: 0 }}>
        한도: IP당 10분 {o.limits.ipPer10min}건 · 1시간 다른 번호 {o.limits.ipPhonesPerHour}개 · 하루 {o.limits.ipPerDay}건 · 전체 분당 {o.limits.globalPerMinute}건
      </p>
      {o.topIps.length > 0 && (
        <table aria-label="차단 많은 IP">
          <thead><tr><th>IP (해시)</th><th>24시간 발송</th><th>24시간 차단</th></tr></thead>
          <tbody>
            {o.topIps.map((r) => (
              <tr key={r.ip}>
                <td className="mono">{r.ip}</td>
                <td className="mono num">{r.sent}</td>
                <td className="mono num"><strong>{r.blocked}</strong></td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
    </section>
  );
}
