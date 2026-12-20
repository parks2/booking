import { NavLink, Navigate, Outlet, useLocation } from "react-router-dom";
import { NoticePopup } from "./NoticePopup";
import { useBookingToday, usePartnerLogout, usePartnerMe } from "@yeogi/api";

/** 로그인한 가맹점 계정만. 임시 비밀번호면 비밀번호 바꾸기부터 */
export function Shell() {
  const me = usePartnerMe();
  const logout = usePartnerLogout();
  const ready = !!me.data && !me.data.mustChangePassword;
  const loc = useLocation();
  const toLogin = <Navigate to={`/login?next=${encodeURIComponent(loc.pathname)}`} replace />;
  if (me.isPending && me.fetchStatus === "idle") return toLogin;
  if (me.isError) return toLogin;
  if (me.isPending) return <p className="muted" style={{ padding: 24 }}>불러오는 중…</p>;
  const u = me.data;
  if (u.mustChangePassword && loc.pathname !== "/password") return <Navigate to="/password" replace />;
  return (
    <div className="app">
      <header className="top">
        <div className="brand">
          <strong>{u.merchantName}</strong>
          <span className="small muted">여기선물 파트너</span>
        </div>
        {!u.mustChangePassword && (
          <nav aria-label="가맹점 메뉴">
            <NavLink to="/" end>홈</NavLink>
            <NavLink to="/coupons">쿠폰 확인</NavLink>
            <NavLink to="/redemptions">사용 내역</NavLink>
            {ready && <StayNav />}
            {u.role === "owner" && <NavLink to="/settlements">정산</NavLink>}
            {u.role === "owner" && <NavLink to="/staff">직원</NavLink>}
            {u.role === "owner" && <NavLink to="/notify">알림</NavLink>}
            <NavLink to="/pin">PIN</NavLink>
            <NavLink to="/password">비밀번호</NavLink>
          </nav>
        )}
        <div className="who">
          <span className="small">{u.name} · {u.role === "owner" ? "대표" : "직원"}</span>
          <button className="btn small" onClick={() => logout().then(() => location.assign("/login?out=1"))}>로그아웃</button>
        </div>
      </header>
      <main className="main">
        <Outlet />
      </main>
      {ready && <NoticePopup />}
    </div>
  );
}

/** 직접 계약 숙소가 있는 가맹점만 예약·객실 메뉴. 승인 대기 수를 붙인다 */
function StayNav() {
  const t = useBookingToday();
  if (!t.data?.hasStay) return null;
  return (
    <>
      <NavLink to="/bookings">
        예약{t.data.awaiting > 0 && <span className="count" aria-label={`승인 대기 ${t.data.awaiting}건`}>{t.data.awaiting}</span>}
      </NavLink>
      <NavLink to="/rooms">객실</NavLink>
    </>
  );
}
