import { useState } from "react";
import { errorMessage, usePartnerMe, useStaffAccounts, useStaffAction } from "@yeogi/api";

/** 직원 계정 (대표만): 만들기·비밀번호 초기화·정지. 임시 비밀번호는 한 번만 보여요 */
export function StaffPage() {
  const me = usePartnerMe();
  const list = useStaffAccounts();
  const act = useStaffAction();
  const [form, setForm] = useState({ loginId: "", name: "" });
  const [issued, setIssued] = useState<{ loginId: string; pw: string } | null>(null);
  if (me.data && me.data.role !== "owner") return <p className="panel muted">직원 계정은 대표 계정에서 관리해요.</p>;
  const show = (r: { temporaryPassword?: string; loginId?: string }) => r.temporaryPassword && setIssued({ loginId: r.loginId ?? "", pw: r.temporaryPassword });
  return (
    <div className="stack">
      <h1 style={{ margin: 0 }}>직원 계정</h1>
      <p className="small muted">직원은 쿠폰 사용 처리·예약 조회·체크인을 할 수 있어요. 승인·거절·재고·정산은 대표만 해요. 대표 계정은 운영팀에 요청해 주세요.</p>
      {issued && (
        <div className="notice stack" role="status" style={{ gap: 6 }}>
          <span><strong>{issued.loginId}</strong> 임시 비밀번호 — 지금만 보여요. 직원에게 직접 전해 주세요.</span>
          <code className="num" style={{ fontSize: 20 }}>{issued.pw}</code>
          <span className="small muted">첫 로그인에서 새 비밀번호로 바꿔야 해요.</span>
          <button className="btn small" onClick={() => setIssued(null)}>전달했어요</button>
        </div>
      )}
      {act.isError && <p className="err" role="alert">{errorMessage(act.error)}</p>}
      <form
        className="panel stack"
        aria-label="직원 계정 만들기"
        onSubmit={(e) => {
          e.preventDefault();
          act.mutate({ action: "create", ...form }, { onSuccess: (r) => { show(r); setForm({ loginId: "", name: "" }); } });
        }}
      >
        <label className="field">아이디 (영문 소문자·숫자 4자 이상)<input value={form.loginId} autoCapitalize="none" onChange={(e) => setForm({ ...form, loginId: e.target.value })} required /></label>
        <label className="field">이름<input value={form.name} maxLength={40} onChange={(e) => setForm({ ...form, name: e.target.value })} required /></label>
        <button className="btn primary" disabled={act.isPending}>직원 계정 만들기</button>
      </form>
      {list.isPending ? (
        <p className="muted">불러오는 중…</p>
      ) : list.isError ? (
        <p className="err">{errorMessage(list.error)}</p>
      ) : (
        <ul className="cards" aria-label="계정 목록">
          {list.data.map((a) => (
            <li key={a.id} className="panel stack" style={{ gap: 6 }}>
              <span className="row between">
                <strong>{a.name} <span className="small muted">{a.loginId}</span></strong>
                <span className={`badge${a.active ? " ok" : " warn"}`}>{a.role === "owner" ? "대표" : a.active ? "직원" : "정지"}</span>
              </span>
              <span className="small muted">
                {a.mustChangePassword ? "첫 로그인 전" : a.lastLoginAt ? `마지막 로그인 ${new Date(a.lastLoginAt).toLocaleString("ko-KR", { timeZone: "Asia/Seoul" })}` : "로그인 기록 없음"}
              </span>
              {a.role === "staff" && (
                <span className="row" style={{ gap: 8 }}>
                  <button className="btn small" disabled={act.isPending} onClick={() => act.mutate({ action: "reset", id: a.id }, { onSuccess: show })}>비밀번호 초기화</button>
                  <button className={`btn small${a.active ? " danger" : ""}`} disabled={act.isPending} onClick={() => act.mutate({ action: "active", id: a.id, active: !a.active })}>
                    {a.active ? "정지" : "다시 쓰기"}
                  </button>
                </span>
              )}
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}
