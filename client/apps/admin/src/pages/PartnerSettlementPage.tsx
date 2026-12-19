import { useState } from "react";
import { Link, useParams } from "react-router-dom";
import {
  errorMessage,
  PARTNER_KIND_LABELS,
  RECONCILE_LABELS,
  SETTLEMENT_STATUS_LABELS,
  useAdminMe,
  usePartnerSettlement,
  usePartnerSettlementAction,
  won,
} from "@yeogi/api";
import { useCan } from "../Shell";
import { fmtKst } from "./BulkRefund";

const RESULT_BADGE: Record<string, string> = {
  matched: " ok",
  amount_diff: " danger",
  missing_in_statement: " warn",
  missing_in_ledger: " danger",
  pending: "",
};

/**
 * 벤더·공급사 정산 상세: 원장 건과 정산서 건을 거래 ID(벤더) · 예약번호(공급사)로 맞춘 결과.
 * 정산서 CSV는 "거래ID,금액" 두 열 (머리줄·따옴표·"1,000원" 표기 가능, 같은 ID는 합산).
 */
export function PartnerSettlementPage() {
  const { id = "" } = useParams();
  const q = usePartnerSettlement(id);
  const act = usePartnerSettlementAction(id);
  const me = useAdminMe();
  const canFinance = useCan("finance");
  const [reason, setReason] = useState("");
  const [onlyDiff, setOnlyDiff] = useState(false);
  if (q.isPending) return <p className="muted">불러오는 중…</p>;
  if (q.isError) return <p className="err">{errorMessage(q.error)}</p>;
  const s = q.data;
  const month = s.periodStart.slice(0, 7);
  const hasStatement = s.statementAmount != null;
  const sameAdmin = s.status === "confirmed" && !!me.data && s.confirmedBy === me.data.email;
  const lines = onlyDiff ? s.lines.filter((l) => l.result !== "matched") : s.lines;
  const upload = async (file: File) => {
    act.reset();
    act.mutate({ action: "statement", csv: await file.text() });
  };
  return (
    <>
      <p className="small"><Link to={`/partner-settlements?month=${month}`}>← {month} 벤더·공급사 정산</Link></p>
      <h1>
        {s.partnerName}{" "}
        <span className={`badge${s.status === "paid" ? " ok" : s.status === "confirmed" ? " warn" : ""}`} aria-label="정산 상태">
          {SETTLEMENT_STATUS_LABELS[s.status] ?? s.status}
        </span>
      </h1>
      <p className="muted small">{PARTNER_KIND_LABELS[s.partnerKind] ?? s.partnerKind} · {s.periodStart} ~ {s.periodEnd}</p>
        <section className="panel stack" aria-label="정산 처리" style={{ maxWidth: 720, marginBottom: 24 }}>
          <dl className="kv">
            <dt>원장 기준</dt><dd className="mono">{s.expectedCount}건 · {won(s.expectedAmount)}</dd>
            <dt>정산서</dt><dd className="mono">{hasStatement ? `${s.statementCount}건 · ${won(s.statementAmount ?? 0)}` : <span className="muted">아직 없음</span>}</dd>
            {s.statementAt && (<><dt>정산서 올림</dt><dd className="small">{fmtKst(s.statementAt)} · {s.statementBy}</dd></>)}
            {hasStatement && (<><dt>차이</dt><dd className="mono">{won((s.statementAmount ?? 0) - s.expectedAmount)} ({s.mismatchCount}건 다름)</dd></>)}
            {s.payoutAmount != null && (<><dt>지급액</dt><dd className="mono"><strong>{won(s.payoutAmount)}</strong></dd></>)}
            {s.diffReason && (<><dt>차이 사유</dt><dd>{s.diffReason}</dd></>)}
            {s.confirmedAt && (<><dt>확정</dt><dd className="small">{fmtKst(s.confirmedAt)} · {s.confirmedBy}</dd></>)}
            {s.paidAt && (<><dt>지급 완료</dt><dd className="small">{fmtKst(s.paidAt)} · {s.paidBy}</dd></>)}
          </dl>
          {act.isError && <p className="err" role="alert">{errorMessage(act.error)}</p>}
          {canFinance && s.status === "draft" && (
            <>
              <label className="small stack">
                상대 정산서 CSV (거래ID,금액)
                <input
                  type="file"
                  accept=".csv,text/csv"
                  aria-label="정산서 CSV"
                  disabled={act.isPending}
                  onChange={(e) => {
                    const file = e.target.files?.[0];
                    if (file) void upload(file);
                    e.target.value = "";
                  }}
                />
              </label>
              {hasStatement && s.mismatchCount > 0 && (
                <textarea
                  value={reason}
                  maxLength={300}
                  rows={3}
                  placeholder="원장과 다른 건이 있어요. 확정하려면 사유를 적어 주세요 (300자)"
                  aria-label="차이 사유"
                  onChange={(e) => setReason(e.target.value)}
                />
              )}
              <p className="small muted">확정하면 정산서 금액이 지급액이 되고, 다시 만들어도 바뀌지 않아요.</p>
              <button
                className="btn primary"
                disabled={act.isPending || !hasStatement || (s.mismatchCount > 0 && !reason.trim())}
                onClick={() => act.mutate({ action: "confirm", diffReason: reason.trim() || undefined })}
              >
                정산 확정
              </button>
            </>
          )}
          {canFinance && s.status === "confirmed" && (
            <>
              <p className="small muted">
                {sameAdmin ? "확정한 담당자는 지급 완료를 누를 수 없어요. 다른 재무 담당이 이체를 확인하고 눌러 주세요." : "이체를 마쳤다면 지급 완료로 바꿔 주세요."}
              </p>
              <button className="btn primary" disabled={act.isPending || sameAdmin} onClick={() => act.mutate({ action: "paid" })}>지급 완료</button>
            </>
          )}
          {s.status === "paid" && <p className="ok-msg">지급까지 끝난 정산이에요.</p>}
        </section>
        <section className="stack" aria-label="대사 결과">
          <div className="toolbar" style={{ marginBottom: 0 }}>
            <h2 style={{ margin: 0 }}>건별 대사 {s.lines.length}건</h2>
            {hasStatement && (
              <label className="small"><input type="checkbox" checked={onlyDiff} onChange={(e) => setOnlyDiff(e.target.checked)} /> 다른 건만 ({s.mismatchCount})</label>
            )}
          </div>
          <table aria-label="대사 항목">
            <thead><tr><th>상품 · 거래 ID(예약번호)</th><th>원장</th><th>정산서</th><th>결과</th></tr></thead>
            <tbody>
              {lines.map((l) => (
                <tr key={l.ref}>
                  <td>
                    {l.itemName ?? <span className="muted">우리 원장에 없는 건</span>}
                    <br /><span className="small muted mono" style={{ wordBreak: "break-all" }}>{l.ref}</span>
                  </td>
                  <td className="mono num" style={{ whiteSpace: "nowrap" }}>{l.ourAmount == null ? "—" : won(l.ourAmount)}</td>
                  <td className="mono num" style={{ whiteSpace: "nowrap" }}>{l.theirAmount == null ? "—" : won(l.theirAmount)}</td>
                  <td style={{ whiteSpace: "nowrap" }}><span className={`badge${RESULT_BADGE[l.result] ?? ""}`}>{RECONCILE_LABELS[l.result] ?? l.result}</span></td>
                </tr>
              ))}
            </tbody>
          </table>
        </section>
    </>
  );
}
