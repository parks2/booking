import { useState } from "react";
import { Link } from "react-router-dom";
import { imageUri, kindLabel, won, type ProductCard as Card } from "@yeogi/api";

/** 상품 사진. 주소가 없거나 못 읽으면(저장소·CDN 오류) 회색 슬롯 */
export function Thumb({ url, label, className, fallback = "사진" }: { url?: string | null; label: string; className?: string; fallback?: string }) {
  const src = imageUri(url);
  const [failed, setFailed] = useState<string | null>(null);
  return src && failed !== src ? (
    <img className={`thumb ${className ?? ""}`} src={src} alt={label} loading="lazy" onError={() => setFailed(src)} />
  ) : (
    <div className={`thumb placeholder ${className ?? ""}`} role="img" aria-label={label}>
      {fallback}
    </div>
  );
}

export function ProductCard({ p, wide }: { p: Card; wide?: boolean }) {
  return (
    <Link to={`/products/${p.id}`} className={wide ? "card wide" : "card"}>
      <Thumb url={p.imageUrl} label={p.name} />
      <div className="card-body">
        <span className="badge">
          쿠폰 · {kindLabel(p.kind)}
          {p.regionName ? ` · ${p.regionName}` : ""}
        </span>
        <strong className="card-title">{p.name}</strong>
        <span className="muted small">{p.brand}</span>
        <span className="price">
          {p.discountPercent > 0 && <em>{p.discountPercent}%</em>}
          {won(p.salePrice)}
        </span>
      </div>
    </Link>
  );
}
