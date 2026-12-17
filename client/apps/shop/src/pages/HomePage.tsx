import { Link } from "react-router-dom";
import { useHome } from "@yeogi/api";
import { ProductCard } from "../components/ProductCard";
import { ErrorState, Loading } from "../components/States";

export function HomePage() {
  const home = useHome();
  return (
    <>
      <header className="top">
        <h1 className="logo">여기선물</h1>
        <Link to="/products" className="search">상품·지역 검색</Link>
      </header>
      {home.isPending ? (
        <Loading />
      ) : home.isError ? (
        <ErrorState onRetry={() => home.refetch()} />
      ) : (
        <>
          <nav className="chips" aria-label="카테고리">
            <Link className="chip" to="/booking">숙소</Link>
            <Link className="chip" to="/booking">렌터카</Link>
            {home.data.categories.map((c) => (
              <Link key={c.code} className="chip" to={`/products?category=${c.code}`}>
                {c.name}
              </Link>
            ))}
          </nav>
          {home.data.curations.map((c) => (
            <section key={c.code} className="section">
              <div className="section-head">
                <h2>{c.title}</h2>
              </div>
              <div className="rail">
                {c.items.map((p) => (
                  <ProductCard key={p.id} p={p} />
                ))}
              </div>
            </section>
          ))}
        </>
      )}
    </>
  );
}
