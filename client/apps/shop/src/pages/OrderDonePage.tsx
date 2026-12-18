import { useState } from "react";
import { Link, useParams, useSearchParams } from "react-router-dom";
import {
  bookingPending,
  bookingStatusLabel,
  couponStatusLabel,
  deliveryLabel,
  errorMessage,
  newIdempotencyKey,
  orderStatusLabel,
  periodText,
  useOrder,
  useWithdrawCoupon,
  withdrawable,
  won,
  type OrderView,
} from "@yeogi/api";
import { store } from "../checkout/store";
import { Bar } from "../components/Bar";
import { ErrorState, Loading } from "../components/States";

const tone = (status: string) =>
  status === "confirmed" || status === "delivered" ? "done" : status === "failed" || status === "expired" ? "fail" : "warn";

/**
 * 주문 화면. 결제 직후(?paid=1)에는 확정 대기(ConfirmWait)·완료(Complete), 주문 조회에서 오면 주문 상세.
 * 2초마다 다시 읽어 바뀌는 대로 보여 준다
 */
export function OrderDonePage() {
  const { orderNo = "" } = useParams();
  const [q] = useSearchParams();
  const justPaid = q.get("paid") === "1";
  const guest = store.guest()?.token ?? null;
  // 번호 인증 토큰이 있으면 그걸로 (청약철회는 구매자 인증이 있어야 한다)
  const token = guest ?? store.orderToken(orderNo);
  const order = useOrder(orderNo, token);

  if (!token) {
    return (
      <div className="screen">
        <Bar title="주문 확인" back={false} />
        <div className="state">
          <p>이 기기에서는 주문을 볼 수 없어요.</p>
          <p className="muted small">확정 문자와 쿠폰 문자로 안내드려요. 휴대폰 번호로 주문 조회는 곧 열려요.</p>
          <Link className="btn ghost" to="/">
            홈으로
          </Link>
        </div>
      </div>
    );
  }
  if (order.isPending) return <Loading />;
  if (order.isError) return <ErrorState onRetry={() => order.refetch()} />;
  const o = order.data;
  const waiting = justPaid && (o.paymentStatus === "confirming" || o.bookings.some((b) => bookingPending(b.status)));

  return (
    <div className="screen flow">
      <Bar title={waiting ? "예약 확정 중" : justPaid ? "주문 완료" : "주문 상세"} back={!justPaid} />
      {waiting ? <ConfirmWait o={o} /> : <Complete o={o} justPaid={justPaid} guest={guest} />}
      <footer className="buy">
        <Link className="btn ghost" to="/">
          홈으로
        </Link>
        <Link className="btn" to="/trips">
          내 이용권에서 보기
        </Link>
      </footer>
    </div>
  );
}

function ConfirmWait({ o }: { o: OrderView }) {
  const paying = o.paymentStatus === "confirming";
  const b = o.bookings.find((x) => bookingPending(x.status));
  const approval = b?.status === "awaiting_approval";
  const steps: [string, "done" | "now" | "", string][] = [
    ["결제", paying ? "now" : "done", paying ? "확인 중" : "완료"],
    ["숙소에 예약 요청", paying ? "" : "done", paying ? "" : "완료"],
    [approval ? "숙소 승인" : "숙소 확정", paying ? "" : "now", paying ? "" : "기다리는 중"],
    ["확정 문자 발송", "", ""],
  ];
  return (
    <>
      <section className="hero-msg" aria-live="polite">
        <span className="badge warn">확정 중</span>
        <h1>{paying ? "결제를 확인하고 있어요" : approval ? "결제 완료, 숙소가 예약을 확인하고 있어요" : "결제 완료, 숙소에 예약을 확정하는 중이에요"}</h1>
        <p className="muted small">
          {approval ? "숙소가 30분 안에 승인해요." : "보통 1분 안에 끝나요."} 이 화면을 닫아도 확정되면 문자로 알려드려요.
        </p>
      </section>
      <div className="box">
        <ol className="timeline">
          {steps.map(([label, state, note]) => (
            <li key={label} className={state}>
              <span className="dot" aria-hidden />
              <span>{label}</span>
              <span>{note}</span>
            </li>
          ))}
        </ol>
      </div>
      {b && (
        <div className="box">
          <strong>
            {b.itemName} · {b.optionName}
          </strong>
          <span className="muted small">{periodText(b.startAt, b.endAt)}</span>
        </div>
      )}
      <div className="note">
        <strong>확정이 안 되면?</strong> 숙소 객실이 마감되면 결제한 {won(b?.amount ?? o.total)}을 자동으로 전액 취소해 드려요. 따로 신청할 필요 없어요.
        30분 넘게 확정이 안 되면 고객센터에서 먼저 연락드려요.
      </div>
    </>
  );
}

function Complete({ o, justPaid, guest }: { o: OrderView; justPaid: boolean; guest: string | null }) {
  const failed = o.status === "failed" || o.status === "payment_failed";
  const coupon = o.items.find((i) => i.productId);
  const refunded = o.refunds.filter((r) => r.kind === "booking_failed");
  const withdraw = useWithdrawCoupon();
  const [keys] = useState(() => new Map<string, string>());
  const [withdrawn, setWithdrawn] = useState<string | null>(null);
  const keyFor = (id: string) => keys.get(id) ?? (keys.set(id, newIdempotencyKey()), keys.get(id)!);
  return (
    <>
      <section className="hero-msg" aria-live="polite">
        {!justPaid && <span className="badge">{orderStatusLabel(o.status)}</span>}
        <h1>{failed ? "주문을 완료하지 못했어요" : justPaid ? "결제가 완료됐어요" : o.purpose === "gift" ? "선물 주문" : "주문 상세"}</h1>
        <p className="muted">
          주문번호 {o.orderNo} · {won(o.total)}
          {o.refundedTotal > 0 && ` · 환불 ${won(o.refundedTotal)}`}
        </p>
      </section>
      <div className="box">
        {o.bookings.map((b) => (
          <div className="item" key={b.bookingNo}>
            <div className="line">
              <span className="muted small">예약 {b.bookingNo}</span>
              <span className={`badge ${tone(b.status)}`}>{bookingStatusLabel(b.status)}</span>
            </div>
            <strong>
              {b.itemName} · {b.optionName}
            </strong>
            <span className="muted small">{periodText(b.startAt, b.endAt)}</span>
            {guest && (
              <Link className="link" to={`/bookings/${b.bookingNo}`}>
                예약 상세·취소
              </Link>
            )}
          </div>
        ))}
        {o.recipients.map((r, i) => (
          <div className="item" key={r.couponId ?? i}>
            <div className="line">
              <span className="muted small">쿠폰</span>
              <span className={`badge ${tone(r.delivery)}`}>{deliveryLabel(r.delivery)}</span>
            </div>
            <strong>{coupon?.productName}</strong>
            <span className="muted small">
              {r.recipientMasked}로 {r.delivery === "delivered" ? "문자를 보냈어요" : r.delivery === "failed" ? "문자를 보내지 못했어요" : "문자 보내는 중"}
              {r.couponStatus && r.couponStatus !== "active" && ` · ${couponStatusLabel(r.couponStatus)}`}
            </span>
            {!justPaid && guest && r.couponId && withdrawable(r.couponStatus) && (
              <button
                className="link"
                disabled={withdraw.isPending}
                onClick={async () => {
                  if (!confirm("이 쿠폰 구매를 취소할까요? 받은 날부터 7일 안, 쓰지 않은 쿠폰만 전액 환불돼요.")) return;
                  const res = await withdraw
                    .mutateAsync({ orderNo: o.orderNo, couponId: r.couponId!, token: guest, idempotencyKey: keyFor(r.couponId!) })
                    .catch(() => null);
                  if (res) setWithdrawn(`구매 취소를 접수했어요. ${won(res.refundAmount)}을 환불해 드려요.`);
                }}
              >
                구매 취소 (7일 안 전액 환불)
              </button>
            )}
          </div>
        ))}
      </div>
      {withdrawn && <div className="note" role="status">{withdrawn}</div>}
      {withdraw.isError && <p className="err pad" role="alert">{errorMessage(withdraw.error)}</p>}
      {refunded.length > 0 && (
        <div className="note">
          <strong>확정되지 않은 예약은 전액 취소했어요.</strong> {won(refunded.reduce((s, r) => s + r.refundAmount, 0))}이 결제 수단으로 돌아가요 (카드사에
          따라 3~5영업일).
        </div>
      )}
      {justPaid && (
      <div className="note">
        확정 문자와 쿠폰은 카카오 알림톡으로, 안 되면 문자로 보내드려요. 가입하지 않아도 '휴대폰 번호로 주문 조회'에서 언제든 다시 볼 수 있어요.
      </div>
      )}
    </>
  );
}
