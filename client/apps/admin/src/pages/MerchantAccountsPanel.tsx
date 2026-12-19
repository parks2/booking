import { useState, type FormEvent } from "react";
import { errorMessage, useMerchantAccountAction, useMerchantAccounts, type IssuedPassword } from "@yeogi/api";
import { fmtKst } from "./BulkRefund";

/**
 * 가맹점 어드민 계정 (대표·직원). 운영이 만들거나 비밀번호를 초기화하면 임시 비밀번호를 이 화면에서 한 번만 보여 줘요.
 * 가맹점은 첫 로그인에서 비밀번호를 바꿔야 해요. 정지하면 그 계정의 로그인이 바로 끊겨요. 정산은 대표 계정만 봐요.
 */
export function MerchantAccountsPanel({ merchantId, canEdit }: { merchantId: string; canEdit: boolean }) {
  const q = useMerchantAccounts(merchantId);
  const act = useMerchantAccountAction(merchantId);
  const [form, setForm] = useState({ loginId: "", name: "", role: "owner" as "owner" | "staff" });
  const [issued, setIssued] = useState<IssuedPassword | null>(null);
  const show = (r: unknown) => {
    if (r && typeof r === "object" && "temporaryPassword" in r) setIssued(r as IssuedPassword);
  };
  function submit(e: FormEvent) {
    e.preventDefault();
    setIssued(null);
    act.mutate({ action: "create", body: form }, { onSuccess: (r) => { show(r); setForm({ loginId: "", name: "", role: "staff" }); } });
  }
  const rows = q.data ?? [];
  return (
    <section className="panel stack" aria-label="가맹점 어드민 계정">
      <h2 style={{ margin: 0 }}>가맹점 어드민 계정</h2>
      {q.isPending ? (
        <p className="muted">불러오는 중…</p>
      ) : q.isError ? (
        <p className="err">{errorMessage(q.error)}</p>
      ) : rows.length === 0 ? (
        <p className="small muted">아직 계정이 없어요. 대표 계정부터 만들어 주세요.</p>
      ) : (
        <table aria-label="가맹점 계정 목록">
          <thead><tr><th>아이디</th><th>이름</th><th>상태</th><th>마지막 로그인</th>{canEdit && <th />}</tr></thead>
          <tbody>
            {rows.map((a) => (
              <tr key={a.id}>
                <td className="mono">{a.loginId}</td>
                <td>{a.name} <span className="badge">{a.role === "owner" ? "대표" : "직원"}</span></td>
                <td>
                  {!a.active ? <span className="badge danger">정지</span> : a.mustChangePassword ? <span className="badge warn">임시 비밀번호</span> : <span className="badge ok">사용 중</span>}
                </td>
                <td className="small">{a.lastLoginAt ? fmtKst(a.lastLoginAt) : <span className="muted">—</span>}</td>
                {canEdit && (
                  <td className="row">
                    <button className="btn small" disabled={act.isPending} onClick={() => { setIssued(null); act.mutate({ action: "reset", accountId: a.id }, { onSuccess: show }); }}>
                      비밀번호 초기화
                    </button>
                    <button className={`btn small${a.active ? " danger" : ""}`} disabled={act.isPending} onClick={() => act.mutate({ action: "active", accountId: a.id, active: !a.active })}>
                      {a.active ? "정지" : "다시 쓰기"}
                    </button>
                  </td>
                )}
              </tr>
            ))}
          </tbody>
        </table>
      )}
      {issued && (
        <div className="notice stack" role="status" style={{ gap: 6 }}>
          <strong>{issued.account.loginId} 임시 비밀번호</strong>
          <code className="mono" style={{ fontSize: 18 }}>{issued.temporaryPassword}</code>
          <span className="small muted">이 화면을 벗어나면 다시 볼 수 없어요. 가맹점에 전화 등 문자 아닌 방법으로 전해 주세요. 첫 로그인에서 바꿔야 해요.</span>
        </div>
      )}
      {act.isError && <p className="err" role="alert">{errorMessage(act.error)}</p>}
      {canEdit && (
        <form className="row" onSubmit={submit} aria-label="계정 만들기">
          <input value={form.loginId} placeholder="아이디 (영문 소문자·숫자)" aria-label="아이디" onChange={(e) => setForm({ ...form, loginId: e.target.value })} required style={{ width: 180 }} />
          <input value={form.name} placeholder="이름" aria-label="이름" maxLength={40} onChange={(e) => setForm({ ...form, name: e.target.value })} required style={{ width: 120 }} />
          <select value={form.role} aria-label="역할" onChange={(e) => setForm({ ...form, role: e.target.value as "owner" | "staff" })}>
            <option value="owner">대표 (정산 보기)</option>
            <option value="staff">직원</option>
          </select>
          <button className="btn primary" disabled={act.isPending}>계정 만들기</button>
        </form>
      )}
    </section>
  );
}
