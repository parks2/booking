import { Link, useParams } from "react-router-dom";
import { errorMessage, useVendorRefundAll, useVendorRefundPreview } from "@yeogi/api";
import { useCan } from "../Shell";
import { BatchesTable, ProductsTable, RefundPanel } from "./BulkRefund";

/**
 * 벤더 단위 사용 불가 일괄 환불 (BR-43a 벤더 도산): 그 벤더 상품의 사용 가능 쿠폰 전부를 100% 카드 취소한다.
 * 신청하면 벤더 판매 스위치를 끄고 상품을 판매 중지한다. 벤더가 응답하지 않으면 재무가 PIN 취소를 생략할 수 있다.
 */
export function VendorPage() {
  const { id = "" } = useParams();
  const canRefund = useCan("ops", "finance");
  const canSkip = useCan("finance");
  const q = useVendorRefundPreview(id);
  const run = useVendorRefundAll(id);
  if (q.isPending) return <p className="muted">불러오는 중…</p>;
  if (q.isError) return <p className="err">{errorMessage(q.error)}</p>;
  const p = q.data;
  const v = p.vendor;
  return (
    <>
      <p className="small"><Link to="/vendors">← 벤더</Link></p>
      <h1>
        {v.name}{" "}
        <span className={`badge${v.active ? " ok" : " warn"}`} aria-label="벤더 상태">{v.active ? "판매 중" : "판매 중지"}</span>
      </h1>
      <p className="muted small mono">{v.code}</p>
      <div className="grid2">
        <section className="stack" aria-label="상품별 대상">
          <h2>상품별 사용 가능 쿠폰</h2>
          <ProductsTable products={p.products} />
          <h2>지난 일괄 환불</h2>
          <BatchesTable batches={p.batches} />
        </section>
        <RefundPanel
          name={v.name}
          couponCount={p.couponCount}
          totalAmount={p.totalAmount}
          vendorCoupons={p.couponCount}
          closeNote="신청하면 벤더 판매 스위치가 꺼지고, 이 벤더의 판매 중인 상품은 모두 판매 중지돼요."
          canRefund={canRefund}
          allowSkip
          canSkip={canSkip}
          pending={run.isPending}
          error={run.error}
          result={run.data}
          onSubmit={(b, done) => run.mutate(b, { onSuccess: done })}
        />
      </div>
    </>
  );
}
