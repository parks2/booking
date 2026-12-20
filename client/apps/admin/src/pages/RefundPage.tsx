import { useState } from "react";
import { Link, useParams } from "react-router-dom";
import {
  COUPON_STATUS_LABELS,
  errorMessage,
  HOLDER_CHECK_LABELS,
  REFUND_KIND_LABELS,
  REFUND_STATUS_LABELS,
  useAdminMe,
  useAdminRefund,
  useRefundAction,
  useRevealRefundAccount,
  won,
} from "@yeogi/api";
import { useCan } from "../Shell";

const LOG_LABELS: Record<string, string> = {
  "refund.approve": "승인",
  "refund.approve_blocked": "승인 중 벤더 사용 확인 → 거절",
  "refund.verify_holder": "예금주 다시 확인",
  "refund.holder_manual": "예금주 직접 확인",
  "refund.reveal_account": "계좌 보기",
  "refund.paid": "지급 완료",
  "refund.reject": "거절",
  "refund.resolve": "확인 필요 판단",
};

/** 환불 상세: 계좌 환불 승인·예금주 확인·계좌 보기·지급 완료, 거절, 확인 필요(needs_review) 판단 */
export function RefundPage() {
  const { id = "" } = useParams();
  const r = useAdminRefund(id);
  const me = useAdminMe();
  const act = useRefundAction(id);
  const reveal = useRevealRefundAccount(id);
  const canApprove = useCan("ops", "finance");
  const canCheck = useCan("ops", "cs", "finance");
  const canPay = useCan("finance");
  const [rejectReason, setRejectReason] = useState("");
  const [revealReason, setRevealReason] = useState("");
  const [resolveReason, setResolveReason] = useState("");
  const [holderMemo, setHolderMemo] = useState("");
  if (r.isPending) return <p className="muted">불러오는 중…</p>;
  if (r.isError) return <p className="err">{errorMessage(r.error)}</p>;
  const d = r.data;
  const bank = d.method === "bank_transfer";
  const open = ["requested", "approved", "needs_review"].includes(d.status);
  const sameApprover = d.dualControl && d.approvedBy === me.data?.email;
  const busy = act.isPending;
  return (
    <>
      <p className="small"><Link to="/refunds">← 환불 목록</Link></p>
      <h1>
        {REFUND_KIND_LABELS[d.kind] ?? d.kind} {won(d.refundAmount)}{" "}
        <span className="badge">{REFUND_STATUS_LABELS[d.status] ?? d.status}</span>
        {d.overdue && <span className="badge warn"> 기한 임박</span>}
      </h1>
      <div className="grid2">
        <div className="stack">
          <section className="panel">
            <dl className="kv">
              <dt>상품</dt><dd>{d.productName}</dd>
              <dt>주문</dt><dd><Link to={`/orders/${d.orderNo}`}>{d.orderNo}</Link></dd>
              {d.couponId && (<><dt>쿠폰</dt><dd><Link to={`/coupons/${d.couponId}`}>쿠폰 보기</Link> · {COUPON_STATUS_LABELS[d.couponStatus ?? ""] ?? d.couponStatus}</dd></>)}
              <dt>금액</dt><dd>결제 {won(d.baseAmount)} × {d.refundRateBps / 100}% = <strong>{won(d.refundAmount)}</strong></dd>
              <dt>방법</dt><dd>{bank ? "계좌 이체" : "카드(PG) 취소"}{d.vendorCancel !== "not_required" && <span className="muted small"> · 벤더 취소 {d.vendorCancel}</span>}</dd>
              {bank && (<>
                <dt>계좌</dt><dd>{d.bankName} {d.accountMasked} · {d.accountHolder}</dd>
                <dt>예금주 확인</dt><dd>{HOLDER_CHECK_LABELS[d.holderCheck ?? ""] ?? "—"}</dd>
              </>)}
              <dt>승인</dt><dd className="small">{d.approvedBy ? `${d.approvedBy} · ${new Date(d.approvedAt!).toLocaleString("ko-KR")}` : "—"}</dd>
              <dt>지급</dt><dd className="small">{d.paidBy ? `${d.paidBy} · ${new Date(d.completedAt!).toLocaleString("ko-KR")}` : "—"}</dd>
              {d.dueAt && (<><dt>기한</dt><dd className="small">{new Date(d.dueAt).toLocaleString("ko-KR")} (청약철회 3영업일)</dd></>)}
              {d.rejectReason && (<><dt>거절 사유</dt><dd>{d.rejectReason}</dd></>)}
            </dl>
          </section>

          {act.isError && <p className="err" role="alert">{errorMessage(act.error)}</p>}

          {bank && d.status === "requested" && canApprove && (
            <section className="panel stack" aria-label="승인">
              <h2>승인</h2>
              <p className="muted small" style={{ margin: 0 }}>벤더 쿠폰은 지금 벤더 상태를 다시 조회해요. 사용된 쿠폰이면 환불은 거절로 닫혀요.</p>
              <div className="row"><button className="btn primary" disabled={busy} onClick={() => act.mutate({ type: "approve" })}>승인</button></div>
            </section>
          )}

          {bank && open && d.holderCheck !== "verified" && canCheck && (
            <section className="panel stack" aria-label="예금주 확인">
              <h2>예금주 확인</h2>
              <p className="muted small" style={{ margin: 0 }}>
                {d.holderManualMode && d.holderCheck === "pending"
                  ? "예금주 조회 업체가 아직 없어요. 승인 후 「지급」에서 계좌를 보고 은행 앱 이체 화면 등으로 예금주를 확인한 뒤 결과를 기록해 주세요."
                  : d.holderCheck === "pending"
                    ? "업체 응답이 없어 보류됐어요."
                    : "고객에게 계좌를 다시 입력해 달라는 문자가 갔어요. 고객이 바꾸면 자동으로 다시 확인해요."}
              </p>
              {!d.holderManualMode && <div className="row"><button className="btn" disabled={busy} onClick={() => act.mutate({ type: "verify-holder" })}>다시 확인</button></div>}
              {(d.holderManualMode || d.holderCheck === "pending") && (
                <div className="stack" aria-label="직접 확인 기록">
                  <input value={holderMemo} onChange={(e) => setHolderMemo(e.target.value)} maxLength={200} placeholder="어떻게 확인했는지 (예: 은행 앱 이체 화면 예금주 일치)" aria-label="직접 확인 메모" />
                  <div className="row">
                    <button className="btn primary" disabled={busy || holderMemo.trim().length < 2} onClick={() => act.mutate({ type: "holder-check", result: "verified", memo: holderMemo }, { onSuccess: () => setHolderMemo("") })}>일치</button>
                    <button className="btn" disabled={busy || holderMemo.trim().length < 2} onClick={() => act.mutate({ type: "holder-check", result: "mismatch", memo: holderMemo }, { onSuccess: () => setHolderMemo("") })}>불일치</button>
                    <button className="btn" disabled={busy || holderMemo.trim().length < 2} onClick={() => act.mutate({ type: "holder-check", result: "not_found", memo: holderMemo }, { onSuccess: () => setHolderMemo("") })}>없는 계좌</button>
                  </div>
                </div>
              )}
            </section>
          )}

          {bank && d.status === "approved" && canPay && (
            <section className="panel stack" aria-label="지급">
              <h2>지급</h2>
              {sameApprover ? (
                <p className="muted">10만원 이상은 승인한 운영자({d.approvedBy})와 다른 사람이 지급해야 해요.</p>
              ) : d.holderCheck !== "verified" && !d.holderManualMode ? (
                <p className="muted">예금주 확인이 끝나야 지급할 수 있어요.</p>
              ) : (
                <>
                  {reveal.data ? (
                    <dl className="kv" aria-label="이체할 계좌">
                      <dt>은행</dt><dd>{reveal.data.bankName}</dd>
                      <dt>계좌번호</dt><dd className="mono">{reveal.data.accountNo}</dd>
                      <dt>예금주</dt><dd>{reveal.data.accountHolder}</dd>
                      <dt>금액</dt><dd><strong>{won(reveal.data.refundAmount)}</strong></dd>
                    </dl>
                  ) : (
                    <div className="row">
                      <input value={revealReason} onChange={(e) => setRevealReason(e.target.value)} placeholder="사유 (예: 은행 이체)" maxLength={200} aria-label="계좌 보기 사유" style={{ flex: 1 }} />
                      <button className="btn" disabled={revealReason.trim().length < 2 || reveal.isPending} onClick={() => reveal.mutate(revealReason)}>계좌 보기</button>
                    </div>
                  )}
                  {reveal.isError && <p className="err" role="alert">{errorMessage(reveal.error)}</p>}
                  {d.holderCheck !== "verified" ? (
                    <p className="muted small" style={{ margin: 0 }}>계좌를 보고 예금주를 확인한 뒤 위 「예금주 확인」에 결과를 기록하면 지급할 수 있어요.</p>
                  ) : (
                    <>
                      <p className="muted small" style={{ margin: 0 }}>은행에서 이체를 마친 뒤 누르세요. 누르면 계좌 원문은 지워지고 고객에게 입금 문자가 가요.</p>
                      <div className="row">
                        <button className="btn primary" disabled={busy}
                          onClick={() => { if (window.confirm(`${won(d.refundAmount)} 이체를 마쳤나요?`)) act.mutate({ type: "paid" }); }}>
                          지급 완료
                        </button>
                      </div>
                    </>
                  )}
                </>
              )}
            </section>
          )}

          {d.status === "needs_review" && canApprove && (
            <section className="panel stack" aria-label="확인 필요">
              <h2>확인 필요</h2>
              <p className="muted small" style={{ margin: 0 }}>
                {d.vendorCancel === "failed_error" ? "벤더 취소가 기술적으로 실패했어요. 벤더 관리 화면에서 취소됐는지 확인하세요." : "카드 취소가 실패했어요. 돈이 아직 나가지 않았어요."}
              </p>
              <input value={resolveReason} onChange={(e) => setResolveReason(e.target.value)} placeholder="판단 사유" maxLength={200} aria-label="판단 사유" />
              <div className="row">
                <button className="btn" disabled={busy || resolveReason.trim().length < 2} onClick={() => act.mutate({ type: "resolve", action: "retry", reason: resolveReason })}>다시 시도</button>
                {d.vendorCancel === "failed_error" && (
                  <button className="btn primary" disabled={busy || resolveReason.trim().length < 2}
                    onClick={() => act.mutate({ type: "resolve", action: "vendor_cancelled", reason: resolveReason })}>벤더 취소 확인함 → 카드 취소</button>
                )}
              </div>
            </section>
          )}

          {open && canApprove && !(d.status === "approved" && !bank) && (
            <section className="panel stack" aria-label="거절">
              <h2>거절</h2>
              <p className="muted small" style={{ margin: 0 }}>사유는 구매자에게 문자로 가요. 쿠폰은 신청 전 상태로 돌아가요.</p>
              <div className="row">
                <input value={rejectReason} onChange={(e) => setRejectReason(e.target.value)} placeholder="거절 사유" maxLength={200} aria-label="거절 사유" style={{ flex: 1 }} />
                <button className="btn" disabled={busy || rejectReason.trim().length < 2}
                  onClick={() => { if (window.confirm("환불을 거절할까요?")) act.mutate({ type: "reject", reason: rejectReason }); }}>거절</button>
              </div>
            </section>
          )}
        </div>
        <section className="panel stack">
          <h2>처리 기록</h2>
          {d.logs.length === 0 ? <p className="muted">아직 운영자 처리가 없어요.</p> : (
            <ol className="timeline">
              {d.logs.map((l, i) => (
                <li key={i}>
                  <span className="small muted">{new Date(l.createdAt).toLocaleString("ko-KR")}</span>
                  <span>{LOG_LABELS[l.action] ?? l.action} <span className="muted small">({l.adminEmail})</span></span>
                </li>
              ))}
            </ol>
          )}
        </section>
      </div>
    </>
  );
}
