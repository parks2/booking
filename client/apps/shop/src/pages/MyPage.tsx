import { Link } from "react-router-dom";
import { store } from "../checkout/store";

/** 마이 — 1단계는 가입 없이 쓰므로 번호 기준 메뉴만. 회원(카카오 로그인)은 다음 구간 */
export function MyPage() {
  const g = store.guest();
  return (
    <>
      <header className="top">
        <h1 className="logo">마이</h1>
      </header>
      {g && (
        <p className="muted small pad">
          {g.phone.slice(0, 3)}-****-{g.phone.slice(-4)} 번호로 인증돼 있어요
        </p>
      )}
      <nav className="box" aria-label="마이 메뉴">
        <Link className="item" to="/orders">
          <strong>주문 조회</strong>
          <span className="muted small">휴대폰 번호로 주문 내역·취소</span>
        </Link>
        <Link className="item" to="/trips">
          <strong>내 이용권</strong>
          <span className="muted small">받은 쿠폰과 예약</span>
        </Link>
      </nav>
      <div className="note">가입하지 않아도 모든 기능을 쓸 수 있어요. 문의는 고객센터(평일 10~18시)로 연락 주세요.</div>
    </>
  );
}
