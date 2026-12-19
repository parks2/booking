/** 목록 아래 쪽 이동: 이전 · n / m 쪽 · 다음 (서버 `page`·`size`·`total`) */
export function Pager({ data, onPage }: { data?: { page: number; size: number; total: number }; onPage: (page: number) => void }) {
  if (!data) return null;
  // 마지막 쪽을 넘으면 서버가 total 0을 준다 → 첫 쪽으로 돌아갈 버튼만
  if (data.total === 0) {
    return data.page > 1 ? (
      <nav className="pager" aria-label="쪽 이동">
        <button className="btn" onClick={() => onPage(1)}>첫 쪽으로</button>
      </nav>
    ) : null;
  }
  const pages = Math.max(1, Math.ceil(data.total / data.size));
  if (pages <= 1 && data.page <= 1) return <p className="muted small">총 {data.total.toLocaleString()}건</p>;
  return (
    <nav className="pager" aria-label="쪽 이동">
      <button className="btn" disabled={data.page <= 1} onClick={() => onPage(data.page - 1)}>이전</button>
      <span className="small">
        {data.page} / {pages} 쪽 · 총 {data.total.toLocaleString()}건
      </span>
      <button className="btn" disabled={data.page >= pages} onClick={() => onPage(data.page + 1)}>다음</button>
    </nav>
  );
}

/** 주소의 `page` (1부터) */
export function pageOf(sp: URLSearchParams): number {
  const n = Number(sp.get("page"));
  return Number.isInteger(n) && n > 1 ? n : 1;
}
