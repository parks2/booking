import { useState, type FormEvent } from "react";
import { useNavigate, useSearchParams } from "react-router-dom";
import { errorMessage, usePartnerLogin } from "@yeogi/api";

export function LoginPage() {
  const [loginId, setLoginId] = useState("");
  const [password, setPassword] = useState("");
  const login = usePartnerLogin();
  const nav = useNavigate();
  const [params] = useSearchParams();
  const next = params.get("next");
  const notice = params.get("out")
    ? "로그아웃했어요."
    : params.get("expired")
      ? "로그인이 끊겼어요. 2시간 동안 쓰지 않았거나, 비밀번호가 바뀌었거나, 다른 곳에서 로그아웃했거나, 계정이 정지됐어요."
      : null;

  function submit(e: FormEvent) {
    e.preventDefault();
    login.mutate(
      { loginId, password },
      {
        onSuccess: (r) =>
          nav(
            r.user.mustChangePassword ? "/password" : next && next.startsWith("/") && !next.startsWith("//") ? next : "/",
            { replace: true },
          ),
      },
    );
  }

  return (
    <form className="panel login stack" onSubmit={submit}>
      <h1>여기선물 파트너</h1>
      <p className="small muted">운영팀에서 받은 아이디와 비밀번호로 로그인해 주세요.</p>
      {notice && <p className="muted small" role="status">{notice}</p>}
      <label className="field">
        아이디
        <input autoComplete="username" autoCapitalize="none" value={loginId} onChange={(e) => setLoginId(e.target.value)} required />
      </label>
      <label className="field">
        비밀번호
        <input type="password" autoComplete="current-password" value={password} onChange={(e) => setPassword(e.target.value)} required />
      </label>
      {login.isError && <p className="err" role="alert">{errorMessage(login.error)}</p>}
      <button className="btn primary" disabled={login.isPending}>{login.isPending ? "확인 중…" : "로그인"}</button>
      <p className="small muted">비밀번호를 잊으셨다면 운영팀에 초기화를 요청해 주세요.</p>
    </form>
  );
}
