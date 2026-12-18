import { useState, type FormEvent } from "react";
import { useNavigate, useSearchParams } from "react-router-dom";
import { errorMessage, useAdminLogin } from "@yeogi/api";

export function LoginPage() {
  const [email, setEmail] = useState("");
  const [password, setPassword] = useState("");
  const [otp, setOtp] = useState("");
  const login = useAdminLogin();
  const nav = useNavigate();
  const [params] = useSearchParams();
  const next = params.get("next");

  function submit(e: FormEvent) {
    e.preventDefault();
    login.mutate(
      { email, password, otp },
      { onSuccess: () => nav(next && next.startsWith("/") && !next.startsWith("//") ? next : "/products", { replace: true }) },
    );
  }

  return (
    <form className="panel login stack" onSubmit={submit}>
      <h1>여기선물 운영</h1>
      <label className="field">
        이메일
        <input type="email" autoComplete="username" value={email} onChange={(e) => setEmail(e.target.value)} required />
      </label>
      <label className="field">
        비밀번호
        <input type="password" autoComplete="current-password" value={password} onChange={(e) => setPassword(e.target.value)} required />
      </label>
      <label className="field">
        인증 코드 (인증 앱 6자리)
        <input inputMode="numeric" autoComplete="one-time-code" pattern="\d{6}" maxLength={6} value={otp} onChange={(e) => setOtp(e.target.value.replace(/\D/g, ""))} required />
      </label>
      {login.isError && <p className="err" role="alert">{errorMessage(login.error)}</p>}
      <button className="btn primary" disabled={login.isPending}>
        {login.isPending ? "확인 중…" : "로그인"}
      </button>
    </form>
  );
}
