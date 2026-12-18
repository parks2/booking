import { useState } from "react";
import { useNavigate } from "react-router-dom";
import {
  errorMessage,
  kstDateAfter,
  kstText,
  MAX_BOOKINGS,
  nights,
  policyLines,
  useQuote,
  useStays,
  won,
  type CheckoutDraft,
  type OfferView,
  type QuoteView,
  type StayQuery,
} from "@yeogi/api";
import { store } from "../checkout/store";
import { ErrorState, Loading } from "../components/States";

const REGIONS = [
  { code: "", label: "전체" },
  { code: "gangwon", label: "강원" },
  { code: "jeju", label: "제주" },
  { code: "seoul", label: "서울" },
];

/** 담긴 주문서에 예약을 더한다. 선물 주문서에는 예약을 넣을 수 없어 새로 시작한다 */
function withBooking(quote: QuoteView): CheckoutDraft {
  const d = store.draft();
  const base: CheckoutDraft = d && d.purpose === "self" ? d : { purpose: "self", bookings: [], recipients: [] };
  return { ...base, bookings: [...base.bookings.filter((b) => b.quote.quoteId !== quote.quoteId), { quote }].slice(-MAX_BOOKINGS) };
}

/** 예약 탭 — 숙소 검색 → 견적 → 주문서 (07-booking.md). 렌터카·항공은 다음 스프린트 */
export function StaysPage() {
  const nav = useNavigate();
  const [form, setForm] = useState<StayQuery>({ region: "", checkIn: kstDateAfter(7), checkOut: kstDateAfter(8), adults: 2 });
  const [query, setQuery] = useState<StayQuery | null>(null);
  const stays = useStays(query && { ...query, region: query.region || undefined });
  const quote = useQuote();
  const [changed, setChanged] = useState<{ quote: QuoteView; seen: number } | null>(null);
  const [error, setError] = useState<string | null>(null);
  const n = nights(form.checkIn, form.checkOut);
  const valid = n >= 1 && n <= 30 && form.checkIn >= kstDateAfter(0);

  const pick = async (o: OfferView) => {
    if (!query) return;
    setError(null);
    try {
      const q = await quote.mutateAsync({ offerId: o.offerId, checkIn: query.checkIn, checkOut: query.checkOut, adults: query.adults, expectedAmount: o.amount });
      if (q.changed) return setChanged({ quote: q, seen: o.amount });
      store.saveDraft(withBooking(q));
      nav("/checkout");
    } catch (e) {
      setError(errorMessage(e));
    }
  };

  if (changed) {
    return <PriceChange {...changed} onAccept={() => (store.saveDraft(withBooking(changed.quote)), nav("/checkout"))} onBack={() => setChanged(null)} />;
  }

  return (
    <>
      <header className="top">
        <h1 className="logo">예약</h1>
      </header>
      <form
        className="box"
        onSubmit={(e) => {
          e.preventDefault();
          if (valid) setQuery({ ...form });
        }}
      >
        <div className="chips flush" role="radiogroup" aria-label="지역">
          {REGIONS.map((r) => (
            <button type="button" key={r.code} role="radio" aria-checked={form.region === r.code} className={form.region === r.code ? "chip on" : "chip"} onClick={() => setForm({ ...form, region: r.code })}>
              {r.label}
            </button>
          ))}
        </div>
        <div className="dates">
          <label className="field">
            체크인
            <input type="date" value={form.checkIn} min={kstDateAfter(0)} onChange={(e) => setForm({ ...form, checkIn: e.target.value })} />
          </label>
          <label className="field">
            체크아웃
            <input type="date" value={form.checkOut} min={form.checkIn} onChange={(e) => setForm({ ...form, checkOut: e.target.value })} />
          </label>
          <label className="field">
            성인
            <input type="number" min={1} max={8} value={form.adults} onChange={(e) => setForm({ ...form, adults: Math.max(1, Number(e.target.value)) })} />
          </label>
        </div>
        {!valid && <p className="err">날짜를 확인해 주세요 (1~30박, 오늘 이후)</p>}
        <button className="btn wide" disabled={!valid}>
          {valid ? `${n}박 숙소 찾기` : "숙소 찾기"}
        </button>
      </form>

      {error && <p className="err pad" role="alert">{error}</p>}
      {query && stays.isPending && <Loading />}
      {stays.isError && <ErrorState onRetry={() => stays.refetch()} />}
      {stays.data && stays.data.stays.length === 0 && <div className="state">조건에 맞는 숙소가 없어요. 날짜나 지역을 바꿔 보세요.</div>}
      {stays.data?.stays.map((s) => (
        <section className="box" key={`${s.supplier}:${s.name}`}>
          <h2>
            {s.name}
            <span className="muted">{won(s.minAmount)}~</span>
          </h2>
          {s.freeCancelUntil && <span className="badge done">{kstText(s.freeCancelUntil)} 전까지 무료 취소</span>}
          {s.offers.map((o) => (
            <div className="offer" key={o.offerId}>
              <div>
                <strong>{o.optionName}</strong>
                <p className="muted small">
                  {n}박 총액 · 세금·수수료 포함{o.freeCancelUntil ? "" : " · 환불 불가"}
                </p>
              </div>
              <span className="price">{won(o.amount)}</span>
              <button className="btn small" disabled={quote.isPending} onClick={() => pick(o)}>
                선택
              </button>
            </div>
          ))}
        </section>
      ))}
    </>
  );
}

/** 견적 금액이 검색 때와 다를 때 다시 동의받는다 (PriceChange 목업, BR-82) */
function PriceChange({ quote, seen, onAccept, onBack }: { quote: QuoteView; seen: number; onAccept: () => void; onBack: () => void }) {
  const d = store.draft();
  const couponTotal = d?.purpose === "self" && d.coupon ? d.coupon.unitPrice * d.coupon.quantity : 0;
  const others = d?.purpose === "self" ? d.bookings.reduce((s, b) => s + b.quote.amount, 0) : 0;
  const diff = quote.amount - seen;
  return (
    <div>
      <section className="hero-msg">
        <span className="badge warn">가격 변경</span>
        <h1>숙소 가격이 바뀌었어요</h1>
        <p className="muted small">숙소에서 방금 요금을 바꿨어요. 아직 결제되지 않았어요.</p>
      </section>
      <div className="box">
        <strong>
          {quote.itemName} · {quote.optionName}
        </strong>
        <div className="compare">
          <div>
            <span className="muted small">처음 본 가격</span>
            <s>{won(seen)}</s>
          </div>
          <div className="now">
            <span className="muted small">지금 가격</span>
            <strong>{won(quote.amount)}</strong>
            <span className="small">
              {diff > 0 ? "+" : "−"}
              {won(Math.abs(diff))}
            </span>
          </div>
        </div>
        <div className="sum total">
          <span>새 총 결제 금액{couponTotal ? " (쿠폰 포함)" : ""}</span>
          <span>{won(quote.amount + couponTotal + others)}</span>
        </div>
        <p className="muted small">취소 규정은 그대로예요 · {policyLines(quote.cancelPolicy).join(", ")}</p>
      </div>
      {/* 탭 막대 위에 있는 화면이라 고정 하단 대신 본문 안에 둔다 */}
      <div className="box">
        <button className="btn wide" onClick={onAccept}>
          {won(quote.amount)}으로 예약 담기
        </button>
        <button className="btn ghost wide" onClick={onBack}>
          같은 조건의 다른 숙소 보기
        </button>
        {couponTotal > 0 && <p className="muted small">쿠폰만 따로 결제할 수도 있어요 — 주문서에서 예약을 빼면 돼요</p>}
      </div>
    </div>
  );
}
