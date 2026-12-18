import { useState } from "react";
import { Link, useParams } from "react-router-dom";
import {
  errorMessage,
  MERCHANT_STATUS_LABELS,
  PRODUCT_STATUS_LABELS,
  useMerchantRefundAll,
  useMerchantRefundPreview,
  won,
} from "@yeogi/api";
import { useCan } from "../Shell";

const fmt = (iso: string) =>
  new Date(iso).toLocaleString("ko-KR", { dateStyle: "short", timeStyle: "short", timeZone: "Asia/Seoul" });

/**
 * 가맹점 사용 불가 일괄 환불 (BR-43a): 폐업 등으로 쓸 수 없는 쿠폰을 한 번에 100% 카드 취소한다.
 * 신청하면 가맹점은 정지, 판매 중 상품은 판매 중지. 벤더 쿠폰은 벤더 취소가 먼저이고, 실패하면 환불 화면의 '확인 필요'로 간다.
 */
export function MerchantPage() {
  const { id = "" } = useParams();
  const canRefund = useCan("ops", "finance");
  const q = useMerchantRefundPreview(id);
  const run = useMerchantRefundAll(id);
  const [reason, setReason] = useState("");
  const [confirmName, setConfirmName] = useState("");

  if (q.isPending) return <p className="muted">불러오는 중…</p>;
  if (q.isError) return <p className="err">{errorMessage(q.error)}</p>;
  const p = q.data;
  const m = p.merchant;
  const ready = reason.trim().length >= 2 && confirmName.trim() === m.name && p.couponCount > 0;

  return (
    <>
      <p className="small"><Link to="/merchants">← 가맹점</Link></p>
      <h1>
        {m.name}{" "}
        <span className={`badge${m.status === "active" ? " ok" : " warn"}`} aria-label="가맹점 상태">{MERCHANT_STATUS_LABELS[m.status] ?? m.status}</span>
      </h1>
      <p className="muted small">{m.businessNo} · {m.address}</p>
      <div className="grid2">
        <section className="stack" aria-label="상품별 대상">
          <h2>상품별 사용 가능 쿠폰</h2>
          <table aria-label="상품별 쿠폰">
            <thead><tr><th>상품</th><th>상태</th><th>사용 가능</th><th>금액</th><th>환불 진행 중</th></tr></thead>
            <tbody>
              {p.products.map((x) => (
                <tr key={x.id}>
                  <td><Link to={`/products/${x.id}`}>{x.name}</Link>{x.source === "vendor" && <span className="badge small"> 벤더</span>}</td>
                  <td className="small">{PRODUCT_STATUS_LABELS[x.status] ?? x.status}</td>
                  <td className="mono">{x.activeCoupons}장</td>
                  <td className="mono">{won(x.amount)}</td>
                  <td className="mono muted">{x.refundPending ? `${x.refundPending}장` : "—"}</td>
                </tr>
              ))}
            </tbody>
          </table>

          <h2>지난 일괄 환불</h2>
          {p.batches.length === 0 ? (
            <p className="muted panel">아직 없어요.</p>
          ) : (
            <table aria-label="일괄 환불 진행">
              <thead><tr><th>신청</th><th>대상</th><th>완료</th><th>진행 중</th><th>확인 필요</th><th>거절</th></tr></thead>
              <tbody>
                {p.batches.map((b) => (
                  <tr key={b.id}>
                    <td className="small">
                      <Link to={`/refunds?status=all&batch=${b.id}`}>{fmt(b.createdAt)}</Link><br />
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
          )}
        </section>

        <section className="panel stack" aria-label="사용 불가 일괄 환불">
          <h2>사용 불가 일괄 환불</h2>
          <dl className="kv">
            <dt>대상</dt>
            <dd aria-label="환불 대상"><strong>{p.couponCount.toLocaleString("ko-KR")}장 · {won(p.totalAmount)}</strong> (결제 금액 100%)</dd>
            <dt>벤더 쿠폰</dt>
            <dd>{p.vendorCoupons}장 — 벤더 취소가 끝나야 카드 취소돼요</dd>
          </dl>
          <ul className="small muted" style={{ margin: 0, paddingLeft: 18 }}>
            <li>신청하면 가맹점은 정지, 판매 중인 상품은 판매 중지돼요.</li>
            <li>쿠폰 링크는 바로 막히고, 카드 취소가 끝나면 구매자와 선물 받은 분에게 안내 문자가 가요.</li>
            <li>이미 사용했거나 만료·환불 중인 쿠폰은 빠져요. 벤더가 사용됨으로 답하면 그 쿠폰은 거절돼요.</li>
          </ul>
          {!canRefund ? (
            <p className="muted small" style={{ margin: 0 }}>운영·재무 권한이 있어야 신청할 수 있어요.</p>
          ) : p.couponCount === 0 ? (
            <p className="muted small" style={{ margin: 0 }}>환불할 사용 가능 쿠폰이 없어요.</p>
          ) : (
            <form className="stack"
              onSubmit={(e) => {
                e.preventDefault();
                if (!confirm(`${m.name}의 쿠폰 ${p.couponCount}장(${won(p.totalAmount)})을 전액 환불할까요? 되돌릴 수 없어요.`)) return;
                run.mutate({ reason, expectedCount: p.couponCount }, { onSuccess: () => { setReason(""); setConfirmName(""); } });
              }}>
              <label className="field">사유 (감사 로그)
                <textarea rows={2} value={reason} onChange={(e) => setReason(e.target.value)} maxLength={200} aria-label="사유" placeholder="예: 폐업 확인(가맹점 대표 통화)" />
              </label>
              <label className="field">확인을 위해 가맹점 이름 「{m.name}」을 입력해 주세요
                <input value={confirmName} onChange={(e) => setConfirmName(e.target.value)} aria-label="가맹점 이름 확인" />
              </label>
              <button className="btn primary" disabled={!ready || run.isPending}>{p.couponCount}장 일괄 환불 신청</button>
            </form>
          )}
          {run.isError && <p className="err" role="alert">{errorMessage(run.error)}</p>}
          {run.data && (
            <p className="ok-msg" role="status" aria-label="신청 결과">
              {run.data.couponCount}장({won(run.data.totalAmount)}) 환불을 신청했어요. 진행 상황은 「지난 일괄 환불」에서 볼 수 있어요.
            </p>
          )}
        </section>
      </div>
    </>
  );
}
