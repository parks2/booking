import { useState } from "react";
import { Link } from "react-router-dom";
import {
  bookingStatusLabel,
  couponStatusLabel,
  imageUri,
  periodText,
  splitTrips,
  useMyTrips,
  usePhoneAuth,
  validText,
  won,
  type TripBooking,
  type TripCoupon,
} from "@yeogi/api";
import { store } from "../checkout/store";
import { PhoneGate, SignedAs } from "../components/PhoneGate";
import { ErrorState, Loading } from "../components/States";

const tone = (s: string) =>
  ["confirmed", "active", "completed"].includes(s) ? "done" : ["failed", "cancelled", "cancelled_by_supplier", "refunded", "expired"].includes(s) ? "fail" : "warn";

/** 내 이용권 탭 — 받은 쿠폰과 예약을 한곳에 (가입 없이 번호 인증) */
export function TripsPage() {
  const auth = usePhoneAuth(store);
  const trips = useMyTrips(auth.guest?.token);
  const [tab, setTab] = useState<"upcoming" | "past">("upcoming");

  return (
    <>
      <header className="top">
        <h1 className="logo">내 이용권</h1>
        <Link className="link" to="/orders" style={{ marginLeft: "auto" }}>
          주문 조회
        </Link>
      </header>
      {!auth.guest ? (
        <PhoneGate auth={auth} title="휴대폰 번호로 내 이용권 보기" lead="가입하지 않아도 돼요. 받은 쿠폰과 예약을 한곳에서 볼 수 있어요." />
      ) : trips.isPending ? (
        <Loading />
      ) : trips.isError ? (
        (trips.error as { status?: number }).status === 401 ? (
          <Expired onAgain={auth.signOut} />
        ) : (
          <ErrorState onRetry={() => trips.refetch()} />
        )
      ) : (
        (() => {
          const s = splitTrips(trips.data);
          const view = s[tab];
          const empty = view.bookings.length + view.coupons.length === 0;
          return (
            <>
              <SignedAs auth={auth} />
              <div className="chips" role="tablist">
                <button role="tab" aria-selected={tab === "upcoming"} className={tab === "upcoming" ? "chip on" : "chip"} onClick={() => setTab("upcoming")}>
                  사용 가능 {s.upcoming.bookings.length + s.upcoming.coupons.length}
                </button>
                <button role="tab" aria-selected={tab === "past"} className={tab === "past" ? "chip on" : "chip"} onClick={() => setTab("past")}>
                  지난 내역 {s.past.bookings.length + s.past.coupons.length}
                </button>
              </div>
              {empty && (
                <div className="state">
                  <p>{tab === "upcoming" ? "지금 쓸 수 있는 이용권이 없어요." : "지난 내역이 없어요."}</p>
                  <Link className="btn ghost" to="/">
                    상품 보러 가기
                  </Link>
                </div>
              )}
              {view.bookings.length > 0 && (
                <section className="box" aria-label="예약">
                  <h2>예약</h2>
                  {view.bookings.map((b) => (
                    <BookingRow key={b.bookingNo} b={b} />
                  ))}
                </section>
              )}
              {view.coupons.length > 0 && (
                <section className="box" aria-label="쿠폰">
                  <h2>쿠폰</h2>
                  {view.coupons.map((c) => (
                    <CouponRow key={c.couponId} c={c} />
                  ))}
                </section>
              )}
            </>
          );
        })()
      )}
    </>
  );
}

function BookingRow({ b }: { b: TripBooking }) {
  return (
    <Link className="item" to={`/bookings/${b.bookingNo}`}>
      <div className="line">
        <span className="badge">{b.kind === "car" ? "렌터카" : "숙소"}</span>
        <span className={`badge ${tone(b.status)}`}>{bookingStatusLabel(b.status)}</span>
      </div>
      <strong>
        {b.itemName} · {b.optionName}
      </strong>
      <span className="muted small">{periodText(b.startAt, b.endAt)}</span>
      <div className="line">
        <span className="muted small">예약번호 {b.bookingNo}</span>
        <span className="price">{won(b.amount)}</span>
      </div>
    </Link>
  );
}

function CouponRow({ c }: { c: TripCoupon }) {
  const img = imageUri(c.imageUrl);
  const body = (
    <div className="card wide" style={{ border: 0, padding: 0 }}>
      {img ? <img className="thumb" src={img} alt="" /> : <div className="thumb placeholder">쿠폰</div>}
      <div className="card-body">
        <span className={`badge ${tone(c.status)}`}>{couponStatusLabel(c.status)}</span>
        <span className="muted small">{c.brand}</span>
        <strong className="card-title">{c.productName}</strong>
        <span className="muted small">{validText(c.validUntil)}</span>
        {c.senderName && <span className="muted small">{c.senderName}님이 보낸 선물</span>}
      </div>
    </div>
  );
  return c.linkToken ? (
    <Link className="item" to={`/g/${c.linkToken}`} aria-label={`${c.productName} 쿠폰 열기`}>
      {body}
    </Link>
  ) : (
    <div className="item">{body}</div>
  );
}

export function Expired({ onAgain }: { onAgain: () => void }) {
  return (
    <div className="state">
      <p>인증 시간이 지났어요.</p>
      <button className="btn" onClick={onAgain}>
        다시 인증하기
      </button>
    </div>
  );
}
