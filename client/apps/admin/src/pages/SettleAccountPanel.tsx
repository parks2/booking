import { useState } from "react";
import { ApiError, errorMessage, useAdminBanks, useMerchantSettleAccount, useSetSettleAccount } from "@yeogi/api";
import { fmtKst } from "./BulkRefund";

/** 가맹점 정산 계좌 (재무만 바꿔요). 예금주 확인을 통과해야 저장되고, 화면에는 끝 4자리만 */
export function SettleAccountPanel({ merchantId, canEdit }: { merchantId: string; canEdit: boolean }) {
  const q = useMerchantSettleAccount(merchantId);
  const banks = useAdminBanks();
  const save = useSetSettleAccount(merchantId);
  const [editing, setEditing] = useState(false);
  const [bankCode, setBankCode] = useState("");
  const [account, setAccount] = useState("");
  const [holder, setHolder] = useState("");
  const [manual, setManual] = useState(false);
  const cur = q.data;
  return (
    <section className="panel stack" aria-label="정산 계좌">
      <h2 style={{ margin: 0 }}>정산 계좌</h2>
      {q.isPending ? (
        <p className="muted">불러오는 중…</p>
      ) : q.isError ? (
        <p className="err">{errorMessage(q.error)}</p>
      ) : cur ? (
        <dl className="kv">
          <dt>은행</dt><dd>{cur.bankName}</dd>
          <dt>계좌</dt><dd className="mono">{cur.accountMasked}</dd>
          <dt>예금주</dt><dd>{cur.holder}</dd>
          <dt>확인</dt><dd className="small">{fmtKst(cur.verifiedAt)} 예금주 확인{cur.holderCheck === "manual" ? "(직접 확인)" : ""}{cur.changedBy ? ` · ${cur.changedBy}` : ""}</dd>
        </dl>
      ) : (
        <p className="muted">등록된 정산 계좌가 없어요. 계좌가 있어야 정산을 확정할 수 있어요.</p>
      )}
      {save.isSuccess && !editing && <p className="ok-msg" role="status">예금주 확인을 마치고 저장했어요.</p>}
      {canEdit && !editing && (
        <button className="btn" onClick={() => { save.reset(); setEditing(true); setBankCode(cur?.bankCode ?? ""); setAccount(""); setHolder(cur?.holder ?? ""); }}>
          {cur ? "계좌 바꾸기" : "계좌 등록"}
        </button>
      )}
      {canEdit && editing && (
        <form
          className="stack panel-inner"
          onSubmit={(e) => {
            e.preventDefault();
            save.mutate({ bankCode, account, holder: holder.trim(), manualConfirmed: manual }, { onSuccess: () => setEditing(false) });
          }}
        >
          <select value={bankCode} onChange={(e) => setBankCode(e.target.value)} aria-label="정산 은행" required>
            <option value="">은행 고르기</option>
            {(banks.data ?? []).map((b) => (
              <option key={b.code} value={b.code}>{b.name}</option>
            ))}
          </select>
          <input value={account} onChange={(e) => setAccount(e.target.value)} placeholder="계좌번호 (숫자만)" inputMode="numeric" aria-label="정산 계좌번호" required />
          <input value={holder} onChange={(e) => setHolder(e.target.value)} placeholder="예금주 (사업자명)" aria-label="정산 예금주" required />
          <p className="small muted" style={{ margin: 0 }}>바꾼 사람은 24시간 동안 이 가맹점 정산을 확정할 수 없어요 (다른 재무 담당이 확인).</p>
          {save.isError && <p className="err" role="alert">{errorMessage(save.error)}</p>}
          {(manual || (save.error instanceof ApiError && save.error.problem.code === "MANUAL_CHECK_REQUIRED")) && (
            <label className="row small">
              <input type="checkbox" checked={manual} onChange={(e) => setManual(e.target.checked)} /> 통장 사본으로 예금주를 직접 확인했어요
            </label>
          )}
          <div className="toolbar" style={{ marginBottom: 0 }}>
            <button className="btn primary" disabled={save.isPending || !bankCode || !account || holder.trim().length < 2}>
              {save.isPending ? "예금주 확인 중…" : "확인하고 저장"}
            </button>
            <button type="button" className="btn" onClick={() => setEditing(false)}>취소</button>
          </div>
        </form>
      )}
    </section>
  );
}
