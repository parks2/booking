import { useMemo, useState } from "react";
import { errorMessage, type CalendarChange, type CalendarDay, usePartnerMe, usePartnerRooms, useRoomCalendar, useUpdateRoomCalendar, won } from "@yeogi/api";

function monthOf(d: Date) {
  return d.toLocaleDateString("sv-SE", { timeZone: "Asia/Seoul" }).slice(0, 7);
}
function addMonth(m: string, n: number) {
  const [y = 2000, mo = 1] = m.split("-").map(Number);
  const d = new Date(Date.UTC(y, mo - 1 + n, 1));
  return `${d.getUTCFullYear()}-${String(d.getUTCMonth() + 1).padStart(2, "0")}`;
}

type Draft = Record<string, { allotment?: number; closed?: boolean }>;

/** 객실 재고: 날짜별 판매 객실 수·판매 중지(대표만 바꾸기). 요금은 운영팀이 정해요 */
export function RoomsPage() {
  const me = usePartnerMe();
  const owner = me.data?.role === "owner";
  const rooms = usePartnerRooms();
  const [roomId, setRoomId] = useState("");
  const room = roomId || rooms.data?.[0]?.id || "";
  const [month, setMonth] = useState(() => monthOf(new Date()));
  const cal = useRoomCalendar(room, month);
  const save = useUpdateRoomCalendar(room);
  const [draft, setDraft] = useState<Draft>({});
  const [bulk, setBulk] = useState("");

  const days = cal.data?.days ?? [];
  const today = cal.data?.today ?? "";
  const changes: CalendarChange[] = useMemo(
    () =>
      Object.entries(draft)
        .map(([date, v]) => ({ date, allotment: v.allotment ?? null, closed: v.closed ?? null }))
        .sort((a, b) => a.date.localeCompare(b.date)),
    [draft],
  );
  const value = (d: CalendarDay) => ({ allotment: draft[d.date]?.allotment ?? d.allotment, closed: draft[d.date]?.closed ?? d.closed });
  const edit = (d: CalendarDay, v: { allotment?: number; closed?: boolean }) => {
    save.reset();
    setDraft((x) => {
      const next = { ...x[d.date], ...v };
      if ((next.allotment ?? d.allotment) === d.allotment) delete next.allotment;
      if ((next.closed ?? d.closed) === d.closed) delete next.closed;
      const out = { ...x };
      if (Object.keys(next).length) out[d.date] = next;
      else delete out[d.date];
      return out;
    });
  };
  const switchTo = (fn: () => void) => { setDraft({}); save.reset(); fn(); };

  if (rooms.isPending) return <p className="muted">불러오는 중…</p>;
  if (rooms.isError) return <p className="err">{errorMessage(rooms.error)}</p>;
  if (rooms.data.length === 0) return <p className="panel muted">등록된 객실이 없어요. 운영팀에 문의해 주세요.</p>;
  return (
    <div className="stack">
      <h1 style={{ margin: 0 }}>객실 재고</h1>
      <div className="row" style={{ gap: 8, flexWrap: "wrap" }}>
        <select value={room} aria-label="객실" onChange={(e) => switchTo(() => setRoomId(e.target.value))}>
          {rooms.data.map((r) => <option key={r.id} value={r.id}>{r.name}{r.confirmMode === "approval" ? ` (승인형 ${r.approvalMinutes}분)` : ""}</option>)}
        </select>
        <div className="row" style={{ gap: 4 }}>
          <button className="btn small" aria-label="이전 달" onClick={() => switchTo(() => setMonth(addMonth(month, -1)))}>‹</button>
          <strong className="num">{month.replace("-", ". ")}</strong>
          <button className="btn small" aria-label="다음 달" onClick={() => switchTo(() => setMonth(addMonth(month, 1)))}>›</button>
        </div>
      </div>
      <p className="small muted">{owner ? "판매할 객실 수를 바꾸거나 판매를 멈출 수 있어요. 이미 팔린 수보다 적게 줄일 수는 없어요." : "재고는 대표 계정에서 바꿀 수 있어요."} 요금은 운영팀이 정해요.</p>
      {owner && days.some((d) => d.date >= today) && (
        <div className="row" style={{ gap: 8 }}>
          <input className="num" inputMode="numeric" value={bulk} onChange={(e) => setBulk(e.target.value.replace(/\D/g, "").slice(0, 3))} placeholder="객실 수" aria-label="남은 날짜 모두 객실 수" style={{ width: 90 }} />
          <button className="btn small" disabled={!bulk} onClick={() => days.filter((d) => d.date >= today).forEach((d) => edit(d, { allotment: Math.max(Number(bulk), d.sold) }))}>이 달 남은 날 모두</button>
        </div>
      )}
      {cal.isPending ? (
        <p className="muted">불러오는 중…</p>
      ) : cal.isError ? (
        <p className="err">{errorMessage(cal.error)}</p>
      ) : days.length === 0 ? (
        <p className="panel muted">이 달은 요금이 아직 없어요.</p>
      ) : (
        <ul className="lines cal" aria-label="날짜별 재고">
          {days.map((d) => {
            const v = value(d);
            const past = d.date < today;
            const dow = new Date(`${d.date}T00:00:00Z`).getUTCDay();
            return (
              <li key={d.date} className={`row between${draft[d.date] ? " changed" : ""}${past ? " past" : ""}`}>
                <span className="cal-date">
                  <strong className={dow === 0 ? "sun" : dow === 6 ? "sat" : ""}>{Number(d.date.slice(8))}일 ({"일월화수목금토"[dow]})</strong>
                  <span className="small muted">{won(d.price)} · {d.sold}실 판매</span>
                </span>
                {owner && !past ? (
                  <span className="row" style={{ gap: 8 }}>
                    <input
                      type="number"
                      min={d.sold}
                      max={999}
                      value={v.allotment}
                      aria-label={`${d.date} 객실 수`}
                      onChange={(e) => edit(d, { allotment: Math.max(0, Number(e.target.value) || 0) })}
                      style={{ width: 64 }}
                    />
                    <label className="row small" style={{ gap: 4 }}>
                      <input type="checkbox" checked={v.closed} onChange={(e) => edit(d, { closed: e.target.checked })} /> 판매 중지
                    </label>
                  </span>
                ) : (
                  <span className="small">{v.closed ? <span className="badge warn">판매 중지</span> : `${v.allotment}실 중 ${Math.max(0, v.allotment - d.sold)}실 남음`}</span>
                )}
              </li>
            );
          })}
        </ul>
      )}
      {owner && (changes.length > 0 || save.isSuccess || save.isError) && (
        <div className="savebar row between" role="region" aria-label="저장">
          {save.isError ? (
            <span className="err" role="alert">{errorMessage(save.error)}</span>
          ) : save.isSuccess && changes.length === 0 ? (
            <span className="ok-msg" role="status">저장했어요.</span>
          ) : (
            <span className="small">{changes.length}일 바뀜</span>
          )}
          <span className="row" style={{ gap: 8 }}>
            {changes.length > 0 && <button className="btn" onClick={() => { setDraft({}); save.reset(); }}>되돌리기</button>}
            {changes.length > 0 && (
              <button className="btn primary" disabled={save.isPending} onClick={() => save.mutate(changes, { onSuccess: () => setDraft({}) })}>
                {save.isPending ? "저장 중…" : "저장"}
              </button>
            )}
          </span>
        </div>
      )}
    </div>
  );
}
