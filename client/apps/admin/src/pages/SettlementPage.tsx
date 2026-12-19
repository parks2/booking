import { Link, useParams } from "react-router-dom";
import {
  errorMessage,
  SETTLEMENT_STATUS_LABELS,
  useAdminDownload,
  useAdminMe,
  useSettlement,
  useSettlementAction,
  won,
} from "@yeogi/api";
import { useCan } from "../Shell";
import { fmtKst } from "./BulkRefund";

/**
 * 정산 상세: 사용 확인된 쿠폰과 이용 완료된 직접 계약 숙소 예약(BR-105) 명세. 재무가 확정하면 그때의 정산 계좌가 남고(이체 목록 CSV에 포함),
 * 이체 뒤 확정한 사람이 아닌 다른 재무 담당이 지급 완료를 누르면 원장에 지급이 기록돼요.
 */
export function SettlementPage() {
  const { id = "" } = useParams();
  const q = useSettlement(id);
  const act = useSettlementAction(id);
  const dl = useAdminDownload();
  const me = useAdminMe();
  const canFinance = useCan("finance");
  if (q.isPending) return <p className="muted">불러오는 중…</p>;
  if (q.isError) return <p className="err">{errorMessage(q.error)}</p>;
  const s = q.data;
  const month = s.periodStart.slice(0, 7);
  const sameAdmin = s.status === "confirmed" && !!me.data && s.confirmedBy === me.data.email;
  // 정산 계좌가 최근(7일) 바뀌었으면 확정 전에 경고. 바꾼 본인은 24시간 동안 확정 불가 (서버도 막음)
  const changedAt = s.accountChangedAt ? new Date(s.accountChangedAt).getTime() : 0;
  const recentChange = s.status === "draft" && changedAt > Date.now() - 7 * 86_400_000;
  const changedByMe = recentChange && !!me.data && s.accountChangedBy === me.data.email && changedAt > Date.now() - 86_400_000;
  return (
    <>
      <p className="small"><Link to={`/settlements?month=${month}`}>← {month} 정산</Link></p>
      <h1>
        {s.merchantName}{" "}
        <span className={`badge${s.status === "paid" ? " ok" : s.status === "confirmed" ? " warn" : ""}`} aria-label="정산 상태">
          {SETTLEMENT_STATUS_LABELS[s.status] ?? s.status}
        </span>
      </h1>
      <p className="muted small">{s.periodStart} ~ {s.periodEnd} · <Link to={`/merchants/${s.merchantId}`}>가맹점 화면</Link></p>
      <div className="grid2">
        <section className="stack" aria-label="정산 명세">
          <div className="toolbar" style={{ marginBottom: 0 }}>
            <h2 style={{ margin: 0 }}>정산 {s.usedCount}건{s.bookingCount > 0 && <span className="small muted"> (숙박 예약 {s.bookingCount}건)</span>}{s.carriedCount > 0 && <span className="small muted"> (이월 {s.carriedCount}건 포함)</span>}</h2>
            <button className="btn" disabled={dl.isPending} onClick={() => dl.mutate(`/api/admin/v1/settlements/${s.id}/export.csv`)}>명세 CSV</button>
          </div>
          {dl.isError && <p className="err" role="alert">{errorMessage(dl.error)}</p>}
          <table aria-label="정산 명세 항목">
            <thead><tr><th>사용·이용 완료</th><th>상품</th><th>판매가</th><th>수수료</th><th>지급</th></tr></thead>
            <tbody>
              {s.items.map((it) => (
                <tr key={it.couponId ?? it.bookingId}>
                  <td className="small num">{fmtKst(it.usedAt)}</td>
                  <td>
                    {it.productName}<br />
                    {it.kind === "booking" ? <span className="small muted">예약 <span className="mono">{it.bookingNo}</span></span> : <span className="small muted mono">{it.couponId?.slice(0, 8)}</span>}
                    {it.carriedOver && <span className="badge warn small" style={{ marginLeft: 6 }} title="이전 달에 사용됐지만 그 달 정산 뒤에 확인돼 이번 정산에 넣었어요">이월</span>}
                  </td>
                  <td className="mono num">{won(it.amount)}</td>
                  <td className="mono num">{won(it.commission)}</td>
                  <td className="mono num">{won(it.payout)}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </section>
        <section className="panel stack" aria-label="정산 처리">
          <dl className="kv">
            <dt>판매 금액</dt><dd className="mono">{won(s.grossAmount)}</dd>
            <dt>수수료</dt><dd className="mono">{won(s.commission)} ({s.commissionBps / 100}%)</dd>
            <dt>지급액</dt><dd className="mono"><strong>{won(s.payoutAmount)}</strong></dd>
            <dt>지급 계좌</dt>
            <dd>
              {s.bankName ? `${s.bankName} ${s.accountMasked ?? ""}` : s.hasSettleAccount ? "가맹점 화면에 등록됨 (확정할 때 남아요)" : <span className="err">미등록: 가맹점 화면에서 먼저 등록해 주세요</span>}
            </dd>
            {s.confirmedAt && (<><dt>확정</dt><dd className="small">{fmtKst(s.confirmedAt)} · {s.confirmedBy}</dd></>)}
            {s.paidAt && (<><dt>지급 완료</dt><dd className="small">{fmtKst(s.paidAt)} · {s.paidBy}</dd></>)}
          </dl>
          {act.isError && <p className="err" role="alert">{errorMessage(act.error)}</p>}
          {recentChange && s.accountChangedAt && (
            <p className="err small" role="note">
              정산 계좌가 {fmtKst(s.accountChangedAt)}에 바뀌었어요{s.accountChangedBy ? ` (${s.accountChangedBy})` : ""}. 확정 전에 가맹점에 계좌가 맞는지 확인해 주세요.
            </p>
          )}
          {canFinance && s.status === "draft" && (
            <>
              <p className="small muted">
                {changedByMe
                  ? "계좌를 직접 바꾼 지 24시간이 안 돼 확정할 수 없어요. 다른 재무 담당이 확인하고 확정해 주세요."
                  : "확정하면 이 정산은 다시 계산되지 않고, 이체 목록 CSV에 들어가요."}
              </p>
              <button className="btn primary" disabled={act.isPending || !s.hasSettleAccount || changedByMe} onClick={() => act.mutate("confirm")}>
                정산 확정
              </button>
            </>
          )}
          {canFinance && s.status === "confirmed" && (
            <>
              <p className="small muted">
                {sameAdmin ? "확정한 담당자는 지급 완료를 누를 수 없어요. 다른 재무 담당이 이체를 확인하고 눌러 주세요." : "이체를 마쳤다면 지급 완료로 바꿔 주세요. 원장에 지급이 기록돼요."}
              </p>
              <button className="btn primary" disabled={act.isPending || sameAdmin} onClick={() => act.mutate("paid")}>
                지급 완료
              </button>
            </>
          )}
          {s.status === "paid" && <p className="ok-msg">지급까지 끝난 정산이에요.</p>}
        </section>
      </div>
    </>
  );
}
