import { useEffect, useState } from "react";
import {
  errorMessage,
  useContactAction,
  useNotifySettings,
  usePartnerContacts,
  usePartnerMe,
  useSaveNotifySettings,
  type EventSetting,
} from "@yeogi/api";

const LABEL: Record<string, string> = {
  booking_new_approval: "새 예약 승인 요청",
  booking_new_confirmed: "새 예약(바로 확정)",
  booking_cancelled: "예약 취소",
  checkin_tomorrow: "내일 체크인 요약 (매일 18시)",
  approval_due_soon: "승인 마감 10분 전",
  admin_notice: "운영팀 안내",
};

/** 알림 설정 (대표만): 안내 종류마다 팝업·문자, 팝업 미확인 문자 전환, 방해 금지, 알림 번호(인증, 최대 3개) */
export function NotifyPage() {
  const me = usePartnerMe();
  if (me.data && me.data.role !== "owner") return <p className="panel muted">알림 설정은 대표 계정에서 바꿔요.</p>;
  return (
    <div className="stack">
      <h1 style={{ margin: 0 }}>알림 설정</h1>
      <Contacts />
      <Channels />
    </div>
  );
}

function Channels() {
  const q = useNotifySettings();
  const save = useSaveNotifySettings();
  const [events, setEvents] = useState<EventSetting[]>([]);
  const [quiet, setQuiet] = useState({ on: false, from: "22:00", to: "08:00" });
  const [saved, setSaved] = useState(false);
  useEffect(() => {
    if (!q.data) return;
    setEvents(q.data.events);
    setQuiet(q.data.quietFrom ? { on: true, from: q.data.quietFrom, to: q.data.quietTo ?? "08:00" } : { on: false, from: "22:00", to: "08:00" });
  }, [q.data]);
  if (q.isPending) return <p className="muted">불러오는 중…</p>;
  if (q.isError) return <p className="err">{errorMessage(q.error)}</p>;
  const set = (i: number, patch: Partial<EventSetting>) => {
    setSaved(false);
    setEvents((list) =>
      list.map((e, j) => {
        if (j !== i) return e;
        const n = { ...e, ...patch };
        // 문자 전환은 팝업만 켰을 때만
        if (!n.popup || n.sms) n.escalateAfterMin = null;
        return n;
      }),
    );
  };
  return (
    <form
      className="panel stack"
      aria-label="안내 채널"
      onSubmit={(e) => {
        e.preventDefault();
        save.mutate(
          { events, quietFrom: quiet.on ? quiet.from : null, quietTo: quiet.on ? quiet.to : null, contactCount: 0 },
          { onSuccess: () => setSaved(true) },
        );
      }}
    >
      <h2 style={{ margin: 0, fontSize: 17 }}>안내 받는 방법</h2>
      {q.data.contactCount === 0 && <p className="notice small">확인된 알림 번호가 없어 문자는 나가지 않고 팝업으로만 받아요.</p>}
      <table className="table">
        <thead>
          <tr>
            <th>안내</th>
            <th>팝업</th>
            <th>문자</th>
            <th>팝업 미확인 시 문자</th>
          </tr>
        </thead>
        <tbody>
          {events.map((e, i) => (
            <tr key={e.event}>
              <td>
                {LABEL[e.event] ?? e.event}
                {e.smsForced && <div className="small muted">놓치면 예약이 자동 취소돼 문자도 항상 보내요</div>}
              </td>
              <td>
                <input type="checkbox" aria-label={`${LABEL[e.event]} 팝업`} checked={e.popup} onChange={(x) => set(i, { popup: x.target.checked })} />
              </td>
              <td>
                <input
                  type="checkbox"
                  aria-label={`${LABEL[e.event]} 문자`}
                  checked={e.sms || e.smsForced}
                  disabled={e.smsForced}
                  onChange={(x) => set(i, { sms: x.target.checked })}
                />
              </td>
              <td>
                {e.popup && !(e.sms || e.smsForced) ? (
                  <select
                    aria-label={`${LABEL[e.event]} 문자 전환`}
                    value={e.escalateAfterMin ?? ""}
                    onChange={(x) => set(i, { escalateAfterMin: x.target.value ? Number(x.target.value) : null })}
                  >
                    <option value="">안 함</option>
                    {[3, 5, 10, 30, 60].map((m) => (
                      <option key={m} value={m}>
                        {m}분 뒤
                      </option>
                    ))}
                  </select>
                ) : (
                  <span className="small muted">—</span>
                )}
              </td>
            </tr>
          ))}
        </tbody>
      </table>
      <fieldset className="stack" style={{ border: 0, padding: 0, gap: 6 }}>
        <label className="row" style={{ gap: 6 }}>
          <input type="checkbox" checked={quiet.on} onChange={(x) => { setSaved(false); setQuiet({ ...quiet, on: x.target.checked }); }} />
          문자 방해 금지 시간
        </label>
        {quiet.on && (
          <span className="row" style={{ gap: 6 }}>
            <input type="time" aria-label="방해 금지 시작" value={quiet.from} onChange={(x) => { setSaved(false); setQuiet({ ...quiet, from: x.target.value }); }} required />
            ~
            <input type="time" aria-label="방해 금지 끝" value={quiet.to} onChange={(x) => { setSaved(false); setQuiet({ ...quiet, to: x.target.value }); }} required />
          </span>
        )}
        <span className="small muted">이 시간에 생긴 문자는 끝나는 시각에 보내요. 승인 요청·승인 마감 문자는 바로 보내요.</span>
      </fieldset>
      {save.isError && <p className="err" role="alert">{errorMessage(save.error)}</p>}
      {saved && <p className="ok-msg" role="status">저장했어요.</p>}
      <button className="btn primary" disabled={save.isPending}>저장</button>
    </form>
  );
}

function Contacts() {
  const list = usePartnerContacts();
  const act = useContactAction();
  const [form, setForm] = useState({ name: "", phone: "" });
  const [pending, setPending] = useState<{ id: string; phoneMasked: string } | null>(null);
  const [code, setCode] = useState("");
  const verified = list.data?.filter((c) => c.verified).length ?? 0;
  const startFor = (name: string, phone: string) =>
    act.mutate(
      { action: "start", name, phone },
      { onSuccess: (r) => { if (r.id) setPending({ id: r.id, phoneMasked: r.phoneMasked ?? "" }); setCode(""); } },
    );
  return (
    <section className="panel stack" aria-label="알림 번호">
      <h2 style={{ margin: 0, fontSize: 17 }}>알림 받을 번호 <span className="small muted">{verified}/3</span></h2>
      <p className="small muted">등록할 때 그 번호로 인증번호를 보내 확인해요. 확인된 번호로만 안내 문자가 나가요.</p>
      {list.isPending ? (
        <p className="muted">불러오는 중…</p>
      ) : list.isError ? (
        <p className="err">{errorMessage(list.error)}</p>
      ) : list.data.length === 0 ? (
        <p className="muted small">등록된 번호가 없어요.</p>
      ) : (
        <ul className="cards" aria-label="번호 목록">
          {list.data.map((c) => (
            <li key={c.id} className="row between" style={{ gap: 8 }}>
              <span>
                <strong>{c.name}</strong> <span className="num">{c.phoneMasked}</span>{" "}
                <span className={`badge${c.verified ? " ok" : " warn"}`}>{c.verified ? "확인됨" : "확인 전"}</span>
              </span>
              <span className="row" style={{ gap: 6 }}>
                {!c.verified && (
                  <button className="btn small" disabled={act.isPending} onClick={() => setPending({ id: c.id, phoneMasked: c.phoneMasked })}>
                    인증번호 입력
                  </button>
                )}
                <button
                  className="btn small danger"
                  disabled={act.isPending}
                  onClick={() => window.confirm(`${c.name} ${c.phoneMasked} 번호를 지울까요?`) && act.mutate({ action: "remove", id: c.id })}
                >
                  지우기
                </button>
              </span>
            </li>
          ))}
        </ul>
      )}
      {act.isError && <p className="err" role="alert">{errorMessage(act.error)}</p>}
      {pending ? (
        <form
          className="stack"
          aria-label="인증번호 확인"
          onSubmit={(e) => {
            e.preventDefault();
            act.mutate({ action: "verify", id: pending.id, code }, { onSuccess: () => { setPending(null); setForm({ name: "", phone: "" }); } });
          }}
        >
          <label className="field">
            {pending.phoneMasked}로 보낸 인증번호 6자리
            <input value={code} inputMode="numeric" autoComplete="one-time-code" maxLength={6} onChange={(e) => setCode(e.target.value.replace(/\D/g, ""))} required />
          </label>
          <span className="row" style={{ gap: 8 }}>
            <button className="btn primary" disabled={act.isPending || code.length !== 6}>확인</button>
            {form.phone && (
              <button type="button" className="btn small" disabled={act.isPending} onClick={() => startFor(form.name, form.phone)}>
                다시 받기
              </button>
            )}
            <button type="button" className="btn small" onClick={() => setPending(null)}>닫기</button>
          </span>
        </form>
      ) : verified < 3 ? (
        <form
          className="stack"
          aria-label="번호 추가"
          onSubmit={(e) => {
            e.preventDefault();
            startFor(form.name, form.phone);
          }}
        >
          <label className="field">이름·역할 (예: 대표, 프런트)<input value={form.name} maxLength={30} onChange={(e) => setForm({ ...form, name: e.target.value })} required /></label>
          <label className="field">휴대폰 번호<input value={form.phone} inputMode="tel" placeholder="010-0000-0000" onChange={(e) => setForm({ ...form, phone: e.target.value })} required /></label>
          <button className="btn" disabled={act.isPending}>인증번호 받기</button>
        </form>
      ) : (
        <p className="small muted">번호는 3개까지예요. 바꾸려면 하나를 먼저 지워 주세요.</p>
      )}
    </section>
  );
}
