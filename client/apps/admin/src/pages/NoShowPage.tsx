import { useState } from "react";
import { useSearchParams } from "react-router-dom";
import { errorMessage, type NoShowReport, useDecideNoShow, useNoShowReports, won } from "@yeogi/api";
import { Pager, pageOf } from "../Pager";
import { useCan } from "../Shell";
import { fmtKst } from "./BulkRefund";

/** 직접 계약 숙소 노쇼 신고 확인 (BR-104): 확정하면 노쇼로 정산, 아니면 평소처럼 이용 완료 */
export function NoShowPage() {
  const [params, setParams] = useSearchParams();
  const list = useNoShowReports(pageOf(params));
  const canDecide = useCan("ops", "cs");
  return (
    <>
      <h1>노쇼 신고</h1>
      <p className="muted small">가맹점이 체크인 다음 날 12시까지 신고한 예약이에요. 고객에게 확인한 내용을 적고 처리해 주세요. 확인 전에는 이용 완료로 넘어가지 않아요.</p>
      {list.isPending ? (
        <p className="muted">불러오는 중…</p>
      ) : list.isError ? (
        <p className="err">{errorMessage(list.error)}</p>
      ) : list.data.items.length === 0 ? (
        <p className="panel muted">확인할 노쇼 신고가 없어요.</p>
      ) : (
        <>
          <table aria-label="노쇼 신고 목록">
            <thead>
              <tr><th>예약</th><th>가맹점 · 객실</th><th>일정</th><th className="num">금액</th><th>신고</th><th>처리</th></tr>
            </thead>
            <tbody>
              {list.data.items.map((r) => <Row key={r.bookingNo} r={r} canDecide={canDecide} />)}
            </tbody>
          </table>
          <Pager data={list.data} onPage={(p) => setParams({ page: String(p) })} />
        </>
      )}
    </>
  );
}

function Row({ r, canDecide }: { r: NoShowReport; canDecide: boolean }) {
  const decide = useDecideNoShow();
  const [memo, setMemo] = useState("");
  const ok = memo.trim().length >= 2;
  return (
    <tr>
      <td className="num">{r.bookingNo}</td>
      <td>{r.merchantName}<br /><span className="small muted">{r.roomName}</span></td>
      <td className="small">{fmtKst(r.startAt)}<br />~ {fmtKst(r.endAt)}</td>
      <td className="num">{won(r.amount)}</td>
      <td className="small">{fmtKst(r.reportedAt)}<br />{r.reportedByName}</td>
      <td>
        {canDecide ? (
          <div className="stack" style={{ gap: 6 }}>
            <input value={memo} maxLength={200} onChange={(e) => setMemo(e.target.value)} placeholder="확인 내용 (2자 이상)" aria-label={`${r.bookingNo} 확인 내용`} />
            <div className="row" style={{ gap: 6 }}>
              <button className="btn small primary" disabled={!ok || decide.isPending} onClick={() => decide.mutate({ no: r.bookingNo, confirm: true, memo })}>노쇼 확정</button>
              <button className="btn small" disabled={!ok || decide.isPending} onClick={() => decide.mutate({ no: r.bookingNo, confirm: false, memo })}>노쇼 아님</button>
            </div>
            {decide.isError && <span className="err small" role="alert">{errorMessage(decide.error)}</span>}
          </div>
        ) : (
          <span className="small muted">운영·상담 권한</span>
        )}
      </td>
    </tr>
  );
}
