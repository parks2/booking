import { useState } from "react";
import { TERM_KIND_LABELS, errorMessage, useCreateTerm, useAdminTerms } from "@yeogi/api";
import { useCan } from "../Shell";

const REQUIRED = ["service", "privacy", "refund", "privacy_recipient_refund", "travel_terms"];

function localNow(): string {
  const d = new Date(Date.now() + 5 * 60_000);
  d.setMinutes(d.getMinutes() - d.getTimezoneOffset());
  return d.toISOString().slice(0, 16);
}

/**
 * 약관 등록: 법률 검토를 마친 HTML을 올리면 저장소에 고정 주소로 올리고 해시를 남긴다.
 * 이미 올린 판은 고치지 않고, 새 판을 시행 시각과 함께 등록한다.
 */
export function TermsPage() {
  const canEdit = useCan("ops");
  const list = useAdminTerms();
  const create = useCreateTerm();
  const [kind, setKind] = useState("service");
  const [version, setVersion] = useState("");
  const [required, setRequired] = useState(true);
  const [effectiveAt, setEffectiveAt] = useState(localNow);
  const [bodyHtml, setBodyHtml] = useState("");

  const current = new Set(list.data?.filter((t) => t.current).map((t) => t.kind));
  const missing = REQUIRED.filter((k) => !current.has(k));

  return (
    <>
      <h1>약관</h1>
      <p className="muted">한 번 올린 판은 고칠 수 없어요. 바꿀 때는 새 판을 시행 시각과 함께 올리면, 그때부터 고객 동의 화면에 새 판이 보여요.</p>
      {list.data && missing.length > 0 && (
        <p className="err panel" role="alert">지금 시행 중인 판이 없는 필수 약관: {missing.map((k) => TERM_KIND_LABELS[k] ?? k).join(", ")}</p>
      )}
      <div className="grid2">
        <div>
          {list.isPending ? <p className="muted">불러오는 중…</p> : list.isError ? <p className="err">{errorMessage(list.error)}</p> : (
            <table aria-label="약관 목록">
              <thead><tr><th>종류</th><th>판</th><th>시행</th><th>원문</th></tr></thead>
              <tbody>
                {list.data.map((t) => (
                  <tr key={t.id}>
                    <td>{TERM_KIND_LABELS[t.kind] ?? t.kind}{t.required ? "" : <span className="muted small"> (선택)</span>}</td>
                    <td>{t.version}{t.current && <span className="badge ok" style={{ marginLeft: 6 }}>시행 중</span>}</td>
                    <td className="small">{new Date(t.effectiveAt).toLocaleString("ko-KR")}</td>
                    <td className="small"><a href={t.bodyUrl} target="_blank" rel="noreferrer">보기</a> <span className="muted" title={t.bodySha256}>{t.bodySha256.slice(0, 8)}</span></td>
                  </tr>
                ))}
              </tbody>
            </table>
          )}
        </div>
        {canEdit && (
          <form className="panel stack" aria-label="새 판 등록"
            onSubmit={(e) => {
              e.preventDefault();
              create.mutate(
                { kind, version, required, effectiveAt: new Date(effectiveAt).toISOString(), bodyHtml },
                { onSuccess: () => { setVersion(""); setBodyHtml(""); } },
              );
            }}>
            <h2>새 판 등록</h2>
            <label>종류
              <select value={kind} onChange={(e) => { setKind(e.target.value); setRequired(e.target.value !== "marketing"); }}>
                {Object.entries(TERM_KIND_LABELS).map(([k, v]) => <option key={k} value={k}>{v}</option>)}
              </select>
            </label>
            <label>판 이름
              <input value={version} onChange={(e) => setVersion(e.target.value)} placeholder="예: 2027.01" maxLength={20} required />
            </label>
            <label>시행 시각
              <input type="datetime-local" value={effectiveAt} onChange={(e) => setEffectiveAt(e.target.value)} required />
            </label>
            <label className="row">
              <input type="checkbox" checked={required} onChange={(e) => setRequired(e.target.checked)} /> 필수 동의
            </label>
            <label>원문 HTML (법률 검토 최종본)
              <textarea rows={10} value={bodyHtml} onChange={(e) => setBodyHtml(e.target.value)} required />
            </label>
            <button className="btn primary" disabled={create.isPending}>올리기</button>
            {create.isError && <p className="err" role="alert">{errorMessage(create.error)}</p>}
            {create.isSuccess && <p className="ok-msg" role="status">{create.data.version}판을 올렸어요</p>}
          </form>
        )}
      </div>
    </>
  );
}
