import { useState, type FormEvent } from "react";
import { Link, useNavigate } from "react-router-dom";
import { errorMessage, PRESET_LABELS, useCreateMmsTemplate, useMmsTemplates } from "@yeogi/api";
import { useCan } from "../Shell";

const STATUS: Record<string, string> = { draft: "초안", published: "게시", archived: "보관" };

export function TemplatesPage() {
  const list = useMmsTemplates();
  const create = useCreateMmsTemplate();
  const nav = useNavigate();
  const canEdit = useCan("ops");
  const [name, setName] = useState("");
  const [preset, setPreset] = useState("image_top");
  const [format, setFormat] = useState("code128");

  function submit(e: FormEvent) {
    e.preventDefault();
    create.mutate({ name, preset, barcodeFormat: format }, { onSuccess: (d) => nav(`/mms-templates/${d.id}`) });
  }

  return (
    <>
      <h1>바코드 이미지 생성기</h1>
      <p className="muted">쿠폰번호로 만든 바코드에 상품 이미지·문구를 얹은 MMS 이미지 틀이에요. 게시한 버전으로만 발송해요.</p>
      {canEdit && (
        <form className="panel toolbar" onSubmit={submit} aria-label="새 템플릿">
          <input placeholder="템플릿 이름" value={name} onChange={(e) => setName(e.target.value)} required maxLength={40} aria-label="템플릿 이름" />
          <select value={preset} onChange={(e) => setPreset(e.target.value)} aria-label="기본 틀">
            {Object.entries(PRESET_LABELS).map(([k, v]) => <option key={k} value={k}>{v}</option>)}
          </select>
          <select value={format} onChange={(e) => setFormat(e.target.value)} aria-label="바코드 형식">
            <option value="code128">CODE128</option>
            <option value="qr">QR</option>
          </select>
          <button className="btn primary" disabled={create.isPending}>새 템플릿</button>
          {create.isError && <p className="err" role="alert">{errorMessage(create.error)}</p>}
        </form>
      )}
      <div style={{ height: 16 }} />
      {list.isPending ? (
        <p className="muted">불러오는 중…</p>
      ) : list.isError ? (
        <p className="err">목록을 불러오지 못했어요.</p>
      ) : (
        <table>
          <thead><tr><th>이름</th><th>상태</th><th>게시 버전</th><th>쓰는 상품</th><th>수정</th></tr></thead>
          <tbody>
            {list.data.map((t) => (
              <tr key={t.id}>
                <td><Link to={`/mms-templates/${t.id}`}><strong>{t.name}</strong></Link></td>
                <td><span className={`badge ${t.status === "published" ? "ok" : ""}`}>{STATUS[t.status] ?? t.status}</span></td>
                <td>{t.publishedVersion ? `v${t.publishedVersion}` : "—"}</td>
                <td>{t.productCount}개</td>
                <td className="muted small">{new Date(t.updatedAt).toLocaleString("ko-KR")}</td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
    </>
  );
}
