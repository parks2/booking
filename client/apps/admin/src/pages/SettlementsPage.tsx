import { useState } from "react";
import { Link, useSearchParams } from "react-router-dom";
import {
  errorMessage,
  SETTLEMENT_STATUS_LABELS,
  useAdminDownload,
  useGenerateSettlements,
  useSettlements,
  won,
} from "@yeogi/api";
import { Pager, pageOf } from "../Pager";
import { useCan } from "../Shell";

/** 한국 시간 기준 지난달 YYYY-MM (정산은 끝난 달만 만들 수 있어요) */
export function lastMonthKst(now = new Date()): string {
  const kst = new Date(now.getTime() + 9 * 3600_000);
  const y = kst.getUTCFullYear();
  const m = kst.getUTCMonth(); // 0-based: 이번 달 - 1
  return m === 0 ? `${y - 1}-12` : `${y}-${String(m).padStart(2, "0")}`;
}

const STATUS_BADGE: Record<string, string> = { draft: "", confirmed: " warn", paid: " ok" };

/**
 * 가맹점 월 정산 (BR-60·61·105): 끝난 달의 사용 확인된 직접 발행 쿠폰과 이용 완료된 직접 계약 숙소 예약을 가맹점별로 모아 수수료를 떼고 지급한다.
 * 생성(재무) → 확정(재무, 계좌 스냅샷) → 이체 → 지급 완료(확정한 사람 말고 다른 재무 담당).
 * 그 달 정산이 확정된 뒤에 확인된 쿠폰은 다음에 만드는 정산에 '이월'로 들어가요.
 */
export function SettlementsPage() {
  const [sp, setSp] = useSearchParams();
  const month = sp.get("month") ?? lastMonthKst();
  const status = sp.get("status") ?? "";
  const canFinance = useCan("finance");
  const list = useSettlements(month, status, pageOf(sp));
  const gen = useGenerateSettlements();
  const dl = useAdminDownload();
  const [confirmGen, setConfirmGen] = useState(false);
  const set = (k: string, v: string) => {
    const n = new URLSearchParams(sp);
    if (v) n.set(k, v);
    else n.delete(k);
    if (k !== "page") n.delete("page"); // 조건이 바뀌면 첫 쪽부터
    setSp(n, { replace: true });
    if (k !== "page") gen.reset();
  };
  const rows = list.data?.items ?? [];
  // 합계는 쪽과 상관없이 조건 전체 (서버 계산)
  const confirmed = list.data?.confirmedCount ?? 0;
  return (
    <>
      <h1>정산</h1>
      <div className="toolbar">
        <label className="small">
          정산 월{" "}
          <input type="month" value={month} onChange={(e) => set("month", e.target.value)} aria-label="정산 월" />
        </label>
        <select value={status} onChange={(e) => set("status", e.target.value)} aria-label="정산 상태">
          <option value="">전체 상태</option>
          {Object.entries(SETTLEMENT_STATUS_LABELS).map(([k, v]) => (
            <option key={k} value={k}>{v}</option>
          ))}
        </select>
        {canFinance && (
          confirmGen ? (
            <>
              <span className="small">{month} 작성 중 정산을 다시 계산할까요?</span>
              <button
                className="btn primary"
                disabled={gen.isPending}
                onClick={() => gen.mutate(month, { onSettled: () => setConfirmGen(false) })}
              >
                {gen.isPending ? "만드는 중…" : "생성"}
              </button>
              <button className="btn" onClick={() => setConfirmGen(false)}>취소</button>
            </>
          ) : (
            <button className="btn primary" onClick={() => { gen.reset(); setConfirmGen(true); }}>정산 생성</button>
          )
        )}
        {canFinance && (
          <button
            className="btn"
            disabled={dl.isPending || confirmed === 0}
            title={confirmed === 0 ? "확정된 정산이 없어요" : undefined}
            onClick={() => dl.mutate(`/api/admin/v1/settlements/transfers.csv?month=${month}`)}
          >
            이체 목록 CSV
          </button>
        )}
      </div>
      {gen.isError && <p className="err" role="alert">{errorMessage(gen.error)}</p>}
      {gen.data && (
        <p className="ok-msg" role="status">
          {gen.data.month} 정산: 새로 {gen.data.created}곳, 다시 계산 {gen.data.regenerated}곳
          {gen.data.removed > 0 && `, 지움 ${gen.data.removed}곳`}
          {gen.data.carriedOver > 0 && `, 늦게 확인돼 이월한 건 ${gen.data.carriedOver}건`}
          {gen.data.locked > 0 && `, 확정·지급돼 그대로 둔 곳 ${gen.data.locked}곳`}
        </p>
      )}
      {dl.isError && <p className="err" role="alert">{errorMessage(dl.error)}</p>}
      {list.isPending ? (
        <p className="muted">불러오는 중…</p>
      ) : list.isError ? (
        <p className="err">{errorMessage(list.error)}</p>
      ) : rows.length === 0 ? (
        <p className="muted panel">{month} 정산이 없어요.{canFinance && " 달이 끝났다면 '정산 생성'으로 만들어 주세요."}</p>
      ) : (
        <table aria-label="정산 목록">
          <thead>
            <tr><th>가맹점</th><th>상태</th><th>쿠폰·예약</th><th>판매 금액</th><th>수수료</th><th>지급액</th><th>계좌</th></tr>
          </thead>
          <tbody>
            {rows.map((r) => (
              <tr key={r.id}>
                <td><Link to={`/settlements/${r.id}`}><strong>{r.merchantName}</strong></Link></td>
                <td><span className={`badge${STATUS_BADGE[r.status] ?? ""}`}>{SETTLEMENT_STATUS_LABELS[r.status] ?? r.status}</span></td>
                <td className="mono">{r.usedCount}건{r.bookingCount > 0 && <span className="small muted"> (예약 {r.bookingCount})</span>}{r.carriedCount > 0 && <span className="small muted"> (이월 {r.carriedCount})</span>}</td>
                <td className="mono num">{won(r.grossAmount)}</td>
                <td className="mono num">{won(r.commission)} <span className="small muted">({r.commissionBps / 100}%)</span></td>
                <td className="mono"><strong>{won(r.payoutAmount)}</strong></td>
                <td className="small">
                  {r.bankName ? `${r.bankName} ${r.accountMasked ?? ""}` : r.hasSettleAccount ? <span className="muted">등록됨</span> : <span className="err">미등록</span>}
                </td>
              </tr>
            ))}
          </tbody>
          <tfoot>
            <tr>
              <th>합계 {list.data.total}곳</th><th /><th className="mono">{list.data.usedCount}건</th>
              <th className="mono">{won(list.data.grossAmount)}</th><th className="mono">{won(list.data.commission)}</th>
              <th className="mono">{won(list.data.payoutAmount)}</th><th />
            </tr>
          </tfoot>
        </table>
      )}
      <Pager data={list.data} onPage={(p) => set("page", String(p))} />
    </>
  );
}
