import { useState } from "react";
import { useSearchParams } from "react-router-dom";
import { useProducts } from "@yeogi/api";
import { ProductCard } from "../components/ProductCard";
import { ErrorState, Loading } from "../components/States";

export function ProductListPage() {
  const [params, setParams] = useSearchParams();
  const category = params.get("category") ?? undefined;
  const q = params.get("q") ?? undefined;
  const [text, setText] = useState(q ?? "");
  const list = useProducts({ category, q });
  const items = list.data?.pages.flatMap((p) => p.items) ?? [];

  return (
    <>
      <header className="top">
        <form
          className="search-form"
          role="search"
          onSubmit={(e) => {
            e.preventDefault();
            const next = new URLSearchParams(params);
            if (text.trim()) next.set("q", text.trim());
            else next.delete("q");
            setParams(next);
          }}
        >
          <input value={text} onChange={(e) => setText(e.target.value)} placeholder="상품·브랜드 검색" aria-label="검색어" />
          <button className="btn small">검색</button>
        </form>
      </header>
      {list.isPending ? (
        <Loading />
      ) : list.isError ? (
        <ErrorState onRetry={() => list.refetch()} />
      ) : items.length === 0 ? (
        <div className="state">찾는 상품이 없어요. 다른 말로 검색해 보세요.</div>
      ) : (
        <div className="list">
          {items.map((p) => (
            <ProductCard key={p.id} p={p} wide />
          ))}
          {list.hasNextPage && (
            <button className="btn ghost" disabled={list.isFetchingNextPage} onClick={() => list.fetchNextPage()}>
              더 보기
            </button>
          )}
        </div>
      )}
    </>
  );
}
