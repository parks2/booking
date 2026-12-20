import { useState, type FormEvent } from "react";
import { ApiError, errorMessage, usePartnerNotices, useSendPartnerNotice } from "@yeogi/api";
import { fmtKst } from "./BulkRefund";
import { Pager } from "../Pager";

const EVENT_LABEL: Record<string, string> = {
  booking_new_approval: "승인 요청",
  booking_new_confirmed: "새 예약",
  booking_cancelled: "예약 취소",
  checkin_tomorrow: "내일 체크인",
  approval_due_soon: "승인 마감 임박",
  admin_notice: "운영팀 안내",
};

/**
 * 가맹점 안내 (BR-114): 운영자가 가맹점 어드민 팝업·알림 번호 문자로 직접 안내한다. 제목은 "운영팀 안내"로 고정, 내용 200자.
 * 같은 예약에 10분 안에 같은 안내를 다시 보내면 한 번 더 확인한다. 아래 기록에는 시스템 안내(새 예약·취소 등)도 함께 보인다.
 */
export function PartnerNoticePanel({ merchantId, canSend }: { merchantId: string; canSend: boolean }) {
  const [page, setPage] = useState(1);
  const q = usePartnerNotices(merchantId, page);
  const send = useSendPartnerNotice(merchantId);
  const [form, setForm] = useState({ bookingNo: "", memo: "", popup: true, sms: false });
  const [dup, setDup] = useState(false);
  const [sent, setSent] = useState<string | null>(null);

  function submit(e: FormEvent, force = false) {
    e.preventDefault();
    setSent(null);
    send.mutate(
      { bookingNo: form.bookingNo.trim() || null, memo: form.memo, popup: form.popup, sms: form.sms, force },
      {
        onSuccess: (r) => {
          setDup(false);
          setSent(
            [r.viaPopup && "팝업", r.viaSms && `문자 ${r.smsCount}건`].filter(Boolean).join(" · ") +
              (form.sms && !r.viaSms ? " (확인된 알림 번호가 없어 문자 대신 팝업으로)" : ""),
          );
          setForm({ ...form, memo: "" });
        },
        onError: (err) => setDup(err instanceof ApiError && err.problem.code === "DUPLICATE_NOTICE"),
      },
    );
  }

  return (
    <section className="panel stack" aria-label="가맹점 안내">
      <h2 style={{ margin: 0 }}>가맹점 안내</h2>
      {canSend && (
        <form className="stack" onSubmit={(e) => submit(e)} aria-label="안내 보내기">
          <label className="field">
            예약번호 (선택)
            <input value={form.bookingNo} placeholder="B…" onChange={(e) => { setDup(false); setForm({ ...form, bookingNo: e.target.value }); }} />
          </label>
          <label className="field">
            안내 내용 <span className="small muted">{form.memo.trim().length}/200 · 제목은 "운영팀 안내"</span>
            <textarea rows={3} maxLength={200} value={form.memo} onChange={(e) => { setDup(false); setForm({ ...form, memo: e.target.value }); }} required />
          </label>
          <span className="row">
            <label className="row"><input type="checkbox" checked={form.popup} onChange={(e) => setForm({ ...form, popup: e.target.checked })} /> 팝업</label>
            <label className="row"><input type="checkbox" checked={form.sms} onChange={(e) => setForm({ ...form, sms: e.target.checked })} /> 문자(알림 번호)</label>
          </span>
          {dup ? (
            <div className="notice stack" role="alert" style={{ gap: 6 }}>
              <span>10분 안에 같은 안내를 이미 보냈어요. 그래도 한 번 더 보낼까요?</span>
              <span className="row">
                <button type="button" className="btn small primary" disabled={send.isPending} onClick={(e) => submit(e, true)}>한 번 더 보내기</button>
                <button type="button" className="btn small" onClick={() => setDup(false)}>취소</button>
              </span>
            </div>
          ) : (
            send.isError && <p className="err" role="alert">{errorMessage(send.error)}</p>
          )}
          {sent && <p className="small" role="status">보냈어요: {sent}</p>}
          <button className="btn" disabled={send.isPending || (!form.popup && !form.sms)}>안내 보내기</button>
        </form>
      )}
      {q.isPending ? (
        <p className="muted">불러오는 중…</p>
      ) : q.isError ? (
        <p className="err">{errorMessage(q.error)}</p>
      ) : q.data.items.length === 0 ? (
        <p className="small muted">보낸 안내가 없어요.</p>
      ) : (
        <>
          <table aria-label="안내 기록">
            <thead><tr><th>시각</th><th>안내</th><th>방법</th><th>확인</th></tr></thead>
            <tbody>
              {q.data.items.map((n) => (
                <tr key={n.id}>
                  <td className="small">{fmtKst(n.createdAt)}</td>
                  <td>
                    <span className="badge">{EVENT_LABEL[n.event] ?? n.event}</span> {n.title !== EVENT_LABEL[n.event] && n.title}
                    {n.bookingNo && <span className="small mono"> {n.bookingNo}</span>}
                    <div className="small muted">{n.body}</div>
                    {n.sentByEmail && <div className="small muted">보낸 사람 {n.sentByEmail}</div>}
                  </td>
                  <td className="small">
                    {[n.viaPopup && "팝업", n.smsCount > 0 && `문자 ${n.smsCount}`].filter(Boolean).join(" · ")}
                    {n.escalatedAt && <div className="muted">미확인 → 문자 전환</div>}
                  </td>
                  <td className="small">
                    {n.ackedAt ? <>{fmtKst(n.ackedAt)}<div className="muted">{n.ackedByName}</div></> : n.viaPopup ? <span className="badge warn">미확인</span> : <span className="muted">—</span>}
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
          <Pager data={q.data} onPage={setPage} />
        </>
      )}
    </section>
  );
}
