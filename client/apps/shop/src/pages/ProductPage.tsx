import { useNavigate, useParams } from "react-router-dom";
import { kindLabel, useProduct, won } from "@yeogi/api";
import { Thumb } from "../components/ProductCard";
import { DetailBlocks, Gallery } from "../components/DetailBlocks";
import { ErrorState, Loading } from "../components/States";
import { store } from "../checkout/store";

export function ProductPage() {
  const { id = "" } = useParams();
  const nav = useNavigate();
  const product = useProduct(id);

  if (product.isPending) return <Loading />;
  if (product.isError) {
    const notFound = (product.error as { status?: number }).status === 404;
    return notFound ? <div className="state">판매가 끝났거나 없는 상품이에요.</div> : <ErrorState onRetry={() => product.refetch()} />;
  }
  const p = product.data;
  // 나에게 구매: 이미 담은 예약은 그대로 두고 쿠폰을 담는다 (예약 + 쿠폰 한 번에 결제, BR-89)
  const buySelf = () => {
    const d = store.draft();
    store.saveDraft({
      purpose: "self",
      coupon: { productId: p.id, name: p.name, brand: p.brand, unitPrice: p.salePrice, validDays: p.validDays, quantity: 1 },
      bookings: d?.purpose === "self" ? d.bookings : [],
      recipients: [],
    });
    nav("/checkout");
  };
  return (
    <div className="screen detail">
      <header className="bar">
        <button className="back" onClick={() => nav(-1)} aria-label="뒤로">‹</button>
        <span>쿠폰 상품 상세</span>
      </header>
      <Thumb url={p.imageUrl} label={`${p.name} 대표 사진`} className="hero" />
      <Gallery urls={p.gallery} name={p.name} />
      <section className="pad">
        <span className="badge">쿠폰 · 날짜 예약 없이 기간 안에 사용 · {kindLabel(p.kind)}</span>
        <p className="muted">
          {p.brand}
          {p.regionName ? ` · ${p.regionName}` : ""}
        </p>
        <h1 className="title">{p.name}</h1>
        {p.summary && <p className="muted">{p.summary}</p>}
        <p className="price big">
          {p.discountPercent > 0 && <em>{p.discountPercent}%</em>}
          {won(p.salePrice)}
          {p.discountPercent > 0 && <s>{won(p.listPrice)}</s>}
        </p>
        <p className="muted small">총액이에요. 추가 수수료 없음</p>
      </section>
      <dl className="info pad">
        <dt>유효기간</dt>
        <dd>구매일부터 {p.validDays}일</dd>
        <dt>사용 방법</dt>
        <dd>{p.usageGuide}</dd>
        {p.merchant && (
          <>
            <dt>사용처</dt>
            <dd>
              {p.merchant.name}
              <br />
              <span className="muted small">{p.merchant.address}</span>
            </dd>
          </>
        )}
        <dt>취소·환불</dt>
        <dd>{p.refundPolicy}</dd>
        {p.notices && (
          <>
            <dt>유의사항</dt>
            <dd>{p.notices}</dd>
          </>
        )}
      </dl>
      {p.description && <p className="pad body">{p.description}</p>}
      <DetailBlocks blocks={p.detailBlocks} />
      <footer className="buy">
        {p.soldOut ? (
          <button className="btn wide" disabled>품절됐어요</button>
        ) : (
          <>
            <button className="btn ghost" onClick={buySelf}>나에게 구매</button>
            <button className="btn" onClick={() => nav(`/gift/new/${p.id}`)}>선물하기</button>
          </>
        )}
      </footer>
    </div>
  );
}
