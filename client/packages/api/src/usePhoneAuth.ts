// 휴대폰 번호 인증으로 "내 주문·내 이용권" 열기 (가입 없이, BR-12)
import { useEffect, useState } from "react";
import { isPhone, normalizePhone } from "./checkout";
import { useSendOtp, useVerifyOtp } from "./hooks";
import { errorMessage } from "./useCheckout";
import type { CheckoutStore, GuestSession } from "./store";

export function usePhoneAuth(store: CheckoutStore, purpose: "order_lookup" | "refund" = "order_lookup") {
  const [guest, setGuest] = useState<GuestSession | null>(() => store.guest());
  const [phone, setPhone] = useState(() => store.buyer()?.phone ?? "");
  const [code, setCode] = useState("");
  const [verificationId, setVerificationId] = useState<string | null>(null);
  const [resendAt, setResendAt] = useState(0);
  const [now, setNow] = useState(() => Date.now());
  const [error, setError] = useState<string | null>(null);
  const send = useSendOtp(purpose);
  const verify = useVerifyOtp();

  useEffect(() => {
    if (resendAt <= now) return;
    const t = setTimeout(() => setNow(Date.now()), 1000);
    return () => clearTimeout(t);
  }, [resendAt, now]);

  return {
    guest,
    phone,
    setPhone: (v: string) => {
      setPhone(v);
      setVerificationId(null);
      setCode("");
    },
    phoneOk: isPhone(phone),
    code,
    setCode: (v: string) => setCode(v.replace(/\D/g, "").slice(0, 6)),
    codeSent: !!verificationId,
    resendIn: Math.max(0, Math.ceil((resendAt - now) / 1000)),
    sending: send.isPending,
    verifying: verify.isPending,
    error,
    async sendCode() {
      setError(null);
      if (!isPhone(phone)) return setError("휴대폰 번호를 확인해 주세요");
      try {
        const r = await send.mutateAsync(normalizePhone(phone));
        setVerificationId(r.verificationId);
        setResendAt(Date.now() + r.resendAfter * 1000);
        setNow(Date.now());
      } catch (e) {
        setError(errorMessage(e));
      }
    },
    async verify() {
      if (!verificationId) return;
      setError(null);
      try {
        const r = await verify.mutateAsync({ verificationId, code });
        const g = { token: r.guestToken, phone: normalizePhone(phone), expiresAt: Date.now() + r.expiresIn * 1000 };
        store.saveGuest(g);
        setGuest(g);
        setVerificationId(null);
        setCode("");
      } catch (e) {
        setError(errorMessage(e));
      }
    },
    /** 다른 번호로 보기. 토큰이 끝났을 때(401)도 부른다 */
    signOut() {
      store.clearGuest();
      setGuest(null);
    },
  };
}
