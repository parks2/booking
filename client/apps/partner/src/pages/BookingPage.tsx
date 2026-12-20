import { useState } from "react";
import { Link, useParams } from "react-router-dom";
import {
  errorMessage,
  PARTNER_BOOKING_STATUS,
  REJECT_REASONS,
  usePartnerBooking,
  usePartnerBookingAction,
  useRevealGuestPhone,
  won,
} from "@yeogi/api";
import { fmtDate, fmtTime, historyText, untilText } from "./bookingText";

/** 예약 상세: 승인·거절(대표), 체크인·노쇼 신고(직원도), 연락처 원문(체크인 3일 전 ~ 체크아웃 다음 날) */
export function BookingPage() {
  const { no = "" } = useParams();
  const q = usePartnerBooking(no);
  const act = usePartnerBookingAction(no);
  const reveal = useRevealGuestPhone(no);
  const [rejecting, setRejecting] = useState(false);
  const [reason, setReason] = useState("full");
  const [memo, setMemo] = useState("");
  const [confirmNoShow, setConfirmNoShow] = useState(false);

  if (q.isPending) return <p className="muted">불러오는 중…</p>;
  if (q.isError) return <p className="err">{errorMessage(q.error)}</p>;
  const b = q.data;
  return (
    <div className="stack">
      <Link to="/bookings" className="small">← 예약 목록</Link>
      <div className="row between">
        <h1 style={{ margin: 0 }}>{fmtDate(b.checkIn)} ~ {fmtDate(b.checkOut)}</h1>
        <span className={`badge${b.status === "awaiting_approval" ? " warn" : b.status === "confirmed" ? " ok" : ""}`}>{PARTNER_BOOKING_STATUS[b.status] ?? b.status}</span>
      </div>
      {b.status === "awaiting_approval" && b.approvalDueAt && (
        <p className="notice" role="status">
          <strong>{untilText(b.approvalDueAt)}</strong> — 마감({fmtTime(b.approvalDueAt)})까지 응답하지 않으면 자동으로 취소되고 고객에게 전액 환불돼요.
        </p>
      )}
      <section className="panel stack" aria-label="예약 정보">
        <dl className="kv">
          <dt>예약번호</dt><dd className="num">{b.bookingNo}</dd>
          <dt>객실</dt><dd>{b.roomName}</dd>
          <dt>일정</dt><dd>{b.nights}박 · {b.guests}명</dd>
          <dt>금액</dt><dd className="num">{won(b.amount)}</dd>
          <dt>투숙객</dt><dd>{b.guestName}</dd>
          <dt>연락처</dt>
          <dd>
            {reveal.data ? (
              <a href={`tel:${reveal.data.phone}`} className="num">{reveal.data.phone}</a>
            ) : (
              <span className="row" style={{ gap: 8 }}>
                <span className="num">{b.guestPhoneMasked}</span>
                {b.phoneRevealable && <button className="btn small" disabled={reveal.isPending} onClick={() => reveal.mutate()}>번호 보기</button>}
              </span>
            )}
          </dd>
          {b.checkedInAt && (<><dt>체크인</dt><dd>{fmtTime(b.checkedInAt)}</dd></>)}
          {b.noShow && (<><dt>노쇼</dt><dd>{b.noShow === "reported" ? "운영팀 확인 중" : b.noShow === "confirmed" ? "확정" : "노쇼 아님으로 확인"}</dd></>)}
        </dl>
        {!b.phoneRevealable && !reveal.data && <p className="small muted">연락처는 체크인 3일 전부터 체크아웃 다음 날까지 볼 수 있어요. 볼 때마다 기록이 남아요.</p>}
        {reveal.isError && <p className="err" role="alert">{errorMessage(reveal.error)}</p>}
      </section>

      {(b.canApprove || b.canCheckIn || b.canReportNoShow) && (
        <section className="panel stack" aria-label="처리">
          {b.canApprove && !rejecting && (
            <div className="row" style={{ gap: 8 }}>
              <button className="btn primary big-btn" style={{ flex: 2 }} disabled={act.isPending} onClick={() => act.mutate({ action: "approve" })}>승인</button>
              <button className="btn big-btn" style={{ flex: 1 }} onClick={() => setRejecting(true)}>거절</button>
            </div>
          )}
          {b.canReject && rejecting && (
            <form
              className="stack"
              aria-label="거절"
              onSubmit={(e) => { e.preventDefault(); act.mutate({ action: "reject", reason, memo }, { onSuccess: () => setRejecting(false) }); }}
            >
              <fieldset className="stack" style={{ border: 0, padding: 0, margin: 0, gap: 6 }}>
                <legend className="small">거절 사유</legend>
                {Object.entries(REJECT_REASONS).map(([v, label]) => (
                  <label key={v} className="row" style={{ gap: 6 }}>
                    <input type="radio" name="reason" value={v} checked={reason === v} onChange={() => setReason(v)} /> {label}
                  </label>
                ))}
              </fieldset>
              <label className="field">메모 (기타는 필수)<input value={memo} maxLength={200} onChange={(e) => setMemo(e.target.value)} /></label>
              <p className="small muted">거절하면 고객에게 전액 환불되고 객실은 다시 판매돼요.</p>
              <div className="row" style={{ gap: 8 }}>
                <button className="btn danger" disabled={act.isPending}>거절하기</button>
                <button type="button" className="btn" onClick={() => setRejecting(false)}>닫기</button>
              </div>
            </form>
          )}
          {b.canCheckIn && <button className="btn primary big-btn" disabled={act.isPending} onClick={() => act.mutate({ action: "check-in" })}>체크인 처리</button>}
          {b.canReportNoShow && !confirmNoShow && (
            <button className="btn" onClick={() => setConfirmNoShow(true)}>노쇼 신고</button>
          )}
          {b.canReportNoShow && confirmNoShow && (
            <div className="panel-inner stack">
              <p className="small">손님이 오지 않았나요? 신고하면 운영팀이 확인한 뒤 노쇼로 정산해요. 신고 마감: {fmtTime(b.noShowDeadline)}</p>
              <div className="row" style={{ gap: 8 }}>
                <button className="btn danger" disabled={act.isPending} onClick={() => act.mutate({ action: "no-show" }, { onSuccess: () => setConfirmNoShow(false) })}>노쇼로 신고</button>
                <button className="btn" onClick={() => setConfirmNoShow(false)}>닫기</button>
              </div>
            </div>
          )}
          {act.isError && <p className="err" role="alert">{errorMessage(act.error)}</p>}
        </section>
      )}
      {b.status === "awaiting_approval" && !b.canApprove && <p className="small muted">승인·거절은 대표 계정에서 할 수 있어요.</p>}

      <section className="panel stack" aria-label="이력">
        <h2 style={{ margin: 0 }}>이력</h2>
        <ul className="lines">
          {b.history.map((h, i) => (
            <li key={i} className="row between">
              <span>{historyText(h.toStatus, h.reason)}</span>
              <span className="small muted">{fmtTime(h.at)}</span>
            </li>
          ))}
        </ul>
      </section>
    </div>
  );
}
