import { Link, useParams } from "react-router-dom";
import { errorMessage, MERCHANT_STATUS_LABELS, useMerchantRefundAll, useMerchantRefundPreview } from "@yeogi/api";
import { useCan } from "../Shell";
import { BatchesTable, ProductsTable, RefundPanel } from "./BulkRefund";
import { SettleAccountPanel } from "./SettleAccountPanel";
import { MerchantAccountsPanel } from "./MerchantAccountsPanel";
import { PartnerNoticePanel } from "./PartnerNoticePanel";

/**
 * 가맹점 사용 불가 일괄 환불 (BR-43a): 폐업 등으로 쓸 수 없는 쿠폰을 한 번에 100% 카드 취소한다.
 * 정산 계좌(재무)도 여기서 등록한다. 신청하면 가맹점은 정지, 판매 중 상품은 판매 중지. 벤더 쿠폰은 벤더 취소가 먼저이고, 실패하면 환불 화면의 '확인 필요'로 간다.
 */
export function MerchantPage() {
  const { id = "" } = useParams();
  const canRefund = useCan("ops", "finance");
  const canFinance = useCan("finance");
  const canOps = useCan("ops");
  const canNotice = useCan("ops", "cs");
  const q = useMerchantRefundPreview(id);
  const run = useMerchantRefundAll(id);
  if (q.isPending) return <p className="muted">불러오는 중…</p>;
  if (q.isError) return <p className="err">{errorMessage(q.error)}</p>;
  const p = q.data;
  const m = p.merchant;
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
          <ProductsTable products={p.products} />
          <h2>지난 일괄 환불</h2>
          <BatchesTable batches={p.batches} />
          <PartnerNoticePanel merchantId={m.id} canSend={canNotice} />
        </section>
        <div className="stack">
          <SettleAccountPanel merchantId={m.id} canEdit={canFinance} />
          <MerchantAccountsPanel merchantId={m.id} canEdit={canOps} />
          <RefundPanel
            name={m.name}
            couponCount={p.couponCount}
            totalAmount={p.totalAmount}
            vendorCoupons={p.vendorCoupons}
            closeNote="신청하면 가맹점은 정지, 판매 중인 상품은 판매 중지돼요."
            canRefund={canRefund}
            pending={run.isPending}
            error={run.error}
            result={run.data}
            onSubmit={(b, done) => run.mutate(b, { onSuccess: done })}
          />
        </div>
      </div>
    </>
  );
}
