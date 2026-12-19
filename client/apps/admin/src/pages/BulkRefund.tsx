import { useState } from "react";
import { Link } from "react-router-dom";
import { errorMessage, PRODUCT_STATUS_LABELS, won, type MerchantRefundPreview, type RefundBatch } from "@yeogi/api";

type Product = MerchantRefundPreview["products"][number];

export const fmtKst = (iso: string) =>
  new Date(iso).toLocaleString("ko-KR", { dateStyle: "short", timeStyle: "short", timeZone: "Asia/Seoul" });

/** 상품별 사용 가능 쿠폰·금액 */
export function ProductsTable({ products }: { products: Product[] }) {
  return (
    <table aria-label="상품별 쿠폰">
      <thead><tr><th>상품</th><th>상태</th><th>사용 가능</th><th>금액</th><th>환불 진행 중</th></tr></thead>
      <tbody>
        {products.map((x) => (
          <tr key={x.id}>
            <td><Link to={`/products/${x.id}`}>{x.name}</Link>{x.source === "vendor" && <span className="badge small" style={{ marginLeft: 6 }}>벤더</span>}</td>
            <td className="small">{PRODUCT_STATUS_LABELS[x.status] ?? x.status}</td>
            <td className="mono">{x.activeCoupons}장</td>
            <td className="mono">{won(x.amount)}</td>
            <td className="mono muted">{x.refundPending ? `${x.refundPending}장` : "—"}</td>
          </tr>
        ))}
      </tbody>
    </table>
  );
}

/** 지난 일괄 환불 묶음과 진행 상황 */
export function BatchesTable({ batches }: { batches: RefundBatch[] }) {
  if (batches.length === 0) return <p className="muted panel">아직 없어요.</p>;
  return (
    <table aria-label="일괄 환불 진행">
      <thead><tr><th>신청</th><th>대상</th><th>완료</th><th>진행 중</th><th>확인 필요</th><th>거절</th></tr></thead>
      <tbody>
        {batches.map((b) => (
          <tr key={b.id}>
            <td className="small">
              <Link to={`/refunds?status=all&batch=${b.id}`}>{fmtKst(b.createdAt)}</Link>
              {b.skipVendorCancel && <span className="badge warn small" style={{ marginLeft: 6 }}>PIN 취소 생략</span>}<br />
              <span className="muted">{b.requestedBy} · {b.reason}</span>
            </td>
            <td className="mono">{b.couponCount}장<br /><span className="small muted">{won(b.totalAmount)}</span></td>
            <td className="mono">{b.completed}장<br /><span className="small muted">{won(b.completedAmount)}</span></td>
            <td className="mono">{b.inProgress}</td>
            <td className="mono">{b.needsReview ? <strong className="err">{b.needsReview}</strong> : 0}</td>
            <td className="mono">{b.rejected}</td>
          </tr>
        ))}
      </tbody>
    </table>
  );
}

type Submit = { reason: string; expectedCount: number; skipVendorCancel?: boolean };

/** 일괄 환불 신청 패널: 사유 + 이름 확인 + 확인창. `allowSkip`이면 PIN 취소 생략 선택(재무만) */
export function RefundPanel(props: {
  name: string;
  couponCount: number;
  totalAmount: number;
  vendorCoupons: number;
  closeNote: string;
  canRefund: boolean;
  allowSkip?: boolean;
  canSkip?: boolean;
  pending: boolean;
  error: unknown;
  result: RefundBatch | undefined;
  onSubmit: (b: Submit, done: () => void) => void;
}) {
  const [reason, setReason] = useState("");
  const [confirmName, setConfirmName] = useState("");
  const [skip, setSkip] = useState(false);
  const { name, couponCount, totalAmount } = props;
  const ready = reason.trim().length >= 2 && confirmName.trim() === name && couponCount > 0;
  return (
    <section className="panel stack" aria-label="사용 불가 일괄 환불">
      <h2>사용 불가 일괄 환불</h2>
      <dl className="kv">
        <dt>대상</dt>
        <dd aria-label="환불 대상"><strong>{couponCount.toLocaleString("ko-KR")}장 · {won(totalAmount)}</strong> (결제 금액 100%)</dd>
        <dt>벤더 쿠폰</dt>
        <dd>{props.vendorCoupons}장 — {skip ? "PIN 취소 없이 바로 카드 취소해요" : "벤더 취소가 끝나야 카드 취소돼요"}</dd>
      </dl>
      <ul className="small muted" style={{ margin: 0, paddingLeft: 18 }}>
        <li>{props.closeNote}</li>
        <li>쿠폰 링크는 바로 막히고, 카드 취소가 끝나면 구매자와 선물 받은 분에게 안내 문자가 가요.</li>
        <li>이미 사용했거나 만료·환불 중인 쿠폰은 빠져요. 벤더가 사용됨으로 답하면 그 쿠폰은 거절돼요.</li>
      </ul>
      {!props.canRefund ? (
        <p className="muted small" style={{ margin: 0 }}>운영·재무 권한이 있어야 신청할 수 있어요.</p>
      ) : couponCount === 0 ? (
        <p className="muted small" style={{ margin: 0 }}>환불할 사용 가능 쿠폰이 없어요.</p>
      ) : (
        <form className="stack"
          onSubmit={(e) => {
            e.preventDefault();
            const extra = skip ? "\n벤더 PIN 취소를 생략해요. 벤더 쪽에서 이미 사용된 쿠폰도 환불돼요." : "";
            if (!confirm(`${name}의 쿠폰 ${couponCount}장(${won(totalAmount)})을 전액 환불할까요? 되돌릴 수 없어요.${extra}`)) return;
            props.onSubmit({ reason, expectedCount: couponCount, ...(props.allowSkip ? { skipVendorCancel: skip } : {}) }, () => {
              setReason(""); setConfirmName(""); setSkip(false);
            });
          }}>
          <label className="field">사유 (감사 로그)
            <textarea rows={2} value={reason} onChange={(e) => setReason(e.target.value)} maxLength={200} aria-label="사유" placeholder="예: 폐업 확인(대표 통화)" />
          </label>
          {props.allowSkip && (
            <label className={`choice ${skip ? "on" : ""} ${props.canSkip ? "" : "off"}`}>
              <input type="checkbox" checked={skip} disabled={!props.canSkip} onChange={(e) => setSkip(e.target.checked)} aria-label="벤더 PIN 취소 생략" />
              <span>
                벤더 PIN 취소 생략 <span className="small muted">벤더가 응답하지 않을 때(도산). 사용 여부를 확인하지 못해요{props.canSkip ? "" : " · 재무 권한만"}</span>
              </span>
            </label>
          )}
          <label className="field">확인을 위해 이름 「{name}」을 입력해 주세요
            <input value={confirmName} onChange={(e) => setConfirmName(e.target.value)} aria-label="이름 확인" />
          </label>
          <button className="btn primary" disabled={!ready || props.pending}>{couponCount}장 일괄 환불 신청</button>
        </form>
      )}
      {props.error ? <p className="err" role="alert">{errorMessage(props.error)}</p> : null}
      {props.result && (
        <p className="ok-msg" role="status" aria-label="신청 결과">
          {props.result.couponCount}장({won(props.result.totalAmount)}) 환불을 신청했어요. 진행 상황은 「지난 일괄 환불」에서 볼 수 있어요.
        </p>
      )}
    </section>
  );
}
