import { Link } from "react-router-dom";
import { errorMessage, useLaunchCheck } from "@yeogi/api";

const LEVEL: Record<string, { label: string; cls: string }> = {
  ok: { label: "준비됨", cls: "badge ok" },
  warn: { label: "확인 필요", cls: "badge warn" },
  fail: { label: "막힘", cls: "badge danger" },
};

const LINKS: Record<string, string> = { templates: "/message-templates", terms: "/terms", terms_url: "/terms" };

/** 운영 전환 점검: 운영을 시작하기 전에 빠진 것을 한 번에 본다 (키·비밀번호 값은 보여 주지 않음) */
export function LaunchCheckPage() {
  const q = useLaunchCheck();
  if (q.isPending) return <p className="muted">불러오는 중…</p>;
  if (q.isError) return <p className="err">{errorMessage(q.error)}</p>;
  const d = q.data;
  const groups = [...new Set(d.items.map((i) => i.group))];
  return (
    <>
      <h1>운영 점검</h1>
      <p className="muted">실행 환경: <strong>{d.appEnv}</strong> · 연동 키 값은 보여 주지 않고 어떤 방식으로 연결됐는지만 보여 줘요.</p>
      {d.ready
        ? <p className="ok-msg panel" role="status">막힌 항목이 없어요. '확인 필요' 항목만 살펴보면 운영을 시작할 수 있어요.</p>
        : <p className="err panel" role="alert">막힌 항목이 {d.items.filter((i) => i.level === "fail").length}개 있어요. 이대로는 운영을 시작하면 안 돼요.</p>}
      <div className="row" style={{ justifyContent: "flex-end" }}>
        <button className="btn" onClick={() => q.refetch()} disabled={q.isFetching}>다시 점검</button>
      </div>
      {groups.map((g) => (
        <section key={g} aria-label={g}>
          <h2>{g}</h2>
          <table>
            <thead><tr><th style={{ width: "22%" }}>항목</th><th style={{ width: "12%" }}>상태</th><th>내용</th></tr></thead>
            <tbody>
              {d.items.filter((i) => i.group === g).map((i) => (
                <tr key={i.key}>
                  <td>{(() => { const to = LINKS[i.key]; return to ? <Link to={to}>{i.label}</Link> : i.label; })()}</td>
                  <td><span className={LEVEL[i.level]?.cls ?? "badge"}>{LEVEL[i.level]?.label ?? i.level}</span></td>
                  <td className="small">{i.detail}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </section>
      ))}
    </>
  );
}
