import { useSearchParams } from "react-router-dom";
import { errorMessage, NOTIFICATION_STATUS_LABELS, useAdminNotifications } from "@yeogi/api";
import { Pager, pageOf } from "../Pager";
import { NotificationTable } from "./Notifications";
import { OtpPanel } from "./OtpPanel";

/** 발송 목록 (F-802): 기본은 실패. 쿠폰 상세에서 다시 보낸다. 위에 인증 문자 남용 현황 */
export function FailedPage() {
  const [params, setParams] = useSearchParams();
  const status = params.get("status") ?? "failed";
  const list = useAdminNotifications(status, pageOf(params));
  return (
    <>
      <h1>발송</h1>
      <OtpPanel />
      <div className="toolbar">
        <select value={status} onChange={(e) => setParams({ status: e.target.value })} aria-label="발송 상태">
          {Object.entries(NOTIFICATION_STATUS_LABELS).map(([k, v]) => <option key={k} value={k}>{v}</option>)}
        </select>
        <span className="muted small">실패한 쿠폰 문자는 쿠폰 화면에서 [다시 보내기]로 보내요. 최근 순.</span>
      </div>
      {list.isPending ? <p className="muted">불러오는 중…</p> : list.isError ? <p className="err">{errorMessage(list.error)}</p> : <>
        <NotificationTable items={list.data.items} showLinks />
        <Pager data={list.data} onPage={(p) => setParams({ status, page: String(p) })} />
      </>}
    </>
  );
}
