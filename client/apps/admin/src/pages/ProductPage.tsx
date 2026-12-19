import { useRef } from "react";
import { Link, useParams } from "react-router-dom";
import { Img } from "../Img";
import { errorMessage, imageUri, kb, kstText, useAdminProduct, useProductMmsPreview, useUploadProductImage } from "@yeogi/api";
import { useCan } from "../Shell";
import { MODE } from "./ProductsPage";
import { DeliveryPanel } from "./DeliveryPanel";
import { DetailEditor } from "./DetailEditor";

/** 사진 한 칸: 현재 이미지 + 파일 고르기 → 바로 올리기 (서버가 형식·용량·크기를 검사) */
function ImageSlot({ productId, slot, title, hint, url }: { productId: string; slot: "main" | "mms"; title: string; hint: string; url?: string | null }) {
  const up = useUploadProductImage(productId, slot);
  const input = useRef<HTMLInputElement>(null);
  const canEdit = useCan("ops");
  const src = imageUri(url);
  return (
    <section className="panel stack" aria-label={title}>
      <h2>{title}</h2>
      <div className="image-box">
        <Img src={src} alt={title} empty={<div className="empty">없음</div>} />
        <div className="stack">
          <p className="muted small" style={{ margin: 0 }}>{hint}</p>
          <input ref={input} type="file" accept="image/jpeg,image/png,image/webp" hidden aria-label={`${title} 파일`}
            onChange={(e) => { const f = e.target.files?.[0]; if (f) up.mutate(f); e.target.value = ""; }} />
          <button className="btn" disabled={!canEdit || up.isPending} onClick={() => input.current?.click()}>
            {up.isPending ? "올리는 중…" : src ? "바꾸기" : "올리기"}
          </button>
          {up.isError && <p className="err" role="alert">{errorMessage(up.error)}</p>}
          {up.isSuccess && <p className="ok-msg" role="status">올렸어요 ({up.data.width}×{up.data.height}, {kb(up.data.bytes)})</p>}
        </div>
      </div>
    </section>
  );
}

const STATUS: Record<string, string> = { draft: "판매 전", on_sale: "판매 중", paused: "판매 중지", ended: "판매 종료" };

export function ProductPage() {
  const { id = "" } = useParams();
  const p = useAdminProduct(id);
  const preview = useProductMmsPreview(id);
  if (p.isPending) return <p className="muted">불러오는 중…</p>;
  if (p.isError) return <p className="err">상품을 찾을 수 없어요.</p>;
  const d = p.data;
  return (
    <>
      <p className="small"><Link to="/products">← 상품</Link></p>
      <h1>{d.name}</h1>
      <div className="grid2">
        <div className="stack">
          <section className="panel">
            <dl className="kv">
              <dt>브랜드</dt><dd>{d.brand}</dd>
              <dt>등록 경로</dt><dd>{d.source === "vendor" ? "벤더 상품" : "직접 계약 이용권"}</dd>
              <dt>상태</dt><dd>{STATUS[d.status] ?? d.status}</dd>
              <dt>상세 확인</dt>
              <dd>
                {d.detailDraft ? <span className="badge warn">초안 확인 대기</span>
                  : d.detailReviewedAt ? `${kstText(d.detailReviewedAt)}${d.detailReviewedBy ? ` · ${d.detailReviewedBy}` : ""}`
                  : <span className="badge warn">확인 필요</span>}
              </dd>
              <dt>발송 방식</dt><dd>{MODE[d.deliveryMode] ?? d.deliveryMode}</dd>
              <dt>바코드 템플릿</dt><dd>{d.mmsTemplateId ? <Link to={`/mms-templates/${d.mmsTemplateId}`}>{d.mmsTemplateName}</Link> : "—"}</dd>
            </dl>
          </section>
          <DeliveryPanel p={d} />
          <ImageSlot productId={id} slot="main" title="대표 이미지" hint="JPG·PNG·WebP, 2MB 이하, 가로 750px 이상. 목록·상세 첫 장" url={d.imageUrl} />
          <ImageSlot productId={id} slot="mms" title="MMS 합성용 업체 이미지" hint="바코드가 없는 상품 사진. 가로 320px 이상. 바코드 이미지 상단에 들어가요" url={d.mmsImageUrl} />
          <DetailEditor key={d.id} p={d} />
        </div>
        {d.deliveryMode === "mms_image" ? (
        <section className="panel stack sticky" aria-label="MMS 미리보기">
          <h2>바코드 문자 미리보기</h2>
          <p className="muted small" style={{ margin: 0 }}>저장된 발송 설정(게시된 템플릿 + 이 상품 값) + 샘플 쿠폰번호로 만든 이미지예요.</p>
          <button className="btn" disabled={preview.isPending} onClick={() => preview.mutate()}>
            {preview.isPending ? "만드는 중…" : "미리보기 만들기"}
          </button>
          {preview.isError && <p className="err" role="alert">{errorMessage(preview.error)}</p>}
          {preview.data && (
            <>
              <img className="preview-img" src={preview.data.preview.image} alt="MMS 이미지 미리보기" />
              <p className="muted small" style={{ margin: 0 }}>
                {preview.data.preview.width}×{preview.data.preview.height} · {kb(preview.data.preview.bytes)} · 템플릿 v{preview.data.templateVersion}
              </p>
              <h2 style={{ marginTop: 8 }}>이미지를 못 보낼 때 (SMS {preview.data.smsBytes}바이트)</h2>
              <pre className="sms">{preview.data.smsText}</pre>
            </>
          )}
        </section>
        ) : (
          <div />
        )}
      </div>
    </>
  );
}
