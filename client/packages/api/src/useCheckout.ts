// 주문서 화면의 상태와 동작. 웹·앱은 이 훅을 그리기만 한다.
import { useEffect, useMemo, useState } from "react";
import { ApiError } from "./client";
import {
  draftProblem,
  draftTotals,
  isPhone,
  newIdempotencyKey,
  normalizePhone,
  requiredTerms,
  toOrderRequest,
  type CheckoutDraft,
} from "./checkout";
import { useCreateOrder, useSendOtp, useTerms, useVerifyOtp } from "./hooks";
import type { CheckoutStore } from "./store";

export function errorMessage(e: unknown): string {
  if (e instanceof ApiError) {
    if (e.status === 0 || e.status >= 500) return "잠시 연결이 원활하지 않아요. 다시 시도해 주세요.";
    return e.problem.detail ?? e.problem.title ?? "요청을 처리하지 못했어요";
  }
  return "잠시 연결이 원활하지 않아요. 다시 시도해 주세요.";
}

export type Placed = { orderNo: string; amount: number; orderName: string; buyerName: string };

export function useCheckout(draft: CheckoutDraft | null, store: CheckoutStore) {
  const remembered = useMemo(() => store.buyer(), [store]);
  const [name, setName] = useState(remembered?.name ?? "");
  const [phone, setPhoneRaw] = useState(remembered?.phone ?? "");
  const [remember, setRemember] = useState(() => store.rememberBuyer());
  const [code, setCode] = useState("");
  const [verificationId, setVerificationId] = useState<string | null>(null);
  const [resendAt, setResendAt] = useState(0);
  const [now, setNow] = useState(() => Date.now());
  const [token, setToken] = useState<string | null>(() => store.guest(normalizePhone(remembered?.phone ?? ""))?.token ?? null);
  const [agreed, setAgreedState] = useState<Set<string>>(() => new Set(store.agreed()));
  const setAgreed = (next: Set<string> | ((prev: Set<string>) => Set<string>)) =>
    setAgreedState((prev) => {
      const v = typeof next === "function" ? next(prev) : next;
      store.saveAgreed([...v]);
      return v;
    });
  const [error, setError] = useState<string | null>(null);

  const terms = useTerms();
  const sendOtp = useSendOtp();
  const verifyOtp = useVerifyOtp();
  const createOrder = useCreateOrder();

  // 재전송 버튼 카운트다운
  useEffect(() => {
    if (resendAt <= now) return;
    const t = setTimeout(() => setNow(Date.now()), 1000);
    return () => clearTimeout(t);
  }, [resendAt, now]);

  const setPhone = (v: string) => {
    setPhoneRaw(v);
    // 번호를 바꾸면 인증을 다시 받는다 (토큰은 인증한 번호로만 쓸 수 있다, BR-12)
    const g = store.guest(normalizePhone(v));
    setToken(g?.token ?? null);
    setVerificationId(null);
    setCode("");
  };

  const has = { coupon: !!draft?.coupon, booking: (draft?.bookings.length ?? 0) > 0 };
  const required = requiredTerms(terms.data ?? [], has);
  // 렌터카 운전자 조건 등 견적이 내건 조건도 함께 동의받는다 (BR-91)
  const conditions = draft?.bookings.flatMap((b) => b.quote.conditions) ?? [];
  const allAgreed = required.length > 0 && required.every((t) => agreed.has(t.id)) && (conditions.length === 0 || agreed.has("conditions"));
  const toggleAll = () =>
    setAgreed(allAgreed ? new Set() : new Set([...required.map((t) => t.id), ...(conditions.length ? ["conditions"] : [])]));
  const toggle = (id: string) =>
    setAgreed((prev) => {
      const next = new Set(prev);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });

  const totals = draft ? draftTotals(draft) : { booking: 0, coupon: 0, total: 0 };
  const problem = draft ? draftProblem(draft) : "담긴 상품이 없어요";
  const nameOk = name.trim().length > 0 && name.trim().length <= 20;
  const phoneOk = isPhone(phone);
  const canPay = !problem && nameOk && !!token && allAgreed && !createOrder.isPending;


  async function sendCode() {
    setError(null);
    if (!phoneOk) return setError("휴대폰 번호를 확인해 주세요");
    try {
      const r = await sendOtp.mutateAsync(normalizePhone(phone));
      setVerificationId(r.verificationId);
      setResendAt(Date.now() + r.resendAfter * 1000);
      setNow(Date.now());
    } catch (e) {
      setError(errorMessage(e));
    }
  }

  async function verify() {
    if (!verificationId) return;
    setError(null);
    try {
      const r = await verifyOtp.mutateAsync({ verificationId, code: code.trim() });
      const p = normalizePhone(phone);
      store.saveGuest({ token: r.guestToken, phone: p, expiresAt: Date.now() + r.expiresIn * 1000 });
      setToken(r.guestToken);
      setVerificationId(null);
    } catch (e) {
      setError(errorMessage(e));
    }
  }

  async function submit(): Promise<Placed | null> {
    if (!draft || !token) return null;
    setError(null);
    const body = toOrderRequest(draft, { name, phone }, [...required.map((t) => t.id)]);
    // 같은 주문 내용이면 같은 Idempotency-Key (두 번 누르거나 결제창에서 취소하고 돌아와도 주문 1건). 내용이 바뀌면 새 키
    const json = JSON.stringify(body);
    const prev = store.attempt();
    const key = prev?.body === json ? prev.key : newIdempotencyKey();
    store.saveAttempt({ body: json, key, dueAt: prev?.body === json ? prev.dueAt : undefined });
    try {
      const r = await createOrder.mutateAsync({ body, token, idempotencyKey: key });
      store.saveAttempt({ body: json, key, dueAt: r.paymentDueAt });
      const buyer = { name: name.trim(), phone: normalizePhone(phone) };
      store.saveSessionBuyer(buyer);
      store.saveBuyer(remember ? buyer : null);
      if (draft.purpose === "gift") store.rememberRecipients(draft.recipients);
      // 같은 주문을 다시 결제하면 승인 키도 그대로 둔다
      const kept = store.pending(r.orderNo);
      store.savePending({ orderNo: r.orderNo, amount: r.total, confirmKey: kept?.confirmKey ?? newIdempotencyKey() });
      return { orderNo: r.orderNo, amount: r.toss.amount, orderName: r.toss.orderName, buyerName: name.trim() };
    } catch (e) {
      if (e instanceof ApiError && e.status === 401) {
        // 인증 토큰이 끝났다 → 다시 인증
        setToken(null);
        setError("인증이 끝났어요. 인증번호를 다시 받아 주세요");
      } else {
        setError(errorMessage(e));
      }
      return null;
    }
  }

  return {
    // 구매자
    name,
    setName,
    phone,
    setPhone,
    remember,
    setRemember,
    phoneOk,
    nameOk,
    // 인증
    code,
    setCode,
    codeSent: !!verificationId,
    verified: !!token,
    resendIn: Math.max(0, Math.ceil((resendAt - now) / 1000)),
    sendCode,
    verify,
    sending: sendOtp.isPending,
    verifying: verifyOtp.isPending,
    // 약관
    termsLoading: terms.isPending,
    termsError: terms.isError,
    required,
    conditions,
    agreed,
    allAgreed,
    toggle,
    toggleAll,
    // 결제
    totals,
    problem,
    canPay,
    paying: createOrder.isPending,
    submit,
    error,
  };
}
