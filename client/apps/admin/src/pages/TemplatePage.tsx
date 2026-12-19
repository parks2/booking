import { useEffect, useRef, useState } from "react";
import { Link, useParams } from "react-router-dom";
import {
  addTextElement, draftLayout, ELEMENT_LABELS, errorMessage, isRequiredElement, kb, patchElement, PRESET_LABELS, removeElement,
  TEXT_VARIABLES, useAdminProducts, useMmsTemplate, useMmsVersions, usePreviewMmsTemplate, usePublishMmsTemplate,
  useRepublishMmsTemplate, useSaveMmsTemplate, useTestSendMmsTemplate, type LayoutElement, type MmsDraft,
} from "@yeogi/api";
import { useCan } from "../Shell";

function Num({ label, value, onChange }: { label: string; value?: number; onChange: (v: number) => void }) {
  return (
    <label className="field">
      {label}
      <input type="number" value={value ?? 0} onChange={(e) => onChange(Number(e.target.value))} />
    </label>
  );
}

function ElementEditor({ e, onChange, onRemove, readOnly }: { e: LayoutElement; onChange: (p: Partial<LayoutElement>) => void; onRemove: () => void; readOnly: boolean }) {
  const hasText = e.type === "text" || e.type === "coupon_code";
  return (
    <fieldset className="el" disabled={readOnly} style={{ margin: 0 }}>
      <div className="el-head">
        <span>{ELEMENT_LABELS[e.type]}{isRequiredElement(e.type) && <span className="muted small"> · 필수</span>}</span>
        {!isRequiredElement(e.type) && <button type="button" className="btn danger" onClick={onRemove}>빼기</button>}
      </div>
      {e.type === "text" && (
        <label className="field">
          문구 (값 넣기: {TEXT_VARIABLES.map(([k, v]) => `${k} ${v}`).join(", ")})
          <input value={e.value ?? ""} onChange={(x) => onChange({ value: x.target.value })} maxLength={60} />
        </label>
      )}
      <div className="row">
        <Num label="X" value={e.x} onChange={(x) => onChange({ x })} />
        <Num label="Y" value={e.y} onChange={(y) => onChange({ y })} />
        <Num label="가로" value={e.w} onChange={(w) => onChange({ w })} />
        <Num label="세로" value={e.h} onChange={(h) => onChange({ h })} />
        {hasText && <Num label="글자 크기" value={e.size} onChange={(size) => onChange({ size })} />}
        {e.type === "text" && <Num label="최소 크기" value={e.minSize ?? e.size} onChange={(minSize) => onChange({ minSize })} />}
        {(hasText || e.type === "rect") && (
          <label className="field">색<input type="color" value={e.color ?? "#1C1A17"} onChange={(x) => onChange({ color: x.target.value.toUpperCase() })} /></label>
        )}
        {hasText && (
          <label className="field">
            정렬
            <select value={e.align ?? (e.type === "coupon_code" ? "center" : "left")} onChange={(x) => onChange({ align: x.target.value as LayoutElement["align"] })}>
              <option value="left">왼쪽</option><option value="center">가운데</option><option value="right">오른쪽</option>
            </select>
          </label>
        )}
        {hasText && (
          <label className="field">굵게<input type="checkbox" checked={!!e.bold} onChange={(x) => onChange({ bold: x.target.checked })} /></label>
        )}
      </div>
    </fieldset>
  );
}

export function TemplatePage() {
  const { id = "" } = useParams();
  const t = useMmsTemplate(id);
  const versions = useMmsVersions(id);
  const save = useSaveMmsTemplate(id);
  const preview = usePreviewMmsTemplate(id);
  const testSend = useTestSendMmsTemplate(id);
  const publish = usePublishMmsTemplate(id);
  const republish = useRepublishMmsTemplate(id);
  const mmsProducts = useAdminProducts("", "mms_image", 1, 100);
  const canEdit = useCan("ops");
  const isSuper = useCan();

  const [draft, setDraft] = useState<MmsDraft | null>(null);
  const [name, setName] = useState("");
  const [dirty, setDirty] = useState(false);
  const [productId, setProductId] = useState("");
  const [phone, setPhone] = useState("");
  const [scanChecked, setScanChecked] = useState(false);
  const loadedFor = useRef<string | null>(null);

  // 서버 값으로 화면 초안 맞추기 (처음, 저장·게시·되돌리기 뒤)
  useEffect(() => {
    if (t.data && (loadedFor.current !== t.data.updatedAt)) {
      loadedFor.current = t.data.updatedAt;
      setDraft(t.data.draft);
      setName(t.data.name);
      setDirty(false);
    }
  }, [t.data]);

  // 고칠 때마다 0.5초 뒤 미리보기 (저장 전 초안으로, 같은 검사)
  const { mutate: runPreview } = preview;
  useEffect(() => {
    if (!draft) return;
    const h = setTimeout(() => runPreview({ draft, productId: productId || undefined }), 500);
    return () => clearTimeout(h);
  }, [draft, productId, runPreview]);

  if (t.isPending || !draft) return <p className="muted">불러오는 중…</p>;
  if (t.isError) return <p className="err">템플릿을 찾을 수 없어요.</p>;
  const d = t.data;
  const elements = draftLayout(draft).elements;
  const edit = (next: MmsDraft) => { setDraft(next); setDirty(true); };

  return (
    <>
      <p className="small"><Link to="/mms-templates">← 바코드 이미지 생성기</Link></p>
      <div className="toolbar">
        <input value={name} onChange={(e) => { setName(e.target.value); setDirty(true); }} aria-label="템플릿 이름" disabled={!canEdit} style={{ fontSize: 18, fontWeight: 700, width: 320 }} />
        <span className={`badge ${d.status === "published" ? "ok" : ""}`}>{d.publishedVersion ? `게시 v${d.publishedVersion}` : "게시 전"}</span>
        {(dirty || d.draftChanged) && <span className="badge warn">{dirty ? "저장 안 됨" : "게시 안 된 변경 있음"}</span>}
      </div>
      <div className="editor">
        <div className="stack">
          <section className="panel row" aria-label="기본 설정">
            <label className="field">기본 틀<input value={PRESET_LABELS[draft.preset] ?? draft.preset} disabled /></label>
            <label className="field">
              바코드 형식
              <select value={draft.barcodeFormat} disabled={!canEdit} onChange={(e) => edit({ ...draft, barcodeFormat: e.target.value })}>
                <option value="code128">CODE128</option><option value="qr">QR</option>
              </select>
            </label>
            <label className="field">배경색<input type="color" disabled={!canEdit} value={draftLayout(draft).background ?? "#FFFFFF"}
              onChange={(e) => edit({ ...draft, layout: { ...draftLayout(draft), background: e.target.value.toUpperCase() } as unknown as MmsDraft["layout"] })} /></label>
            <span className="muted small">이미지 {draft.canvasW}×{draft.canvasH}</span>
          </section>
          {elements.map((e, i) => (
            <ElementEditor key={i} e={e} readOnly={!canEdit} onChange={(p) => edit(patchElement(draft, i, p))} onRemove={() => edit(removeElement(draft, i))} />
          ))}
          {canEdit && <button className="btn" onClick={() => edit(addTextElement(draft))}>문구 더하기</button>}
          {canEdit && (
            <div className="row">
              <button className="btn primary" disabled={!dirty || save.isPending} onClick={() => save.mutate({ name, draft })}>
                {save.isPending ? "저장 중…" : "초안 저장"}
              </button>
              {save.isError && <p className="err" role="alert">{errorMessage(save.error)}</p>}
              {save.isSuccess && !dirty && <p className="ok-msg" role="status">저장했어요</p>}
            </div>
          )}

          <section className="panel stack" aria-label="게시">
            <h2>테스트 발송 · 게시</h2>
            <p className="muted small" style={{ margin: 0 }}>저장한 초안을 샘플 쿠폰번호로 보내 매장 스캐너로 읽히는지 확인한 뒤 게시해요. 게시는 관리자만 할 수 있어요.</p>
            <div className="row">
              <input type="tel" placeholder="운영자 휴대폰 번호" value={phone} onChange={(e) => setPhone(e.target.value)} aria-label="테스트 받을 번호" />
              <button className="btn" disabled={!canEdit || dirty || !phone || testSend.isPending} onClick={() => testSend.mutate({ phone, productId: productId || undefined })}>
                {testSend.isPending ? "보내는 중…" : "테스트 발송"}
              </button>
              {dirty && <span className="muted small">먼저 저장해 주세요</span>}
            </div>
            {testSend.isError && <p className="err" role="alert">{errorMessage(testSend.error)}</p>}
            {testSend.isSuccess && <p className="ok-msg" role="status">{testSend.data.toMasked}로 보냈어요 ({kb(testSend.data.bytes)})</p>}
            <label className="row small">
              <input type="checkbox" checked={scanChecked} onChange={(e) => setScanChecked(e.target.checked)} />
              미리보기와 테스트 발송 이미지를 스캐너로 읽어 쿠폰번호가 맞는 것을 확인했어요
            </label>
            <div className="row">
              <button className="btn primary" disabled={!isSuper || dirty || !scanChecked || !d.draftChanged || publish.isPending}
                onClick={() => publish.mutate(scanChecked, { onSuccess: () => setScanChecked(false) })}>
                {publish.isPending ? "게시 중…" : d.draftChanged ? `v${(versions.data?.[0]?.version ?? 0) + 1}로 게시` : "게시본과 같아요"}
              </button>
              {!isSuper && <span className="muted small">관리자만 게시할 수 있어요</span>}
            </div>
            {publish.isError && <p className="err" role="alert">{errorMessage(publish.error)}</p>}
          </section>

          <section className="panel stack" aria-label="버전">
            <h2>게시 버전</h2>
            {versions.data?.length ? (
              <table>
                <thead><tr><th>버전</th><th>형식</th><th>게시</th><th /></tr></thead>
                <tbody>
                  {versions.data.map((v) => (
                    <tr key={v.version}>
                      <td>v{v.version} {v.current && <span className="badge ok">발송 중</span>}</td>
                      <td>{v.barcodeFormat.toUpperCase()}</td>
                      <td className="small">{new Date(v.publishedAt).toLocaleString("ko-KR")} · {v.publishedBy}</td>
                      <td>{!v.current && isSuper && (
                        <button className="btn" disabled={republish.isPending}
                          onClick={() => { if (confirm(`v${v.version}을 다시 게시할까요? 초안도 그 버전으로 바뀌어요.`)) republish.mutate(v.version); }}>
                          되돌리기
                        </button>
                      )}</td>
                    </tr>
                  ))}
                </tbody>
              </table>
            ) : (
              <p className="muted small">아직 게시한 버전이 없어요.</p>
            )}
            {republish.isError && <p className="err" role="alert">{errorMessage(republish.error)}</p>}
          </section>
        </div>

        <section className="panel stack sticky" aria-label="미리보기">
          <h2>미리보기</h2>
          <label className="field">
            상품 값으로 보기
            <select value={productId} onChange={(e) => setProductId(e.target.value)}>
              <option value="">샘플 값</option>
              {mmsProducts.data?.items.map((p) => <option key={p.id} value={p.id}>{p.name}</option>)}
            </select>
          </label>
          {preview.isError ? (
            <p className="err" role="alert">{errorMessage(preview.error)}</p>
          ) : preview.data ? (
            <>
              <img className="preview-img" src={preview.data.image} alt="바코드 이미지 미리보기" style={{ opacity: preview.isPending ? 0.6 : 1 }} />
              <p className="muted small" style={{ margin: 0 }}>{preview.data.width}×{preview.data.height} · {kb(preview.data.bytes)} · 품질 {preview.data.quality} · 샘플 번호 {preview.data.code}</p>
            </>
          ) : (
            <p className="muted">만드는 중…</p>
          )}
        </section>
      </div>
    </>
  );
}
