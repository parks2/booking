import { useState, type FormEvent } from "react";
import { useNavigate } from "react-router-dom";
import { errorMessage, usePartnerChangePassword, usePartnerMe } from "@yeogi/api";

/** 비밀번호 바꾸기. 임시 비밀번호로 들어오면 여기서 바꿔야 다른 화면이 열린다 */
export function PasswordPage() {
  const me = usePartnerMe();
  const change = usePartnerChangePassword();
  const nav = useNavigate();
  const [current, setCurrent] = useState("");
  const [next, setNext] = useState("");
  const [again, setAgain] = useState("");
  const forced = !!me.data?.mustChangePassword;
  const mismatch = again !== "" && next !== again;

  function submit(e: FormEvent) {
    e.preventDefault();
    if (next !== again) return;
    change.mutate({ currentPassword: current, newPassword: next }, { onSuccess: () => forced && nav("/", { replace: true }) });
  }

  return (
    <form className="panel stack narrow" onSubmit={submit}>
      <h1>비밀번호 바꾸기</h1>
      {forced && <p className="notice small" role="note">운영팀에서 받은 임시 비밀번호예요. 쓰실 비밀번호로 바꿔 주세요.</p>}
      <label className="field">
        {forced ? "임시 비밀번호" : "지금 비밀번호"}
        <input type="password" autoComplete="current-password" value={current} onChange={(e) => setCurrent(e.target.value)} required />
      </label>
      <label className="field">
        새 비밀번호
        <input type="password" autoComplete="new-password" value={next} minLength={10} onChange={(e) => setNext(e.target.value)} required aria-describedby="pw-rule" />
      </label>
      <span id="pw-rule" className="hint muted" style={{ marginTop: -8 }}>10자 이상, 문자와 숫자를 섞고 아이디는 넣지 마세요.</span>
      <label className="field">
        새 비밀번호 한 번 더
        <input type="password" autoComplete="new-password" value={again} onChange={(e) => setAgain(e.target.value)} required aria-invalid={mismatch} />
      </label>
      {mismatch && <p className="err small">새 비밀번호가 서로 달라요.</p>}
      {change.isError && <p className="err" role="alert">{errorMessage(change.error)}</p>}
      {change.isSuccess && !forced && <p className="ok-msg" role="status">비밀번호를 바꿨어요. 다른 기기에서는 다시 로그인해야 해요.</p>}
      <button className="btn primary" disabled={change.isPending || mismatch}>{change.isPending ? "바꾸는 중…" : "바꾸기"}</button>
    </form>
  );
}
