import { usePhoneAuth } from "@yeogi/api";

type Auth = ReturnType<typeof usePhoneAuth>;

/** 가입 없이 휴대폰 번호 인증으로 열기 (내 이용권·주문 조회 공용) */
export function PhoneGate({ auth, title, lead }: { auth: Auth; title: string; lead: string }) {
  return (
    <>
      <section className="hero-msg">
        <h1>{title}</h1>
        <p className="muted small">{lead}</p>
      </section>
      <form
        className="box"
        onSubmit={(e) => {
          e.preventDefault();
          if (auth.codeSent) void auth.verify();
          else void auth.sendCode();
        }}
      >
        <label className="field">
          휴대폰 번호 (주문할 때 쓴 번호, 쿠폰을 받은 번호)
          <div className="inline">
            <input inputMode="tel" autoComplete="tel" placeholder="010-1234-5678" value={auth.phone} onChange={(e) => auth.setPhone(e.target.value)} />
            <button type="button" className="btn small ghost" disabled={!auth.phoneOk || auth.sending || auth.resendIn > 0} onClick={auth.sendCode}>
              {auth.resendIn > 0 ? `재전송 ${auth.resendIn}초` : auth.codeSent ? "재전송" : "인증번호 받기"}
            </button>
          </div>
        </label>
        {auth.codeSent && (
          <div className="inline">
            <input
              className="input"
              inputMode="numeric"
              autoComplete="one-time-code"
              maxLength={6}
              placeholder="인증번호 6자리"
              aria-label="인증번호 6자리"
              value={auth.code}
              onChange={(e) => auth.setCode(e.target.value)}
            />
            <button className="btn small" disabled={auth.code.length !== 6 || auth.verifying}>
              확인
            </button>
          </div>
        )}
        {auth.error && (
          <p className="err" role="alert">
            {auth.error}
          </p>
        )}
        <p className="muted small">인증은 이 탭에서만 유지돼요. 공용 기기라면 다 본 뒤 탭을 닫아 주세요.</p>
      </form>
    </>
  );
}

/** 인증한 번호 표시 + 다른 번호로 보기 */
export function SignedAs({ auth }: { auth: Auth }) {
  const p = auth.guest?.phone ?? "";
  return (
    <p className="muted small pad">
      {p.slice(0, 3)}-****-{p.slice(-4)} 번호로 보고 있어요 ·{" "}
      <button className="link" onClick={auth.signOut}>
        다른 번호로 보기
      </button>
    </p>
  );
}
