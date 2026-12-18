import { richLines, type ProductDetail } from "@yeogi/api";
import { Thumb } from "./ProductCard";

/** 글 블록: 굵게·목록만 (HTML을 쓰지 않는다) */
function Rich({ text }: { text: string }) {
  return (
    <div className="rich">
      {richLines(text).map((l, i) => {
        const body = l.parts.map((p, j) => (p.bold ? <strong key={j}>{p.text}</strong> : <span key={j}>{p.text}</span>));
        return l.list ? <p key={i} className="li">• {body}</p> : <p key={i}>{body}</p>;
      })}
    </div>
  );
}

/** 대표 이미지 다음에 넘겨 보는 추가 이미지 */
export function Gallery({ urls, name }: { urls: string[]; name: string }) {
  if (urls.length === 0) return null;
  return (
    <div className="gallery" aria-label="추가 사진">
      {urls.map((u, i) => <Thumb key={u} url={u} label={`${name} 사진 ${i + 2}`} />)}
    </div>
  );
}

/** 상품 상세 블록 (이미지·글·안내 상자, BR-78) */
export function DetailBlocks({ blocks }: { blocks: ProductDetail["detailBlocks"] }) {
  if (blocks.length === 0) return null;
  return (
    <section className="detail-blocks" aria-label="상품 상세">
      {blocks.map((b, i) =>
        b.type === "image" ? (
          <Thumb key={i} url={b.url} label={b.alt ?? ""} className="block-img" fallback="" />
        ) : b.type === "notice" ? (
          <div key={i} className="notice-box">
            {b.title && <strong>{b.title}</strong>}
            <Rich text={b.text ?? ""} />
          </div>
        ) : (
          <Rich key={i} text={b.text ?? ""} />
        ),
      )}
    </section>
  );
}
