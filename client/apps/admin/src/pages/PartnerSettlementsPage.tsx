import { useEffect, useState } from "react";
import { Link, useSearchParams } from "react-router-dom";
import {
  errorMessage,
  PARTNER_KIND_LABELS,
  SETTLEMENT_STATUS_LABELS,
  useFlightAffiliate,
  useFlightAffiliateAction,
  useAdminMe,
  useGeneratePartnerSettlements,
  usePartnerSettlements,
  won,
} from "@yeogi/api";
import { Pager, pageOf } from "../Pager";
import { useCan } from "../Shell";
import { fmtKst } from "./BulkRefund";
import { lastMonthKst } from "./SettlementsPage";

const STATUS_BADGE: Record<string, string> = { draft: "", confirmed: " warn", paid: " ok" };

/**
 * 벤더·공급사 정산 (BR-93): 끝난 달 원장의 매입(vendor_cost) − 회수(vendor_recovery)를 상대별로 모으고,
 * 상대가 보낸 정산서 CSV와 건별로 맞춘다. 다른 건이 있으면 사유를 남겨 확정하고, 확정한 사람 말고 다른 재무 담당이 지급 완료.
 * 항공은 예약을 받지 않고 제휴처로 보내므로(BR-95) 아래에서 달마다 제휴처 보고 수수료를 기록·입금 확인해요.
 */
export function PartnerSettlementsPage() {
  const [sp, setSp] = useSearchParams();
  const month = sp.get("month") ?? lastMonthKst();
  const kind = sp.get("kind") ?? "";
  const status = sp.get("status") ?? "";
  const canFinance = useCan("finance");
  const list = usePartnerSettlements(month, kind, status, pageOf(sp));
  const gen = useGeneratePartnerSettlements();
  const set = (k: string, v: string) => {
    const n = new URLSearchParams(sp);
    if (v) n.set(k, v);
    else n.delete(k);
    if (k !== "page") n.delete("page");
    setSp(n, { replace: true });
    if (k !== "page") gen.reset();
  };
  const rows = list.data?.items ?? [];
  return (
    <>
      <h1>벤더·공급사 정산</h1>
      <div className="toolbar">
        <label className="small">
          정산 월 <input type="month" value={month} onChange={(e) => set("month", e.target.value)} aria-label="정산 월" />
        </label>
        <select value={kind} onChange={(e) => set("kind", e.target.value)} aria-label="상대 구분">
          <option value="">벤더·공급사 전체</option>
          {Object.entries(PARTNER_KIND_LABELS).map(([k, v]) => <option key={k} value={k}>{v}</option>)}
        </select>
        <select value={status} onChange={(e) => set("status", e.target.value)} aria-label="정산 상태">
          <option value="">전체 상태</option>
          {Object.entries(SETTLEMENT_STATUS_LABELS).map(([k, v]) => <option key={k} value={k}>{v}</option>)}
        </select>
        {canFinance && (
          <button className="btn primary" disabled={gen.isPending} onClick={() => gen.mutate(month)}>
            {gen.isPending ? "만드는 중…" : "원장에서 만들기"}
          </button>
        )}
      </div>
      {gen.isError && <p className="err" role="alert">{errorMessage(gen.error)}</p>}
      {gen.data && (
        <p className="ok-msg" role="status">
          {gen.data.month}: 새로 {gen.data.created}곳, 다시 계산 {gen.data.regenerated}곳
          {gen.data.removed > 0 && `, 지움 ${gen.data.removed}곳`}
          {gen.data.locked > 0 && `, 확정·지급돼 그대로 둔 곳 ${gen.data.locked}곳`}
        </p>
      )}
      {list.isPending ? (
        <p className="muted">불러오는 중…</p>
      ) : list.isError ? (
        <p className="err">{errorMessage(list.error)}</p>
      ) : rows.length === 0 ? (
        <p className="muted panel">{month} 벤더·공급사 정산이 없어요.{canFinance && " 달이 끝났다면 '원장에서 만들기'를 눌러 주세요."}</p>
      ) : (
        <table aria-label="벤더·공급사 정산 목록">
          <thead>
            <tr><th>상대</th><th>상태</th><th>원장</th><th>정산서</th><th>대사</th><th>지급액</th></tr>
          </thead>
          <tbody>
            {rows.map((r) => (
              <tr key={r.id}>
                <td>
                  <Link to={`/partner-settlements/${r.id}`}><strong>{r.partnerName}</strong></Link>
                  <br /><span className="small muted">{PARTNER_KIND_LABELS[r.partnerKind] ?? r.partnerKind}{r.supplierKind && ` · ${r.supplierKind === "stay" ? "숙소" : "렌터카"}`}</span>
                </td>
                <td><span className={`badge${STATUS_BADGE[r.status] ?? ""}`}>{SETTLEMENT_STATUS_LABELS[r.status] ?? r.status}</span></td>
                <td className="mono num">{r.expectedCount}건 · {won(r.expectedAmount)}</td>
                <td className="mono num">{r.statementAmount == null ? <span className="muted">아직 없음</span> : `${r.statementCount}건 · ${won(r.statementAmount)}`}</td>
                <td>
                  {r.statementAmount == null ? <span className="muted small">—</span> : r.mismatchCount > 0 ? <span className="badge danger">다름 {r.mismatchCount}건</span> : <span className="badge ok">일치</span>}
                </td>
                <td className="mono">{r.payoutAmount == null ? <span className="muted">—</span> : <strong>{won(r.payoutAmount)}</strong>}</td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
      <Pager data={list.data} onPage={(p) => set("page", String(p))} />
      <FlightAffiliatePanel month={month} />
    </>
  );
}

/** 항공 제휴 (BR-95): 우리 이동 수와 제휴처 보고를 나란히. 기록한 사람 말고 다른 재무 담당이 입금 확인 */
function FlightAffiliatePanel({ month }: { month: string }) {
  const q = useFlightAffiliate(month);
  const act = useFlightAffiliateAction(month);
  const me = useAdminMe();
  const canFinance = useCan("finance");
  const [f, setF] = useState({ reportedClicks: "", reportedBookings: "", commissionAmount: "", memo: "" });
  const d = q.data;
  useEffect(() => {
    act.reset();
    if (!d) return;
    setF({
      reportedClicks: d.reportedClicks == null ? "" : String(d.reportedClicks),
      reportedBookings: d.status === "none" ? "" : String(d.reportedBookings),
      commissionAmount: d.status === "none" ? "" : String(d.commissionAmount),
      memo: d.memo ?? "",
    });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [d?.status, d?.recordedAt, month]);
  const num = (s: string) => Number(s.replace(/[,\s원]/g, ""));
  const valid = f.reportedBookings !== "" && f.commissionAmount !== "" && Number.isInteger(num(f.reportedBookings)) && Number.isInteger(num(f.commissionAmount));
  const sameAdmin = !!d && !!me.data && d.recordedBy === me.data.email;
  return (
    <section className="panel stack" aria-label="항공 제휴 정산" style={{ marginTop: 24 }}>
      <h2 style={{ margin: 0 }}>항공 제휴 {month}</h2>
      {q.isPending ? (
        <p className="muted">불러오는 중…</p>
      ) : q.isError || !d ? (
        <p className="err">{q.error ? errorMessage(q.error) : "정산 월을 골라 주세요"}</p>
      ) : (
        <>
          <p className="small muted">
            우리 기록: 항공 검색에서 제휴처로 이동 <strong className="mono">{d.clicks}</strong>회 ·{" "}
            {d.status === "none" ? "아직 제휴처 보고를 기록하지 않았어요." : d.status === "recorded" ? `기록 ${fmtKst(d.recordedAt ?? "")} · ${d.recordedBy}` : `입금 확인 ${fmtKst(d.receivedAt ?? "")} · ${d.receivedBy}`}
          </p>
          {d.status === "received" ? (
            <dl className="kv">
              <dt>보고 이동 수</dt><dd className="mono">{d.reportedClicks ?? "—"}</dd>
              <dt>보고 예약 수</dt><dd className="mono">{d.reportedBookings}</dd>
              <dt>수수료</dt><dd className="mono"><strong>{won(d.commissionAmount)}</strong></dd>
              {d.memo && (<><dt>메모</dt><dd>{d.memo}</dd></>)}
            </dl>
          ) : canFinance ? (
            <form
              className="stack"
              onSubmit={(e) => {
                e.preventDefault();
                act.mutate({
                  action: "record",
                  body: {
                    reportedClicks: f.reportedClicks === "" ? null : num(f.reportedClicks),
                    reportedBookings: num(f.reportedBookings),
                    commissionAmount: num(f.commissionAmount),
                    memo: f.memo.trim() || null,
                  },
                });
              }}
            >
              <div className="toolbar" style={{ marginBottom: 0 }}>
                <label className="small">보고 이동 수 <input inputMode="numeric" value={f.reportedClicks} onChange={(e) => setF({ ...f, reportedClicks: e.target.value })} aria-label="보고 이동 수" style={{ width: 90 }} /></label>
                <label className="small">보고 예약 수 <input inputMode="numeric" value={f.reportedBookings} onChange={(e) => setF({ ...f, reportedBookings: e.target.value })} aria-label="보고 예약 수" style={{ width: 90 }} required /></label>
                <label className="small">수수료(원) <input inputMode="numeric" value={f.commissionAmount} onChange={(e) => setF({ ...f, commissionAmount: e.target.value })} aria-label="수수료" style={{ width: 120 }} required /></label>
              </div>
              <input value={f.memo} maxLength={300} placeholder="메모 (보고서 이름 등, 선택)" onChange={(e) => setF({ ...f, memo: e.target.value })} aria-label="메모" />
              <div className="toolbar" style={{ marginBottom: 0 }}>
                <button className="btn primary" type="submit" disabled={act.isPending || !valid}>{d.status === "none" ? "보고 기록" : "기록 고치기"}</button>
                {d.status === "recorded" && (
                  <button
                    className="btn"
                    type="button"
                    disabled={act.isPending || sameAdmin}
                    title={sameAdmin ? "기록한 담당자는 입금 확인을 할 수 없어요" : undefined}
                    onClick={() => act.mutate({ action: "received" })}
                  >
                    입금 확인
                  </button>
                )}
              </div>
              {sameAdmin && d.status === "recorded" && <p className="small muted">기록한 담당자는 입금 확인을 할 수 없어요. 다른 재무 담당이 통장을 보고 눌러 주세요.</p>}
            </form>
          ) : (
            <p className="small muted">{d.status === "none" ? "기록 없음" : `수수료 ${won(d.commissionAmount)} (입금 확인 전)`}</p>
          )}
          {act.isError && <p className="err" role="alert">{errorMessage(act.error)}</p>}
        </>
      )}
    </section>
  );
}
