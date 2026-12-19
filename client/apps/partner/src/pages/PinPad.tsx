import { useState, type FormEvent } from "react";

/** 직원 PIN 6자리 입력 (숫자 키패드). 화면에 숫자를 보이지 않는다 */
export function PinForm({ label, busy, onSubmit, submitText }: { label: string; busy: boolean; onSubmit: (pin: string) => void; submitText: string }) {
  const [pin, setPin] = useState("");
  function submit(e: FormEvent) {
    e.preventDefault();
    if (pin.length === 6) onSubmit(pin);
  }
  return (
    <form className="stack" onSubmit={submit}>
      <label className="field">
        {label}
        <input
          type="password"
          inputMode="numeric"
          autoComplete="off"
          pattern="\d{6}"
          maxLength={6}
          value={pin}
          onChange={(e) => setPin(e.target.value.replace(/\D/g, ""))}
          aria-label={label}
          className="pin"
          required
        />
      </label>
      <button className="btn primary big-btn" disabled={busy || pin.length !== 6}>{busy ? "확인 중…" : submitText}</button>
    </form>
  );
}
