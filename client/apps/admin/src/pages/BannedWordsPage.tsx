import { useState } from "react";
import { errorMessage, useAddBannedWord, useBannedWords, useCheckBannedWords, useRemoveBannedWord } from "@yeogi/api";
import { useCan } from "../Shell";

/**
 * 금칙어 (BR-30·78): 등록하면 바로 메시지 카드·상품 상세·발송 문구·바코드 템플릿 고정 문구에 적용된다.
 * 띄어쓰기·기호·대소문자는 무시하고 "들어 있는지"로 본다.
 */
export function BannedWordsPage() {
  const canEdit = useCan("ops");
  const list = useBannedWords();
  const add = useAddBannedWord();
  const remove = useRemoveBannedWord();
  const check = useCheckBannedWords();
  const [word, setWord] = useState("");
  const [note, setNote] = useState("");
  const [sample, setSample] = useState("");

  return (
    <>
      <h1>금칙어</h1>
      <p className="muted">
        메시지 카드, 상품 상세 블록, 발송 문구(제휴 상품명·사용처), 바코드 템플릿 고정 문구에 적용돼요. 띄어쓰기·기호·대소문자는 무시하고 비교해요.
        고객에게는 어떤 말이 걸렸는지 알려 주지 않아요.
      </p>
      <div className="grid2">
        <div className="stack">
          {canEdit && (
            <form className="panel row" aria-label="금칙어 등록"
              onSubmit={(e) => {
                e.preventDefault();
                add.mutate({ word, note: note || null }, { onSuccess: () => { setWord(""); setNote(""); } });
              }}>
              <input value={word} onChange={(e) => setWord(e.target.value)} placeholder="금칙어 (2~30자)" maxLength={30} required aria-label="금칙어" />
              <input value={note} onChange={(e) => setNote(e.target.value)} placeholder="등록 이유 (선택)" maxLength={100} aria-label="등록 이유" style={{ flex: 1 }} />
              <button className="btn primary" disabled={add.isPending}>등록</button>
              {add.isError && <p className="err" role="alert" style={{ width: "100%" }}>{errorMessage(add.error)}</p>}
            </form>
          )}
          {list.isPending ? (
            <p className="muted">불러오는 중…</p>
          ) : list.isError ? (
            <p className="err">{errorMessage(list.error)}</p>
          ) : list.data.length === 0 ? (
            <p className="muted panel">등록한 금칙어가 없어요.</p>
          ) : (
            <table aria-label="금칙어 목록">
              <thead><tr><th>금칙어</th><th>이유</th><th>등록</th><th /></tr></thead>
              <tbody>
                {list.data.map((w) => (
                  <tr key={w.id}>
                    <td><strong>{w.word}</strong></td>
                    <td className="small">{w.note ?? <span className="muted">—</span>}</td>
                    <td className="small muted">{new Date(w.createdAt).toLocaleDateString("ko-KR")} · {w.createdBy}</td>
                    <td>
                      {canEdit && (
                        <button className="btn danger" disabled={remove.isPending} aria-label={`${w.word} 지우기`}
                          onClick={() => { if (confirm(`'${w.word}'를 지울까요? 바로 쓸 수 있게 돼요.`)) remove.mutate(w.id); }}>
                          지우기
                        </button>
                      )}
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          )}
          {remove.isError && <p className="err" role="alert">{errorMessage(remove.error)}</p>}
        </div>
        <section className="panel stack" aria-label="문구 확인">
          <h2>문구 확인</h2>
          <p className="muted small" style={{ margin: 0 }}>글을 넣으면 걸리는 금칙어가 있는지 알려 줘요.</p>
          <textarea rows={4} value={sample} onChange={(e) => setSample(e.target.value)} aria-label="확인할 문구" />
          <button className="btn" disabled={!sample.trim() || check.isPending} onClick={() => check.mutate(sample)}>확인</button>
          {check.data && (
            check.data.matched
              ? <p className="err" role="status">'{check.data.matched}'에 걸려요</p>
              : <p className="ok-msg" role="status">걸리는 금칙어가 없어요</p>
          )}
        </section>
      </div>
    </>
  );
}
