import { useState } from "react";
import { Link, useParams } from "react-router-dom";
import {
  COUPON_STATUS_LABELS,
  DELIVERY_MODE_LABELS,
  errorMessage,
  useAdminCoupon,
  useResendCoupon,
  useRevealCouponCode,
} from "@yeogi/api";
import { useCan } from "../Shell";
import { NotificationTable } from "./Notifications";

const ACTOR: Record<string, string> = { system: "시스템", buyer: "구매자", recipient: "받는 분", merchant: "가맹점", admin: "운영자", vendor: "벤더" };
const REASON: Record<string, string> = {
  payment_approved: "결제 완료",
  issued: "발급",
  issue_retries_exhausted: "발급 재시도 실패",
  extended: "유효기간 연장",
  valid_until_passed: "유효기간 지남",
  withdrawal_7d: "7일 청약철회",
  vendor_reports_used: "벤더가 사용 확인",
  refund_completed: "환불 완료",
  admin_resend: "운영자 재발송",
};

/** 쿠폰 상세: 상태 이력·발송 이력, 번호 보기(사유), 운영자 재발송(사유, 하루 3번) */
export function CouponPage() {
  const { id = "" } = useParams();
  const c = useAdminCoupon(id);
  const canCs = useCan("ops", "cs");
  const reveal = useRevealCouponCode(id);
  const resend = useResendCoupon(id);
  const [revealReason, setRevealReason] = useState("");
  const [resendReason, setResendReason] = useState("");
  if (c.isPending) return <p className="muted">불러오는 중…</p>;
  if (c.isError) return <p className="err">{errorMessage(c.error)}</p>;
  const d = c.data;
  return (
    <>
      <p className="small"><Link to={`/orders/${d.orderNo}`}>← 주문 {d.orderNo}</Link></p>
      <h1>{d.productName} <span className="badge">{COUPON_STATUS_LABELS[d.status] ?? d.status}</span></h1>
      <div className="grid2">
        <div className="stack">
          <section className="panel">
            <dl className="kv">
              <dt>받는 분</dt><dd>{d.recipientName ?? "—"} · {d.recipientPhoneMasked}</dd>
              <dt>쿠폰번호</dt><dd className="mono">{reveal.data?.code ?? d.codeMasked ?? "—"}</dd>
              <dt>발송 방식</dt><dd>{DELIVERY_MODE_LABELS[d.deliveryMode] ?? d.deliveryMode} <span className="muted small">(발급 때 고정)</span></dd>
              <dt>유효기간</dt><dd>~{d.validUntil}</dd>
              <dt>발급·도달</dt>
              <dd className="small">
                {d.issuedAt ? new Date(d.issuedAt).toLocaleString("ko-KR") : "—"} / {d.deliveredAt ? new Date(d.deliveredAt).toLocaleString("ko-KR") : "아직"}
              </dd>
              <dt>사용</dt><dd className="small">{d.usedAt ? new Date(d.usedAt).toLocaleString("ko-KR") : "—"}</dd>
              <dt>재발송</dt><dd className="small">셀프 {d.resendCount}/5 · 운영자 오늘 {d.adminResendsToday}/3</dd>
            </dl>
          </section>
          {canCs && (
            <section className="panel stack" aria-label="다시 보내기">
              <h2>다시 보내기</h2>
              <p className="muted small" style={{ margin: 0 }}>
                같은 쿠폰번호·같은 링크를 발급 때 방식 그대로 받는 분에게 다시 보내요. 셀프 재발송 횟수에는 넣지 않아요.
              </p>
              {d.resendBlocked ? (
                <p className="muted">{d.resendBlocked}</p>
              ) : (
                <div className="row">
                  <input value={resendReason} onChange={(e) => setResendReason(e.target.value)} placeholder="사유 (예: 고객이 문자를 지웠다고 문의)"
                    maxLength={200} aria-label="재발송 사유" style={{ flex: 1 }} />
                  <button className="btn primary" disabled={resendReason.trim().length < 2 || resend.isPending}
                    onClick={() => resend.mutate(resendReason, { onSuccess: () => setResendReason("") })}>
                    {resend.isPending ? "보내는 중…" : "다시 보내기"}
                  </button>
                </div>
              )}
              {resend.isError && <p className="err" role="alert">{errorMessage(resend.error)}</p>}
              {resend.isSuccess && <p className="ok-msg" role="status">{resend.data.toMasked}로 다시 보냈어요 ({resend.data.templateCode})</p>}
            </section>
          )}
          {canCs && !reveal.data && d.codeMasked && (
            <section className="panel stack" aria-label="쿠폰번호 보기">
              <h2>쿠폰번호 전체 보기</h2>
              <p className="muted small" style={{ margin: 0 }}>상담에 꼭 필요할 때만 보세요. 사유와 함께 감사 로그에 남아요.</p>
              <div className="row">
                <input value={revealReason} onChange={(e) => setRevealReason(e.target.value)} placeholder="사유" maxLength={200}
                  aria-label="번호 보기 사유" style={{ flex: 1 }} />
                <button className="btn" disabled={revealReason.trim().length < 2 || reveal.isPending} onClick={() => reveal.mutate(revealReason)}>보기</button>
              </div>
              {reveal.isError && <p className="err" role="alert">{errorMessage(reveal.error)}</p>}
            </section>
          )}
        </div>
        <section className="panel stack">
          <h2>상태 이력</h2>
          <ol className="timeline">
            {d.events.map((e, i) => (
              <li key={i}>
                <span className="small muted">{new Date(e.createdAt).toLocaleString("ko-KR")}</span>
                <span>
                  {e.fromStatus && e.fromStatus !== e.toStatus ? `${COUPON_STATUS_LABELS[e.fromStatus] ?? e.fromStatus} → ` : ""}
                  {COUPON_STATUS_LABELS[e.toStatus] ?? e.toStatus}
                  {e.reason && <span className="muted"> · {REASON[e.reason] ?? e.reason}</span>}
                  <span className="muted small"> ({ACTOR[e.actorType] ?? e.actorType})</span>
                </span>
              </li>
            ))}
          </ol>
        </section>
      </div>
      <h2 style={{ marginTop: 20 }}>발송 이력</h2>
      <NotificationTable items={d.notifications} />
    </>
  );
}
