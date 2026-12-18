import { useNavigate } from "react-router-dom";

/** 뒤로 가기가 있는 화면 머리 */
export function Bar({ title, step, back = true }: { title: string; step?: string; back?: boolean }) {
  const nav = useNavigate();
  return (
    <header className="bar">
      {back ? (
        <button className="back" onClick={() => nav(-1)} aria-label="뒤로">
          ‹
        </button>
      ) : (
        <span style={{ width: 12 }} />
      )}
      <span>{title}</span>
      {step && <span className="step">{step}</span>}
    </header>
  );
}
