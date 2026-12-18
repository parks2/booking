import { useEffect, useState } from "react";
import {
  errorMessage,
  EXPIRY_ROUND_LABELS,
  EXPIRY_STATUS_LABELS,
  useExpiryNoticeSettings,
  useRunExpiryNotice,
  useSaveExpiryNoticeSettings,
  type ExpiryNoticeSettings,
} from "@yeogi/api";
import { useCan } from "../Shell";

const ROUNDS: { key: keyof ExpiryNoticeSettings["rounds"]; label: string; template: string }[] = [
  { key: "d30", label: "30일 전", template: "M-04" },
  { key: "d7", label: "7일 전", template: "M-05" },
  { key: "d1", label: "1일 전", template: "M-06" },
];

/** 운영 기준 시각은 KST (BR-31 발송 창도 KST) */
const fmt = (iso: string) =>
  new Date(iso).toLocaleString("ko-KR", { dateStyle: "short", timeStyle: "short", timeZone: "Asia/Seoul" });

/**
 * 만료 통지 (BR-50): 매일 10:00 KST에 보내고 15:00에 실패분을 다시 보낸다.
 * 전체를 끄면 새 통지와 재발송을 만들지 않는다(이미 큐에 들어간 것은 나간다). 바꾸면 감사 로그에 남는다.
 */
export function ExpiryNoticePage() {
  const canEdit = useCan("ops");
  const q = useExpiryNoticeSettings();
  const save = useSaveExpiryNoticeSettings();
  const run = useRunExpiryNotice();
  const [form, setForm] = useState<ExpiryNoticeSettings | null>(null);

  useEffect(() => {
    if (q.data) setForm(q.data.settings);
  }, [q.data]);

  if (q.isPending || !form) return <p className="muted">불러오는 중…</p>;
  if (q.isError) return <p className="err">{errorMessage(q.error)}</p>;
  const o = q.data;
  const dirty = JSON.stringify(form) !== JSON.stringify(o.settings);
  const off = !form.enabled;
  const lockAll = !canEdit;

  const stats = new Map<string, Record<string, number>>();
  for (const s of o.stats) {
    const k = `${s.audience}:${s.seq}`;
    stats.set(k, { ...(stats.get(k) ?? {}), [s.status]: s.count });
  }

  return (
    <>
      <h1>
        만료 통지{" "}
        <span className={`badge ${o.settings.enabled ? "ok" : "warn"}`} role="status" aria-label="통지 상태">
          {o.settings.enabled ? "보내는 중" : "꺼짐"}
        </span>
      </h1>
      <p className="muted">
        쿠폰 만료 30·7·1일 전 오전 10시에 받는 분(쿠폰마다)과 선물한 구매자(주문마다 묶어서)에게 안내해요. 오후 3시에 실패분을 다시 보내고(최대 3번), 밤 9시~아침 8시에는 보내지 않아요.
        배치가 하루 밀려도 다음 실행에서 마지막 회차를 따라잡아요.
      </p>
      <div className="grid2">
        <form
          className="panel stack"
          aria-label="통지 설정"
          onSubmit={(e) => {
            e.preventDefault();
            save.mutate(form);
          }}
        >
          <h2>설정</h2>
          <label className={`choice ${form.enabled ? "on" : ""}`}>
            <input type="checkbox" checked={form.enabled} disabled={lockAll}
              onChange={(e) => setForm({ ...form, enabled: e.target.checked })} />
            만료 통지 보내기
          </label>
          <fieldset className="choices" disabled={lockAll || off}>
            <legend className="small muted">받는 사람</legend>
            <label className={`choice ${form.recipient && !off ? "on" : ""} ${off ? "off" : ""}`}>
              <input type="checkbox" checked={form.recipient} onChange={(e) => setForm({ ...form, recipient: e.target.checked })} />
              받는 분 <span className="small muted">쿠폰마다 · 쿠폰 링크(연장·환불 안내)</span>
            </label>
            <label className={`choice ${form.buyer && !off ? "on" : ""} ${off ? "off" : ""}`}>
              <input type="checkbox" checked={form.buyer} onChange={(e) => setForm({ ...form, buyer: e.target.checked })} />
              선물한 구매자 <span className="small muted">주문마다 묶어 미사용 장수 · 본인 구매는 받는 분 통지만</span>
            </label>
          </fieldset>
          <fieldset className="choices" disabled={lockAll || off}>
            <legend className="small muted">회차</legend>
            {ROUNDS.map((r) => (
              <label key={r.key} className={`choice ${form.rounds[r.key] && !off ? "on" : ""} ${off ? "off" : ""}`}>
                <input type="checkbox" checked={form.rounds[r.key]}
                  onChange={(e) => setForm({ ...form, rounds: { ...form.rounds, [r.key]: e.target.checked } })} />
                {r.label} <span className="small muted">{r.template}</span>
              </label>
            ))}
          </fieldset>
          {canEdit ? (
            <div className="row">
              <button className="btn primary" disabled={!dirty || save.isPending}>저장</button>
              {dirty && <button type="button" className="btn" onClick={() => setForm(o.settings)}>되돌리기</button>}
              {save.isSuccess && !dirty && <span className="ok-msg small" role="status">저장했어요</span>}
            </div>
          ) : (
            <p className="muted small" style={{ margin: 0 }}>운영 권한이 있어야 바꿀 수 있어요.</p>
          )}
          {save.isError && <p className="err" role="alert">{errorMessage(save.error)}</p>}
          {o.updatedBy && o.updatedAt && (
            <p className="muted small" style={{ margin: 0 }}>마지막 변경 {fmt(o.updatedAt)} · {o.updatedBy}</p>
          )}
        </form>

        <div className="stack">
          <section className="panel stack" aria-label="지금 실행">
            <h2>지금 실행</h2>
            <dl className="kv">
              <dt>지금 보낼 대상</dt>
              <dd aria-label="지금 보낼 대상">
                {o.settings.enabled ? `받는 분 ${o.dueNow.recipient}건 · 구매자 ${o.dueNow.buyer}건` : "꺼져 있어 보내지 않아요"}
              </dd>
              <dt>마지막 실행</dt>
              <dd>
                {o.lastRun ? (
                  <>
                    {fmt(o.lastRun.at)} · {o.lastRun.trigger === "admin" ? "수동" : "예약"}
                    <br />
                    <span className="small muted">
                      {o.lastRun.summary.enabled
                        ? `받는 분 ${o.lastRun.summary.recipientSent} · 구매자 ${o.lastRun.summary.buyerSent} · 중복 생략 ${o.lastRun.summary.skippedDuplicate} · 재발송 ${o.lastRun.summary.retried}`
                        : "꺼져 있어 보내지 않음"}
                    </span>
                  </>
                ) : (
                  <span className="muted">없음</span>
                )}
              </dd>
            </dl>
            {o.quietUntil && (
              <p className="muted small" style={{ margin: 0 }}>지금은 발송 시간이 아니라 {fmt(o.quietUntil)}부터 나가요.</p>
            )}
            {canEdit && (
              <div className="row">
                <button className="btn" disabled={run.isPending || dirty}
                  onClick={() => run.mutate()}>
                  지금 실행
                </button>
                {dirty && <span className="small muted">설정을 먼저 저장해 주세요</span>}
              </div>
            )}
            {run.data && (
              <p className="ok-msg small" role="status" aria-label="실행 결과">
                {run.data.enabled
                  ? `받는 분 ${run.data.recipientSent}건, 구매자 ${run.data.buyerSent}건을 보냈어요 (중복 생략 ${run.data.skippedDuplicate}, 재발송 ${run.data.retried})`
                  : "꺼져 있어 새로 보내지 않았어요"}
              </p>
            )}
            {run.isError && <p className="err" role="alert">{errorMessage(run.error)}</p>}
          </section>

          <section aria-label="최근 7일">
            <h2>최근 7일</h2>
            {stats.size === 0 ? (
              <p className="muted panel">보낸 통지가 없어요.</p>
            ) : (
              <table aria-label="최근 7일 통지">
                <thead>
                  <tr><th>대상</th><th>회차</th>{Object.values(EXPIRY_STATUS_LABELS).map((l) => <th key={l}>{l}</th>)}</tr>
                </thead>
                <tbody>
                  {[...stats.entries()].map(([k, v]) => {
                    const [aud, seq] = k.split(":");
                    return (
                      <tr key={k}>
                        <td>{aud === "buyer" ? "구매자" : "받는 분"}</td>
                        <td>{EXPIRY_ROUND_LABELS[Number(seq)]}</td>
                        {Object.keys(EXPIRY_STATUS_LABELS).map((s) => <td key={s} className="mono">{v[s] ?? 0}</td>)}
                      </tr>
                    );
                  })}
                </tbody>
              </table>
            )}
          </section>
        </div>
      </div>
    </>
  );
}
