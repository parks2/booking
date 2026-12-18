import { Link } from "react-router-dom";
import { NOTIFICATION_STATUS_LABELS, type AdminNotification } from "@yeogi/api";

const CHANNEL: Record<string, string> = { alimtalk: "알림톡", sms: "SMS", lms: "LMS", mms: "MMS" };

/** 발송 이력 표 (주문·쿠폰 상세, 발송 실패 목록 공용) */
export function NotificationTable({ items, showLinks }: { items: AdminNotification[]; showLinks?: boolean }) {
  if (items.length === 0) return <p className="muted small">발송 기록이 없어요.</p>;
  return (
    <table aria-label="발송 이력">
      <thead>
        <tr><th>템플릿</th><th>받는 번호</th><th>채널</th><th>상태</th><th>시각</th>{showLinks && <th>주문·쿠폰</th>}</tr>
      </thead>
      <tbody>
        {items.map((n) => (
          <tr key={n.id}>
            <td>{n.templateCode}</td>
            <td className="small">{n.toMasked}</td>
            <td className="small">{n.channelUsed ? CHANNEL[n.channelUsed] ?? n.channelUsed : "—"}</td>
            <td>
              <span className={`badge${n.status === "failed" ? " warn" : n.status === "delivered" ? " ok" : ""}`}>
                {NOTIFICATION_STATUS_LABELS[n.status] ?? n.status}
              </span>
              {n.failCode && <span className="small err"> {n.failCode}</span>}
            </td>
            <td className="small muted">{new Date(n.createdAt).toLocaleString("ko-KR")}</td>
            {showLinks && (
              <td className="small">
                {n.orderNo && <Link to={`/orders/${n.orderNo}`}>{n.orderNo}</Link>}
                {n.couponId && <> · <Link to={`/coupons/${n.couponId}`}>쿠폰</Link></>}
              </td>
            )}
          </tr>
        ))}
      </tbody>
    </table>
  );
}
