import { useCallback, useEffect, useState, type FormEvent } from "react";
import { Link } from "react-router-dom";
import { errorMessage, useCouponLookup, usePinStatus, useRedeem, won, type CouponCheck, type Redeemed } from "@yeogi/api";
import { canScan, Scanner } from "./Scanner";
import { PinForm } from "./PinPad";

const STATUS: Record<string, string> = {
  active: "사용 가능",
  used: "사용 완료",
  expired: "기간 만료",
  refund_pending: "환불 진행 중",
  cancelled: "취소됨",
  refunded: "환불됨",
};

/**
 * 쿠폰 확인 (BR-45): 쿠폰 QR·바코드 스캔(지원 기기) 또는 번호 입력 → 조회 → 직원 PIN → 사용 완료.
 * 완료 화면은 서버 시각에 맞춘 초 단위 시계와 움직이는 표시로 캡처 화면과 구분해요.
 */
export function CouponCheckPage() {
  const [code, setCode] = useState("");
  const [scan, setScan] = useState(false);
  const lookup = useCouponLookup();
  const redeem = useRedeem();
  const pin = usePinStatus();
  const [done, setDone] = useState<Redeemed | null>(null);
  const reset = () => {
    setCode("");
    setDone(null);
    lookup.reset();
    redeem.reset();
  };
  const find = useCallback(
    (c: string) => {
      setDone(null);
      redeem.reset();
      lookup.mutate(c);
    },
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [],
  );
  function submit(e: FormEvent) {
    e.preventDefault();
    find(code);
  }
  const onScan = useCallback(
    (c: string) => {
      setScan(false);
      setCode(c);
      find(c);
    },
    [find],
  );

  if (done) return <Done r={done} onNext={reset} />;
  const c = lookup.data;
  return (
    <div className="stack">
      <h1 style={{ margin: 0 }}>쿠폰 확인</h1>
      {pin.data && !pin.data.pinSet && (
        <p className="notice small" role="note">사용 처리하려면 먼저 <Link to="/pin">직원 PIN</Link>을 정해 주세요.</p>
      )}
      {pin.data?.changeRecommended && (
        <p className="notice small" role="note">직원 PIN을 정한 지 90일이 지났어요. <Link to="/pin">바꿔 주세요</Link>.</p>
      )}
      <form className="panel stack" onSubmit={submit} aria-label="쿠폰번호 조회">
        <label className="field">
          쿠폰번호 12자리
          <input inputMode="numeric" autoComplete="off" value={code} onChange={(e) => setCode(e.target.value)} placeholder="0000-0000-0000" aria-label="쿠폰번호" />
        </label>
        <div className="row">
          <button className="btn primary" disabled={lookup.isPending || code.replace(/\D/g, "").length < 12}>{lookup.isPending ? "찾는 중…" : "조회"}</button>
          {canScan() && !scan && <button type="button" className="btn" onClick={() => setScan(true)}>카메라로 스캔</button>}
        </div>
        {scan && <Scanner onCode={onScan} onClose={() => setScan(false)} />}
      </form>
      {lookup.isError && <p className="err" role="alert">{errorMessage(lookup.error)}</p>}
      {c && <Result c={c} redeem={redeem} onDone={setDone} pinSet={!!pin.data?.pinSet} />}
    </div>
  );
}

function Result({ c, redeem, onDone, pinSet }: { c: CouponCheck; redeem: ReturnType<typeof useRedeem>; onDone: (r: Redeemed) => void; pinSet: boolean }) {
  const locked = c.pinLockedUntil ? new Date(c.pinLockedUntil) : null;
  return (
    <section className="panel stack" aria-label="조회 결과">
      <div className="row between">
        <strong>{c.productName}</strong>
        <span className={`badge${c.canRedeem ? " ok" : " warn"}`}>{STATUS[c.status] ?? c.status}</span>
      </div>
      <dl className="kv">
        <dt>쿠폰</dt><dd className="num">…{c.codeLast4}</dd>
        <dt>금액</dt><dd className="num">{won(c.amount)}</dd>
        <dt>유효기간</dt><dd>{c.validUntil}까지</dd>
        {c.usedAt && (<><dt>사용</dt><dd>{new Date(c.usedAt).toLocaleString("ko-KR", { timeZone: "Asia/Seoul" })} · {c.usedByName}</dd></>)}
      </dl>
      {!c.canRedeem && <p className="err">{c.blockedReason}</p>}
      {c.canCancel && <p className="small muted">오늘 이 매장에서 사용 처리한 쿠폰이에요. 잘못 처리했다면 <Link to="/redemptions">사용 내역</Link>에서 취소할 수 있어요.</p>}
      {c.canRedeem && locked && <p className="err">PIN을 여러 번 틀려 {locked.toLocaleTimeString("ko-KR", { timeZone: "Asia/Seoul", hour: "2-digit", minute: "2-digit" })}까지 잠겼어요.</p>}
      {c.canRedeem && !locked && pinSet && (
        <PinForm
          label="직원 PIN 6자리"
          busy={redeem.isPending}
          submitText="사용 처리"
          onSubmit={(pin) => redeem.mutate({ id: c.couponId, pin }, { onSuccess: onDone })}
        />
      )}
      {redeem.isError && <p className="err" role="alert">{errorMessage(redeem.error)}</p>}
    </section>
  );
}

/** 사용 완료: 서버 시각 기준으로 흐르는 시계 + 움직이는 띠 (캡처한 화면이면 멈춰 있어요) */
function Done({ r, onNext }: { r: Redeemed; onNext: () => void }) {
  const skew = new Date(r.serverTime).getTime() - Date.now();
  const [now, setNow] = useState(() => new Date(Date.now() + skew));
  useEffect(() => {
    const t = setInterval(() => setNow(new Date(Date.now() + skew)), 1000);
    return () => clearInterval(t);
  }, [skew]);
  return (
    <section className="done stack" aria-label="사용 완료" role="status">
      <div className="pulse" aria-hidden="true" />
      <h1 style={{ margin: 0 }}>사용 완료</h1>
      <p className="clock num" aria-label="지금 시각">{now.toLocaleTimeString("en-GB", { timeZone: "Asia/Seoul", hour12: false })}</p>
      <strong>{r.productName}</strong>
      <p className="small">{won(r.amount)} · {new Date(r.usedAt).toLocaleString("ko-KR", { timeZone: "Asia/Seoul" })} · {r.usedByName}</p>
      <div className="marquee" aria-hidden="true"><span>여기선물 사용 완료 · 여기선물 사용 완료 · 여기선물 사용 완료 ·</span></div>
      <button className="btn primary big-btn" onClick={onNext}>다음 쿠폰 확인</button>
    </section>
  );
}
