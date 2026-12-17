import { Link } from "react-router-dom";
import { imageUri, kindLabel, won, type ProductCard as Card } from "@yeogi/api";

export function Thumb({ url, label, className }: { url?: string | null; label: string; className?: string }) {
  const src = imageUri(url);
  return src ? (
    <img className={`thumb ${className ?? ""}`} src={src} alt={label} />
  ) : (
    <div className={`thumb placeholder ${className ?? ""}`} role="img" aria-label={label}>
      사진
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
