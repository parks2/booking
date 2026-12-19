import { useState } from "react";
import { errorMessage, useRedeemCancel, useRedemptions, won } from "@yeogi/api";
import { PinForm } from "./PinPad";

const todayKst = () => new Date(Date.now() + 9 * 3600_000).toISOString().slice(0, 10);

/** 사용 내역 (하루 단위). 오늘 사용 처리한 쿠폰은 직원 PIN으로 취소할 수 있어요 (BR-46) */
export function RedemptionsPage() {
  const [date, setDate] = useState(todayKst());
  const q = useRedemptions(date);
  const cancel = useRedeemCancel();
  const [target, setTarget] = useState<string | null>(null);
  return (
    <div className="stack">
      <div className="row between">
        <h1 style={{ margin: 0 }}>사용 내역</h1>
        <input type="date" value={date} max={todayKst()} onChange={(e) => { setDate(e.target.value || todayKst()); setTarget(null); cancel.reset(); }} aria-label="날짜" />
      </div>
      {q.isPending ? (
        <p className="muted">불러오는 중…</p>
      ) : q.isError ? (
        <p className="err">{errorMessage(q.error)}</p>
      ) : (
        <>
          <p className="small muted">{q.data.date} · {q.data.count}건 · {won(q.data.amount)}</p>
          {cancel.isSuccess && <p className="ok-msg" role="status">사용을 취소했어요. 쿠폰을 다시 쓸 수 있어요.</p>}
          {q.data.items.length === 0 ? (
            <p className="panel muted">이날 사용 처리한 쿠폰이 없어요.</p>
          ) : (
            <ul className="lines" aria-label="사용 내역 목록">
              {q.data.items.map((it) => (
                <li key={it.couponId} className="stack" style={{ gap: 8 }}>
                  <div className="row between">
                    <div className="line-main">
                      <span>{it.productName}</span>
                      <span className="small muted">
                        {new Date(it.usedAt).toLocaleTimeString("ko-KR", { timeZone: "Asia/Seoul", hour: "2-digit", minute: "2-digit" })} · {it.usedByName ?? "—"}
                      </span>
                    </div>
                    <div className="line-amt">
                      <strong className="num">{won(it.amount)}</strong>
                      {it.canCancel && target !== it.couponId && (
                        <button className="btn small" onClick={() => { cancel.reset(); setTarget(it.couponId); }}>사용 취소</button>
                      )}
                    </div>
                  </div>
                  {target === it.couponId && (
                    <div className="panel-inner stack">
                      <p className="small">이 쿠폰의 사용을 취소할까요? 손님이 실제로 쓰지 않은 경우에만 취소해 주세요.</p>
                      <PinForm label="직원 PIN 6자리" busy={cancel.isPending} submitText="사용 취소" onSubmit={(pin) => cancel.mutate({ id: it.couponId, pin }, { onSuccess: () => setTarget(null) })} />
                      {cancel.isError && <p className="err" role="alert">{errorMessage(cancel.error)}</p>}
                      <button className="btn small" onClick={() => setTarget(null)}>닫기</button>
                    </div>
                  )}
                </li>
              ))}
            </ul>
          )}
        </>
      )}
    </div>
  );
}
