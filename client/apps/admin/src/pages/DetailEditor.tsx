import { useEffect, useRef, useState } from "react";
import {
  blocksForSave,
  errorMessage,
  imageUri,
  kstText,
  useAdminMe,
  useProductDetailReview,
  moveItem,
  richLines,
  useSaveProductDetail,
  useUploadProductImage,
  type AdminProduct,
  type DetailBlockView,
} from "@yeogi/api";
import { Img } from "../Img";
import { useCan } from "../Shell";

type GalleryItem = { key: string; url: string };

/** 파일 고르기 버튼 → 바로 올리기 */
function UploadButton({ productId, slot, label, onDone, disabled }: {
  productId: string; slot: "gallery" | "detail"; label: string; disabled?: boolean;
  onDone: (u: { key: string; url: string }) => void;
}) {
  const up = useUploadProductImage(productId, slot);
  const input = useRef<HTMLInputElement>(null);
  return (
    <span className="row">
      <input ref={input} type="file" accept="image/jpeg,image/png,image/webp" hidden aria-label={`${label} 파일`}
        onChange={(e) => {
          const f = e.target.files?.[0];
          if (f) up.mutate(f, { onSuccess: (u) => onDone({ key: u.key, url: u.url }) });
          e.target.value = "";
        }} />
      <button type="button" className="btn" disabled={disabled || up.isPending} onClick={() => input.current?.click()}>
        {up.isPending ? "올리는 중…" : label}
      </button>
      {up.isError && <span className="err small" role="alert">{errorMessage(up.error)}</span>}
    </span>
  );
}

function MoveButtons({ i, n, onMove, onRemove, what }: { i: number; n: number; onMove: (d: -1 | 1) => void; onRemove: () => void; what: string }) {
  return (
    <span className="row" style={{ gap: 4 }}>
      <button type="button" className="btn icon" disabled={i === 0} onClick={() => onMove(-1)} aria-label={`${what} 위로`}>↑</button>
      <button type="button" className="btn icon" disabled={i === n - 1} onClick={() => onMove(1)} aria-label={`${what} 아래로`}>↓</button>
      <button type="button" className="btn danger" onClick={onRemove} aria-label={`${what} 빼기`}>빼기</button>
    </span>
  );
}

const BLOCK_LABEL: Record<string, string> = { image: "이미지", text: "글", notice: "안내 상자" };

/** 글 블록 화면 (쇼핑몰과 같은 규칙: 굵게·목록만) */
export function RichText({ text }: { text: string }) {
  const lines = richLines(text);
  return (
    <div className="rich">
      {lines.map((l, i) => {
        const body = l.parts.map((p, j) => (p.bold ? <strong key={j}>{p.text}</strong> : <span key={j}>{p.text}</span>));
        return l.list ? <p key={i} className="li">• {body}</p> : <p key={i}>{body}</p>;
      })}
    </div>
  );
}

/**
 * 확인 패널 (BR-76·77): 초안이 있으면 초안을, 없으면 지금 상세를 모바일 미리보기로 보고 확인·반려한다.
 * 마지막으로 고친 사람은 확인·반려할 수 없다(서버도 막는다).
 */
function ReviewPanel({ p }: { p: AdminProduct }) {
  const canEdit = useCan("ops");
  const me = useAdminMe();
  const { review, reject, discard } = useProductDetailReview(p.id);
  const [reason, setReason] = useState("");
  const [rejecting, setRejecting] = useState(false);
  const d = p.detailDraft;
  if (!d && p.detailReviewedAt) return null;
  const editor = d ? d.savedBy : p.detailEditedBy;
  const mine = !!editor && editor === me.data?.email;
  const err = review.error ?? reject.error ?? discard.error;
  return (
    <section className="panel stack" aria-label="상세 확인">
      <div className="row" style={{ justifyContent: "space-between" }}>
        <h2 style={{ margin: 0 }}>{d ? "확인을 기다리는 상세 초안" : "상세 미리보기 확인"}</h2>
        <span className={`badge ${d?.rejectedReason ? "danger" : "warn"}`}>{d?.rejectedReason ? "반려됨" : "확인 필요"}</span>
      </div>
      <p className="muted small" style={{ margin: 0 }}>
        {d
          ? `${d.savedBy ?? "알 수 없음"} · ${kstText(d.savedAt)} 저장. 확인하면 고객 화면에 바로 반영돼요. 그 전까지 고객은 지금 상세를 봐요.`
          : `${editor ?? "누군가"}가 고친 상세예요. 확인해야 판매를 시작할 수 있어요.`}
      </p>
      {d?.rejectedReason && (
        <p className="err" role="alert">반려 사유 ({d.rejectedBy}): {d.rejectedReason}</p>
      )}
      <DetailPreview gallery={d ? d.gallery : p.gallery} blocks={d ? d.detailBlocks : p.detailBlocks} />
      {canEdit && (
        <>
          <div className="row">
            <button className="btn primary" disabled={mine || review.isPending} onClick={() => review.mutate(d?.savedAt ?? null)}>
              {review.isPending ? "반영 중…" : d ? "확인하고 반영" : "확인했어요"}
            </button>
            {d && !rejecting && (
              <button className="btn" disabled={mine} onClick={() => setRejecting(true)}>반려</button>
            )}
            {d && (
              <button className="btn danger" disabled={discard.isPending} onClick={() => {
                if (confirm("초안을 버릴까요? 초안에만 있던 사진도 지워져요.")) discard.mutate();
              }}>초안 버리기</button>
            )}
          </div>
          {mine && <p className="muted small" style={{ margin: 0 }}>직접 고친 상세는 다른 운영자가 확인해야 해요.</p>}
          {rejecting && d && (
            <div className="row">
              <label className="field" style={{ flex: 1 }}>
                반려 사유 (200자)
                <input value={reason} maxLength={200} onChange={(e) => setReason(e.target.value)} placeholder="예: 안전 안내를 첫 블록으로" />
              </label>
              <button className="btn danger" disabled={!reason.trim() || reject.isPending}
                onClick={() => reject.mutate({ draftAt: d.savedAt, reason }, { onSuccess: () => { setRejecting(false); setReason(""); } })}>
                반려하기
              </button>
              <button className="btn" onClick={() => setRejecting(false)}>취소</button>
            </div>
          )}
        </>
      )}
      {err && <p className="err" role="alert">{errorMessage(err)}</p>}
    </section>
  );
}

/**
 * 추가 이미지(순서·빼기·더하기)와 상세 블록(이미지·글·안내 상자) 편집 (F-813, BR-77·78).
 * 새 이미지는 고르는 즉시 올라가고, 구성은 저장해야 상품에 붙는다. 판매 중 상품은 초안으로 저장되고
 * 다른 운영자가 확인해야 고객 화면에 반영된다. 판매 전 상품은 바로 반영되고 다시 확인해야 판매할 수 있다.
 */
export function DetailEditor({ p }: { p: AdminProduct }) {
  const canEdit = useCan("ops");
  const save = useSaveProductDetail(p.id);
  // 고치는 대상: 초안이 있으면 초안, 없으면 고객 화면 상세
  const base = p.detailDraft ?? { gallery: p.gallery, detailBlocks: p.detailBlocks };
  const onSale = p.status === "on_sale";
  const [gallery, setGallery] = useState<GalleryItem[]>(base.gallery);
  const [blocks, setBlocks] = useState<DetailBlockView[]>(base.detailBlocks);
  const [dirty, setDirty] = useState(false);

  // 저장·확인·다른 화면에서 바뀌면 서버 값으로 (고치는 중이면 그대로)
  const serverKey = JSON.stringify([base.gallery, base.detailBlocks]);
  useEffect(() => {
    if (!dirty) {
      setGallery(base.gallery);
      setBlocks(base.detailBlocks);
    }
  }, [serverKey]); // eslint-disable-line react-hooks/exhaustive-deps

  const edit = <T,>(setter: (f: (v: T) => T) => void) => (f: (v: T) => T) => {
    setter(f);
    setDirty(true);
  };
  const editGallery = edit<GalleryItem[]>(setGallery);
  const editBlocks = edit<DetailBlockView[]>(setBlocks);
  const patchBlock = (i: number, patch: Partial<DetailBlockView>) =>
    editBlocks((bs) => bs.map((b, j) => (j === i ? { ...b, ...patch } : b)));
  const missingAlt = blocks.findIndex((b) => b.type === "image" && !(b.alt ?? "").trim());

  return (
    <>
    <ReviewPanel p={p} />
    <section className="panel stack" aria-label="사진·상세">
      <div className="row" style={{ justifyContent: "space-between" }}>
        <h2 style={{ margin: 0 }}>추가 이미지 · 상세 블록{p.detailDraft ? " (초안)" : ""}</h2>
        {dirty && <span className="badge warn">저장 안 됨</span>}
      </div>
      {onSale && (
        <p className="muted small" style={{ margin: 0 }} role="note">
          판매 중인 상품이에요. 저장하면 초안이 되고, 다른 운영자가 미리보기로 확인해야 고객 화면에 반영돼요.
        </p>
      )}

      <h3>추가 이미지 ({gallery.length}/10)</h3>
      <p className="muted small" style={{ margin: 0 }}>상세 화면에서 대표 이미지 다음에 넘겨 보는 사진이에요. 가로 750px 이상.</p>
      <ol className="gallery-edit" aria-label="추가 이미지 목록">
        {gallery.map((g, i) => (
          <li key={g.key}>
            <Img className="gthumb" src={imageUri(g.url)} alt={`추가 이미지 ${i + 1}`} />
            <span className="small muted">{i + 1}</span>
            {canEdit && (
              <MoveButtons i={i} n={gallery.length} what={`추가 이미지 ${i + 1}`}
                onMove={(d) => editGallery((gs) => moveItem(gs, i, d))}
                onRemove={() => editGallery((gs) => gs.filter((_, j) => j !== i))} />
            )}
          </li>
        ))}
      </ol>
      {canEdit && (
        <UploadButton productId={p.id} slot="gallery" label="추가 이미지 올리기" disabled={gallery.length >= 10}
          onDone={(u) => editGallery((gs) => [...gs, u])} />
      )}

      <h3>상세 블록 ({blocks.length}/30)</h3>
      <p className="muted small" style={{ margin: 0 }}>
        글은 <code>**굵게**</code>와 <code>- 목록</code>만 돼요. 링크·HTML은 넣을 수 없어요. 이미지는 대체 텍스트(이미지 설명)가 꼭 있어야 해요.
      </p>
      {blocks.length === 0 && <p className="muted">아직 블록이 없어요.</p>}
      {blocks.map((b, i) => (
        <fieldset key={i} className="el" disabled={!canEdit} aria-label={`블록 ${i + 1} ${BLOCK_LABEL[b.type]}`}>
          <div className="el-head">
            <span>{i + 1}. {BLOCK_LABEL[b.type] ?? b.type}</span>
            <MoveButtons i={i} n={blocks.length} what={`블록 ${i + 1}`}
              onMove={(d) => editBlocks((bs) => moveItem(bs, i, d))}
              onRemove={() => editBlocks((bs) => bs.filter((_, j) => j !== i))} />
          </div>
          {b.type === "image" && (
            <div className="row" style={{ alignItems: "flex-start" }}>
              <Img className="gthumb" src={imageUri(b.url)} alt={b.alt ?? ""} />
              <label className="field" style={{ flex: 1 }}>
                대체 텍스트 (필수, 100자)
                <input value={b.alt ?? ""} maxLength={100} onChange={(e) => patchBlock(i, { alt: e.target.value })}
                  placeholder="예: 강사가 보드 위 자세를 알려 주는 모습" />
              </label>
            </div>
          )}
          {b.type === "notice" && (
            <label className="field">
              제목 (선택)
              <input value={b.title ?? ""} maxLength={40} onChange={(e) => patchBlock(i, { title: e.target.value })} />
            </label>
          )}
          {(b.type === "text" || b.type === "notice") && (
            <label className="field">
              내용
              <textarea rows={b.type === "text" ? 5 : 3} maxLength={b.type === "text" ? 2000 : 500} value={b.text ?? ""}
                onChange={(e) => patchBlock(i, { text: e.target.value })} />
            </label>
          )}
        </fieldset>
      ))}
      {canEdit && (
        <div className="row">
          <button type="button" className="btn" disabled={blocks.length >= 30} onClick={() => editBlocks((bs) => [...bs, { type: "text", text: "" }])}>글 더하기</button>
          <button type="button" className="btn" disabled={blocks.length >= 30} onClick={() => editBlocks((bs) => [...bs, { type: "notice", title: "", text: "" }])}>안내 상자 더하기</button>
          <UploadButton productId={p.id} slot="detail" label="이미지 블록 올리기" disabled={blocks.length >= 30}
            onDone={(u) => editBlocks((bs) => [...bs, { type: "image", key: u.key, url: u.url, alt: "" }])} />
        </div>
      )}

      {canEdit && (
        <div className="row">
          <button className="btn primary" disabled={!dirty || save.isPending || missingAlt >= 0}
            onClick={() =>
              save.mutate(
                { gallery: gallery.map((g) => g.key), detailBlocks: blocksForSave(blocks) },
                {
                  onSuccess: (np) => {
                    const nb = np.detailDraft ?? np;
                    setDirty(false);
                    setGallery(nb.gallery);
                    setBlocks(nb.detailBlocks);
                  },
                },
              )
            }>
            {save.isPending ? "저장 중…" : onSale ? "초안 저장" : "상세 저장"}
          </button>
          {dirty && (
            <button className="btn" onClick={() => { setGallery(base.gallery); setBlocks(base.detailBlocks); setDirty(false); }}>
              되돌리기
            </button>
          )}
          {missingAlt >= 0 && <span className="muted small">{missingAlt + 1}번째 이미지에 대체 텍스트를 적어 주세요</span>}
          {save.isSuccess && !dirty && (
            <span className="ok-msg small" role="status">
              {save.data.detailDraft ? "초안으로 저장했어요. 다른 운영자의 확인을 기다려요" : "저장했어요"}
            </span>
          )}
        </div>
      )}
      {save.isError && <p className="err" role="alert">{errorMessage(save.error)}</p>}
      <details>
        <summary className="small">고객 화면 미리보기 (저장 전 내용 포함)</summary>
        <DetailPreview gallery={gallery} blocks={blocks} />
      </details>
    </section>
    </>
  );
}

/** 고객 상세 화면 미리보기 (추가 이미지 → 상세 블록 순서) */
export function DetailPreview({ gallery, blocks }: { gallery: GalleryItem[]; blocks: DetailBlockView[] }) {
  return (
    <div className="phone-preview" aria-label="상세 미리보기">
      {gallery.length > 0 && (
        <div className="strip">
          {gallery.map((g, i) => <Img key={g.key} src={imageUri(g.url)} alt={`추가 이미지 ${i + 1}`} />)}
        </div>
      )}
      {blocks.map((b, i) =>
        b.type === "image" ? (
          <Img key={i} className="block-img" src={imageUri(b.url)} alt={b.alt ?? ""} />
        ) : b.type === "notice" ? (
          <div key={i} className="notice">
            {b.title && <strong>{b.title}</strong>}
            <RichText text={b.text ?? ""} />
          </div>
        ) : (
          <RichText key={i} text={b.text ?? ""} />
        ),
      )}
      {gallery.length === 0 && blocks.length === 0 && <p className="muted small">추가 이미지·상세 블록이 없어요.</p>}
    </div>
  );
}
