import { useNavigate, useParams } from "react-router-dom";
import { kindLabel, useProduct, won } from "@yeogi/api";
import { Thumb } from "../components/ProductCard";
import { ErrorState, Loading } from "../components/States";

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
  return (
    <div className="screen detail">
      <header className="bar">
        <button className="back" onClick={() => nav(-1)} aria-label="뒤로">‹</button>
        <span>쿠폰 상품 상세</span>
      </header>
      <Thumb url={p.imageUrl} label={`${p.name} 대표 사진`} className="hero" />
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
      <footer className="buy">
        {p.soldOut ? (
          <button className="btn wide" disabled>품절됐어요</button>
        ) : (
          <>
            <button className="btn ghost" onClick={() => alert("주문은 다음 스프린트(S2)에서 연결돼요")}>나에게 구매</button>
            <button className="btn" onClick={() => alert("주문은 다음 스프린트(S2)에서 연결돼요")}>선물하기</button>
          </>
        )}
      </footer>
    </div>
  );
}
