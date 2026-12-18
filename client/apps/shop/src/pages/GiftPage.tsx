import { useState } from "react";
import { useNavigate, useParams } from "react-router-dom";
import { formatPhone, MAX_MESSAGE, MAX_RECIPIENTS, MESSAGE_CARDS, parsePhones, useProduct, won } from "@yeogi/api";
import { store } from "../checkout/store";
import { Bar } from "../components/Bar";
import { ErrorState, Loading } from "../components/States";

/** 선물하기 1/2 — 받는 사람·메시지 카드 (Recipients 목업) */
export function GiftPage() {
  const { productId = "" } = useParams();
  const nav = useNavigate();
  const product = useProduct(productId);
  const prev = store.draft();
  const resume = prev?.purpose === "gift" && prev.coupon?.productId === productId ? prev : null;

  const [phones, setPhones] = useState<string[]>(resume?.recipients ?? []);
  const [input, setInput] = useState("");
  const [bad, setBad] = useState<string[]>([]);
  const [card, setCard] = useState(resume?.messageCard?.templateCode ?? MESSAGE_CARDS[0].code);
  const [sender, setSender] = useState(resume?.messageCard?.senderName ?? store.buyer()?.name ?? "");
  const [message, setMessage] = useState(resume?.messageCard?.message ?? MESSAGE_CARDS[0].text);
  const recent = store.recentRecipients().filter((p) => !phones.includes(p));

  if (product.isPending) return <Loading />;
  if (product.isError) return <ErrorState onRetry={() => product.refetch()} />;
  const p = product.data;

  const add = (text: string) => {
    const { valid, invalid } = parsePhones(text);
    const merged = [...phones, ...valid.filter((v) => !phones.includes(v))];
    setPhones(merged.slice(0, MAX_RECIPIENTS));
    setBad(invalid);
    setInput(invalid.join(" "));
  };
  const pickCard = (code: string) => {
    const next = MESSAGE_CARDS.find((c) => c.code === code)!;
    // 템플릿 문구를 그대로 쓰고 있었다면 새 템플릿 문구로 바꾼다. 직접 쓴 글은 지키지 않는다
    if (!message.trim() || MESSAGE_CARDS.some((c) => c.text === message)) setMessage(next.text);
    setCard(code);
  };
  const over = phones.length >= MAX_RECIPIENTS;
  const total = p.salePrice * phones.length;
  const canNext = phones.length > 0 && sender.trim().length > 0 && sender.length <= 20 && message.length <= MAX_MESSAGE;

  const next = () => {
    store.saveDraft({
      purpose: "gift",
      coupon: { productId: p.id, name: p.name, brand: p.brand, unitPrice: p.salePrice, validDays: p.validDays, quantity: 1 },
      bookings: [],
      recipients: phones,
      messageCard: { templateCode: card, senderName: sender.trim(), message: message.trim() },
    });
    nav("/checkout");
  };

  return (
    <div className="screen flow">
      <Bar title="선물하기" step="1 / 2 단계" />
      <section className="hero-msg">
        <h1>누구에게 보낼까요?</h1>
        <p className="muted small">받는 분은 가입 없이 문자 링크로 바로 써요 · 최대 {MAX_RECIPIENTS}명</p>
      </section>
      <div className="box">
        <label className="field">
          휴대폰 번호 — 여러 개를 한 번에 붙여 넣어도 돼요
          <div className="inline">
            <input
              inputMode="tel"
              autoComplete="off"
              placeholder="010-1234-5678"
              value={input}
              disabled={over}
              onChange={(e) => setInput(e.target.value)}
              onPaste={(e) => {
                e.preventDefault();
                add(input + "\n" + e.clipboardData.getData("text"));
              }}
              onKeyDown={(e) => {
                if (e.key === "Enter") {
                  e.preventDefault();
                  add(input);
                }
              }}
            />
            <button className="btn small ghost" type="button" disabled={!input.trim() || over} onClick={() => add(input)}>
              추가
            </button>
          </div>
        </label>
        {bad.length > 0 && <p className="err">번호가 짧거나 형식이 달라요. 확인해 주세요: {bad.join(", ")}</p>}
        {over && <p className="err">받는 분은 {MAX_RECIPIENTS}명까지예요</p>}
        {phones.length > 0 && (
          <div className="chips flush" aria-label="받는 분">
            {phones.map((ph) => (
              <span key={ph} className="chip on">
                {formatPhone(ph)}
                <button className="x" aria-label={`${formatPhone(ph)} 빼기`} onClick={() => setPhones(phones.filter((x) => x !== ph))}>
                  ×
                </button>
              </span>
            ))}
          </div>
        )}
        {recent.length > 0 && (
          <>
            <p className="muted small">최근 보낸 사람</p>
            <div className="chips flush">
              {recent.slice(0, 5).map((ph) => (
                <button key={ph} className="chip" disabled={over} onClick={() => setPhones([...phones, ph])}>
                  + {formatPhone(ph)}
                </button>
              ))}
            </div>
          </>
        )}
      </div>

      <div className="box">
        <h2>메시지 카드</h2>
        <div className="chips flush" role="radiogroup" aria-label="카드 종류">
          {MESSAGE_CARDS.map((c) => (
            <button key={c.code} role="radio" aria-checked={card === c.code} className={card === c.code ? "chip on" : "chip"} onClick={() => pickCard(c.code)}>
              {c.label}
            </button>
          ))}
        </div>
        <label className="field">
          보내는 사람
          <input value={sender} maxLength={20} placeholder="받는 분이 알아볼 이름" onChange={(e) => setSender(e.target.value)} />
        </label>
        <label className="field">
          메시지 ({message.length}/{MAX_MESSAGE}자)
          <textarea value={message} maxLength={MAX_MESSAGE} onChange={(e) => setMessage(e.target.value)} />
        </label>
      </div>

      <footer className="buy stack">
        <div className="sumline">
          <span>
            {phones.length}명 × {won(p.salePrice)}
          </span>
          <strong>{won(total)}</strong>
        </div>
        <button className="btn wide" disabled={!canNext} onClick={next}>
          다음
        </button>
      </footer>
    </div>
  );
}
