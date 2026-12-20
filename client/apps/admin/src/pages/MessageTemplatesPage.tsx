import { useEffect, useState } from "react";
import { Link, useParams } from "react-router-dom";
import {
  MESSAGE_CHANNEL_LABELS,
  errorMessage,
  useMessageTemplate,
  useMessageTemplates,
  usePreviewMessageTemplate,
  useSaveMessageTemplate,
  type MessageTemplateInput,
} from "@yeogi/api";
import { useCan } from "../Shell";

/**
 * 메시지 템플릿 (BR-80): 발송에 쓰는 문구를 운영자가 등록·고친다.
 * 서버의 목록(코드)에 없는 템플릿은 만들 수 없고, 등록 안 된 코드는 "없음"으로 보인다.
 */
export function MessageTemplatesPage() {
  const list = useMessageTemplates();
  const missing = list.data?.filter((t) => t.missing).length ?? 0;
  return (
    <>
      <h1>메시지 템플릿</h1>
      <p className="muted">
        고객·가맹점에 보내는 알림톡·문자 문구예요. 고칠 때마다 판이 올라가고 법무 승인 기록이 함께 남아요.
        알림톡은 카카오 검수를 통과한 템플릿 ID와 같은 문구여야 해요.
      </p>
      {missing > 0 && <p className="err panel" role="alert">등록 안 된 템플릿 {missing}개 — 이 문구를 쓰는 발송은 실패해요.</p>}
      {list.isPending ? (
        <p className="muted">불러오는 중…</p>
      ) : list.isError ? (
        <p className="err">{errorMessage(list.error)}</p>
      ) : (
        <table aria-label="메시지 템플릿 목록">
          <thead><tr><th>코드</th><th>이름</th><th>받는 분</th><th>채널</th><th>판</th><th>상태</th></tr></thead>
          <tbody>
            {list.data.map((t) => (
              <tr key={t.code}>
                <td><Link to={`/message-templates/${encodeURIComponent(t.code)}`}>{t.code}</Link></td>
                <td>{t.name}{t.quietHours && <span className="muted small"> · 야간 보류</span>}</td>
                <td className="small">{t.recipient}</td>
                <td className="small">{t.channel ? MESSAGE_CHANNEL_LABELS[t.channel] ?? t.channel : "—"}</td>
                <td className="small">{t.version ?? "—"}</td>
                <td>
                  {t.missing ? <span className="badge danger">없음</span>
                    : t.active ? <span className="badge ok">사용</span>
                    : <span className="badge">멈춤</span>}
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
    </>
  );
}

const EMPTY: MessageTemplateInput = { channel: "alimtalk", kakaoTemplateId: "", body: "", fallbackBody: "", active: true, legalNote: "" };

export function MessageTemplatePage() {
  const { code = "" } = useParams();
  const canEdit = useCan("ops");
  const t = useMessageTemplate(code);
  const save = useSaveMessageTemplate(code);
  const preview = usePreviewMessageTemplate(code);
  const [form, setForm] = useState<MessageTemplateInput>(EMPTY);

  useEffect(() => {
    if (!t.data) return;
    setForm({
      channel: t.data.channel ?? "alimtalk",
      kakaoTemplateId: t.data.kakaoTemplateId ?? "",
      body: t.data.body ?? "",
      fallbackBody: t.data.fallbackBody ?? "",
      active: t.data.active ?? true,
      legalNote: "",
    });
  }, [t.data]);

  if (t.isPending) return <p className="muted">불러오는 중…</p>;
  if (t.isError) return <p className="err">{errorMessage(t.error)}</p>;
  const d = t.data;
  const set = (patch: Partial<MessageTemplateInput>) => setForm((f) => ({ ...f, ...patch }));
  const body = (): MessageTemplateInput => ({ ...form, kakaoTemplateId: form.kakaoTemplateId || null });

  return (
    <>
      <p><Link to="/message-templates">← 메시지 템플릿</Link></p>
      <h1>{d.code} · {d.name}</h1>
      <p className="muted">받는 분: {d.recipient}{d.quietHours && " · 밤 9시~아침 8시에는 아침까지 미뤄 보내요"}</p>
      {d.missing && <p className="err panel" role="alert">아직 등록 안 됐어요. 이 문구를 쓰는 발송은 실패해요.</p>}
      <div className="grid2">
        <form className="panel stack" aria-label="템플릿 편집"
          onSubmit={(e) => { e.preventDefault(); save.mutate(body()); }}>
          <label>채널
            <select value={form.channel} onChange={(e) => set({ channel: e.target.value })} disabled={!canEdit}>
              <option value="alimtalk">알림톡 (실패하면 문자)</option>
              <option value="sms">문자</option>
              <option value="mms">MMS (이미지 실패하면 단문)</option>
            </select>
          </label>
          {form.channel === "alimtalk" && (
            <label>카카오 템플릿 ID
              <input value={form.kakaoTemplateId ?? ""} onChange={(e) => set({ kakaoTemplateId: e.target.value })} maxLength={60} disabled={!canEdit} />
            </label>
          )}
          <label>본문
            <textarea rows={8} value={form.body} onChange={(e) => set({ body: e.target.value })} disabled={!canEdit} />
          </label>
          <label>{form.channel === "mms" ? "이미지 실패 때 단문" : "알림톡 실패 때 문자 (비우면 본문)"}
            <textarea rows={4} value={form.fallbackBody ?? ""} onChange={(e) => set({ fallbackBody: e.target.value })} disabled={!canEdit} />
          </label>
          <p className="small muted" style={{ margin: 0 }}>
            쓸 수 있는 변수: {d.vars.map((v) => <code key={v} style={{ marginRight: 6 }}>{`{${v}}`}</code>)}
          </p>
          <label className="row">
            <input type="checkbox" checked={form.active ?? true} onChange={(e) => set({ active: e.target.checked })} disabled={!canEdit} />
            사용 (끄면 이 문구로는 보내지 않아요)
          </label>
          {canEdit && (
            <>
              <label>법무 승인 기록
                <input value={form.legalNote ?? ""} onChange={(e) => set({ legalNote: e.target.value })} maxLength={200}
                  placeholder="예: 법무팀 검토 2027-01-05 #12" required />
              </label>
              <div className="row">
                <button type="button" className="btn" disabled={preview.isPending} onClick={() => preview.mutate(body())}>미리보기</button>
                <button className="btn primary" disabled={save.isPending}>저장 (판 올리기)</button>
              </div>
            </>
          )}
          {save.isError && <p className="err" role="alert">{errorMessage(save.error)}</p>}
          {save.isSuccess && <p className="ok-msg" role="status">{save.data.version}판으로 저장했어요</p>}
        </form>
        <div className="stack">
          <section className="panel stack" aria-label="미리보기">
            <h2>미리보기</h2>
            {preview.isError && <p className="err" role="alert">{errorMessage(preview.error)}</p>}
            {preview.data ? (
              <>
                <pre className="small" style={{ whiteSpace: "pre-wrap", margin: 0 }}>{preview.data.text}</pre>
                <p className="small muted" style={{ margin: 0 }}>{preview.data.bytes}바이트 · 문자로 보내면 {preview.data.smsKind.toUpperCase()}</p>
                {preview.data.fallback && (
                  <>
                    <h3 className="small">실패 때 문자</h3>
                    <pre className="small" style={{ whiteSpace: "pre-wrap", margin: 0 }}>{preview.data.fallback}</pre>
                    <p className="small muted" style={{ margin: 0 }}>{preview.data.fallbackBytes}바이트</p>
                  </>
                )}
              </>
            ) : <p className="muted small">예시 값으로 채운 문구를 보여 줘요.</p>}
          </section>
          <section className="panel stack" aria-label="바꾼 기록">
            <h2>바꾼 기록</h2>
            {d.versions.length === 0 ? <p className="muted small">아직 기록이 없어요.</p> : (
              <table>
                <thead><tr><th>판</th><th>채널</th><th>법무 승인</th><th>바꾼 사람</th></tr></thead>
                <tbody>
                  {d.versions.map((v) => (
                    <tr key={v.version} title={v.body}>
                      <td>{v.version}{!v.active && <span className="muted small"> (멈춤)</span>}</td>
                      <td className="small">{MESSAGE_CHANNEL_LABELS[v.channel] ?? v.channel}</td>
                      <td className="small">{v.legalNote}</td>
                      <td className="small muted">{v.changedBy} · {new Date(v.createdAt).toLocaleString("ko-KR")}</td>
                    </tr>
                  ))}
                </tbody>
              </table>
            )}
          </section>
        </div>
      </div>
    </>
  );
}
