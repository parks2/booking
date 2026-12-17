export function Loading() {
  return <div className="state" aria-busy="true">불러오는 중…</div>;
}

export function ErrorState({ onRetry }: { onRetry?: () => void }) {
  return (
    <div className="state">
      <p>잠시 연결이 원활하지 않아요.</p>
      {onRetry && (
        <button className="btn ghost" onClick={onRetry}>
          다시 시도
        </button>
      )}
    </div>
  );
}
