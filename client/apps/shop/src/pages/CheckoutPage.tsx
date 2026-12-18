import { useState } from "react";
import { Link, useNavigate } from "react-router-dom";
import {
  COUPON_POLICY,
  couponCount,
  MAX_BOOKINGS,
  MAX_SELF_QUANTITY,
  periodText,
  policyLines,
  termLabel,
  useCheckout,
  won,
  type CheckoutDraft,
} from "@yeogi/api";
import { store } from "../checkout/store";
import { openPayment, provider } from "../checkout/pay";
import { Bar } from "../components/Bar";

/** 주문서 (Checkout 목업). 예약·쿠폰을 한 번에 결제한다 (BR-89) */
export function CheckoutPage() {
  const nav = useNavigate();
  const [draft, setDraftState] = useState<CheckoutDraft | null>(() => store.draft());
  const c = useCheckout(draft, store);
  const [leaving, setLeaving] = useState(false);

  const setDraft = (d: CheckoutDraft | null) => {
    if (d && (d.coupon || d.bookings.length)) store.saveDraft(d);
    else store.clearDraft();
    setDraftState(d && (d.coupon || d.bookings.length) ? d : null);
  };

  if (!draft) {
    return (
      <div className="screen">
        <Bar title="주문서" />
        <div className="state">
          <p>담긴 상품이 없어요.</p>
          <Link className="btn ghost" to="/">
            상품 보러 가기
          </Link>
        </div>
      </div>
    );
  }

  const gift = draft.purpose === "gift";
  const pay = async () => {
    const placed = await c.submit();
    if (!placed) return;
    setLeaving(true);
    try {
      await openPayment(placed, (to) => nav(to));
    } catch {
      // 토스 결제창을 사용자가 닫으면 여기로 온다. 주문서는 그대로 두고 다시 누를 수 있다
      setLeaving(false);
    }
  };

  return (
    <div className="screen flow">
      <Bar title={gift ? "선물하기" : "주문서"} step={gift ? "2 / 2 단계" : undefined} />

      <section className="box" aria-label="주문 상품">
        <h2>
          주문 상품 {draft.bookings.length + (draft.coupon ? 1 : 0)}
          {!gift && draft.bookings.length < MAX_BOOKINGS && (
            <Link className="link" to="/booking">
              숙소 예약 추가
            </Link>
          )}
        </h2>
        {draft.bookings.map((b, i) => (
          <div className="item" key={b.quote.quoteId}>
            <span className="badge">예약</span>
            <div className="line">
              <strong>
                {b.quote.itemName} · {b.quote.optionName}
              </strong>
              <span className="price">{won(b.quote.amount)}</span>
            </div>
            <span className="muted small">
              {periodText(b.quote.startAt, b.quote.endAt)} · 성인 {b.quote.guests}
            </span>
            <div className="line">
              <span className="muted small">투숙객은 구매자와 같아요 (체크인 때 이름 확인)</span>
              <button className="link" onClick={() => setDraft({ ...draft, bookings: draft.bookings.filter((_, j) => j !== i) })}>
                빼기
              </button>
            </div>
          </div>
        ))}
        {draft.coupon && (
          <div className="item">
            <span className="badge coupon">쿠폰</span>
            <div className="line">
              <strong>{draft.coupon.name}</strong>
              <span className="price">{won(draft.coupon.unitPrice * couponCount(draft))}</span>
            </div>
            <div className="line">
              <span className="muted small">
                {gift ? `선물 ${draft.recipients.length}명` : "나에게"} · 유효 {draft.coupon.validDays}일
              </span>
              {gift ? (
                <button className="link" onClick={() => nav(`/gift/new/${draft.coupon!.productId}`)}>
                  받는 분 수정
                </button>
              ) : (
                <span className="qty">
                  <button
                    aria-label="하나 빼기"
                    onClick={() =>
                      draft.coupon!.quantity > 1
                        ? setDraft({ ...draft, coupon: { ...draft.coupon!, quantity: draft.coupon!.quantity - 1 } })
                        : setDraft({ ...draft, coupon: undefined })
                    }
                  >
                    −
                  </button>
                  <span aria-live="polite">{draft.coupon.quantity}</span>
                  <button
                    aria-label="하나 더"
                    disabled={draft.coupon.quantity >= MAX_SELF_QUANTITY}
                    onClick={() => setDraft({ ...draft, coupon: { ...draft.coupon!, quantity: draft.coupon!.quantity + 1 } })}
                  >
                    +
                  </button>
                </span>
              )}
            </div>
          </div>
        )}
      </section>

      <section className="box" aria-label="구매자">
        <h2>
          {gift ? "보내는 분" : draft.bookings.length ? "예약자·받는 분" : "받는 분"}
          <label className="check small">
            <input type="checkbox" checked={c.remember} onChange={(e) => c.setRemember(e.target.checked)} />
            다음에도 자동 입력
          </label>
        </h2>
        <label className="field">
          이름
          <input value={c.name} maxLength={20} autoComplete="name" onChange={(e) => c.setName(e.target.value)} />
        </label>
        <label className="field">
          휴대폰 {draft.bookings.length ? "(예약 확정·쿠폰 문자 수신)" : gift ? "(결제·발송 결과 수신)" : "(쿠폰 문자 수신)"}
          <div className="inline">
            <input inputMode="tel" autoComplete="tel" placeholder="010-1234-5678" value={c.phone} onChange={(e) => c.setPhone(e.target.value)} />
            {!c.verified && (
              <button className="btn small ghost" disabled={!c.phoneOk || c.sending || c.resendIn > 0} onClick={c.sendCode}>
                {c.resendIn > 0 ? `재전송 ${c.resendIn}초` : c.codeSent ? "재전송" : "인증번호 받기"}
              </button>
            )}
          </div>
        </label>
        {c.codeSent && !c.verified && (
          <div className="inline">
            <input
              className="input"
              inputMode="numeric"
              autoComplete="one-time-code"
              maxLength={6}
              placeholder="인증번호 6자리"
              aria-label="인증번호 6자리"
              value={c.code}
              onChange={(e) => c.setCode(e.target.value.replace(/\D/g, ""))}
            />
            <button className="btn small" disabled={c.code.length !== 6 || c.verifying} onClick={c.verify}>
              확인
            </button>
          </div>
        )}
        {c.verified && <p className="ok">인증 완료 · 가입 없이 결제할 수 있어요</p>}
      </section>

      <section className="box" aria-label="결제 수단">
        <h2>결제 수단</h2>
        <div className="method">
          <span aria-hidden>●</span>
          {provider === "mock" ? "테스트 결제 (개발 환경 · 실제 청구 없음)" : "카드·간편결제 (토스페이먼츠)"}
        </div>
      </section>

      <section className="box" aria-label="결제 금액">
        {draft.bookings.length > 0 && (
          <div className="sum">
            <span>숙소 (세금·수수료 포함)</span>
            <span>{won(c.totals.booking)}</span>
          </div>
        )}
        {draft.coupon && (
          <div className="sum">
            <span>쿠폰</span>
            <span>{won(c.totals.coupon)}</span>
          </div>
        )}
        <div className="sum total">
          <span>총 결제 금액</span>
          <span>{won(c.totals.total)}</span>
        </div>
      </section>

      <section className="box" aria-label="취소 규정 요약">
        <h2>취소 규정 요약</h2>
        <ul className="policy">
          {draft.bookings.map((b) => (
            <li key={b.quote.quoteId}>· 숙소: {policyLines(b.quote.cancelPolicy).join(", ")}</li>
          ))}
          {draft.coupon && <li>· 쿠폰: {COUPON_POLICY}</li>}
          {draft.coupon && draft.bookings.length > 0 && <li>· 예약과 쿠폰은 따로 취소할 수 있어요</li>}
        </ul>
      </section>

      <section className="box" aria-label="약관 동의">
        {c.termsError ? (
          <p className="err">약관을 불러오지 못했어요. 새로고침해 주세요</p>
        ) : (
          <>
            <label className="check all">
              <input type="checkbox" checked={c.allAgreed} disabled={c.termsLoading} onChange={c.toggleAll} />
              필수 약관 모두 동의
            </label>
            <div className="terms">
              {c.required.map((t) => (
                <label className="check small" key={t.id}>
                  <input type="checkbox" checked={c.agreed.has(t.id)} onChange={() => c.toggle(t.id)} />
                  <span>(필수) {termLabel(t.kind)}</span>
                  <a href={t.bodyUrl} target="_blank" rel="noreferrer">
                    보기
                  </a>
                </label>
              ))}
              {c.conditions.length > 0 && (
                <label className="check small">
                  <input type="checkbox" checked={c.agreed.has("conditions")} onChange={() => c.toggle("conditions")} />
                  <span>(필수) 이용 조건 확인: {c.conditions.join(" · ")}</span>
                </label>
              )}
            </div>
          </>
        )}
      </section>

      <footer className="buy stack">
        {(c.error || c.problem) && <p className="err" role="alert">{c.error ?? c.problem}</p>}
        {!c.error && !c.problem && !c.verified && <p className="muted small">휴대폰 인증을 마치면 결제할 수 있어요</p>}
        <button className="btn wide" disabled={!c.canPay || leaving} onClick={pay}>
          {c.paying || leaving ? "결제창 여는 중…" : `${won(c.totals.total)} 결제하기`}
        </button>
      </footer>
    </div>
  );
}
