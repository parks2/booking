import { useState, type FormEvent } from "react";
import { errorMessage, usePinStatus, useSetPin } from "@yeogi/api";

/** 직원 PIN 정하기·바꾸기 (BR-45). 쿠폰 사용 처리·취소 때 이 PIN을 넣어요 */
export function PinPage() {
  const st = usePinStatus();
  const set = useSetPin();
  const [password, setPassword] = useState("");
  const [pin, setPin] = useState("");
  const [again, setAgain] = useState("");
  const mismatch = again !== "" && pin !== again;
  function submit(e: FormEvent) {
    e.preventDefault();
    if (pin !== again) return;
    set.mutate({ password, pin }, { onSuccess: () => { setPassword(""); setPin(""); setAgain(""); } });
  }
  return (
    <form className="panel stack narrow" onSubmit={submit}>
      <h1>직원 PIN</h1>
      <p className="small muted">
        {st.data?.pinSet
          ? `정한 날: ${st.data.pinRotatedAt ? new Date(st.data.pinRotatedAt).toLocaleDateString("ko-KR", { timeZone: "Asia/Seoul" }) : "—"}${st.data.changeRecommended ? " · 90일이 지나 바꾸기를 권해요" : ""}`
          : "아직 PIN이 없어요. 쿠폰을 사용 처리하려면 PIN이 필요해요."}
      </p>
      <label className="field">
        로그인 비밀번호 (본인 확인)
        <input type="password" autoComplete="current-password" value={password} onChange={(e) => setPassword(e.target.value)} required />
      </label>
      <label className="field">
        새 PIN 6자리
        <input type="password" inputMode="numeric" maxLength={6} pattern="\d{6}" value={pin} onChange={(e) => setPin(e.target.value.replace(/\D/g, ""))} required aria-describedby="pin-rule" className="pin" />
      </label>
      <span id="pin-rule" className="hint muted" style={{ marginTop: -8 }}>같은 숫자 반복(111111)·연속 숫자(123456)는 쓸 수 없어요. 다른 직원과 같이 쓰지 마세요.</span>
      <label className="field">
        새 PIN 한 번 더
        <input type="password" inputMode="numeric" maxLength={6} value={again} onChange={(e) => setAgain(e.target.value.replace(/\D/g, ""))} required className="pin" />
      </label>
      {mismatch && <p className="err small">PIN이 서로 달라요.</p>}
      {set.isError && <p className="err" role="alert">{errorMessage(set.error)}</p>}
      {set.isSuccess && <p className="ok-msg" role="status">직원 PIN을 저장했어요.</p>}
      <button className="btn primary" disabled={set.isPending || mismatch || pin.length !== 6}>{set.isPending ? "저장 중…" : "저장"}</button>
    </form>
  );
}
