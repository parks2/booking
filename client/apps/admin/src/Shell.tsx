import { NavLink, Navigate, Outlet, useLocation } from "react-router-dom";
import { useAdminLogout, useAdminMe } from "@yeogi/api";

const ROLE: Record<string, string> = { super: "관리자", ops: "운영", cs: "상담", finance: "재무", viewer: "조회" };

/** 로그인한 운영자만. 왼쪽 메뉴 + 본문 */
export function Shell() {
  const me = useAdminMe();
  const logout = useAdminLogout();
  const loc = useLocation();
  if (me.isPending && me.fetchStatus === "idle") return <Navigate to={`/login?next=${encodeURIComponent(loc.pathname)}`} replace />;
  if (me.isError) return <Navigate to={`/login?next=${encodeURIComponent(loc.pathname)}`} replace />;
  if (me.isPending) return <p className="muted" style={{ padding: 32 }}>불러오는 중…</p>;
  return (
    <div className="shell">
      <nav className="side" aria-label="운영 메뉴">
        <div className="brand">여기선물 운영</div>
        <NavLink to="/orders">주문</NavLink>
        <NavLink to="/coupons">쿠폰</NavLink>
        <NavLink to="/notifications">발송</NavLink>
        <NavLink to="/refunds">환불</NavLink>
        <NavLink to="/expiry-notice">만료 통지</NavLink>
        <NavLink to="/merchants">가맹점</NavLink>
        <NavLink to="/no-show">노쇼 신고</NavLink>
        <NavLink to="/vendors">벤더</NavLink>
        <NavLink to="/settlements">정산</NavLink>
        <NavLink to="/partner-settlements">벤더·공급사 정산</NavLink>
        <NavLink to="/products">상품</NavLink>
        <NavLink to="/mms-templates">바코드 이미지 생성기</NavLink>
        <NavLink to="/banned-words">금칙어</NavLink>
        <NavLink to="/message-templates">메시지 템플릿</NavLink>
        <NavLink to="/terms">약관</NavLink>
        <NavLink to="/launch-check">운영 점검</NavLink>
        <div className="who">
          <span>{me.data.email}</span>
          <span className="badge">{ROLE[me.data.role] ?? me.data.role}</span>
          <button className="btn" onClick={() => logout().then(() => location.assign("/login?out=1"))}>로그아웃</button>
          <button
            className="btn small"
            style={{ border: "none", background: "none", textDecoration: "underline", padding: 0 }}
            onClick={() => logout(true).then(() => location.assign("/login?out=all"))}
          >
            모든 기기에서 로그아웃
          </button>
        </div>
      </nav>
      <main className="main">
        <Outlet />
      </main>
    </div>
  );
}

/** 역할 검사 (화면 표시용 — 서버가 다시 검사한다) */
export function useCan(...roles: string[]): boolean {
  const me = useAdminMe();
  const r = me.data?.role;
  return r === "super" || (!!r && roles.includes(r));
}
