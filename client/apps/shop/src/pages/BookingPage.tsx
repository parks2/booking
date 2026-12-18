import { useState } from "react";
import { Link, useParams } from "react-router-dom";
import {
  bookingStatusLabel,
  errorMessage,
  newIdempotencyKey,
  periodText,
  policyLines,
  useBooking,
  useCancelBooking,
  useCancelPreview,
  won,
} from "@yeogi/api";
import { store } from "../checkout/store";
import { Bar } from "../components/Bar";
import { ErrorState, Loading } from "../components/States";

/** 예약 상세·취소 (BR-85·86). 번호 인증 또는 그 주문의 열람 토큰으로 본다 */
export function BookingPage() {
  const { bookingNo = "" } = useParams();
  const token = store.guest()?.token ?? null;
  const booking = useBooking(bookingNo, token);
  const [asking, setAsking] = useState(false);
  const preview = useCancelPreview(bookingNo, token, asking);
  const cancel = useCancelBooking();
  const [key] = useState(newIdempotencyKey);
  const [done, setDone] = useState<string | null>(null);

  if (!token) {
    return (
      <div className="screen">
        <Bar title="예약 상세" />
        <div className="state">
          <p>휴대폰 번호 인증 후 볼 수 있어요.</p>
          <Link className="btn" to="/trips">
            번호로 인증하기
          </Link>
        </div>
      </div>
    );
  }
  if (booking.isPending) return <Loading />;
  if (booking.isError) return <ErrorState onRetry={() => booking.refetch()} />;
  const b = booking.data;
  const canCancel = b.actions.includes("cancel");

  return (
    <div className="screen flow">
      <Bar title="예약 상세" />
      <section className="hero-msg">
        <span className={`badge ${["confirmed", "completed"].includes(b.status) ? "done" : ["cancelled", "cancelled_by_supplier", "failed"].includes(b.status) ? "fail" : "warn"}`}>
          {bookingStatusLabel(b.status)}
        </span>
        <h1>{b.itemName}</h1>
        <p className="muted">
          {b.optionName} · {b.kind === "car" ? "운전자" : "성인"} {b.guests}
        </p>
      </section>
      <dl className="info">
        <dt>이용 기간</dt>
        <dd>{periodText(b.startAt, b.endAt)}</dd>
        <dt>예약번호</dt>
        <dd>
          {b.bookingNo}
          {b.supplierRef && b.supplierRef !== b.bookingNo && <span className="muted small"> · 숙소 확인번호 {b.supplierRef}</span>}
        </dd>
        <dt>{b.kind === "car" ? "운전자" : "투숙객"}</dt>
        <dd>
          {b.guestName ?? "-"} · {b.guestPhoneMasked}
        </dd>
        <dt>결제 금액</dt>
        <dd>{won(b.amount)}</dd>
        <dt>취소 규정</dt>
        <dd>{policyLines(b.cancelPolicy).join(", ")}</dd>
        <dt>주문</dt>
        <dd>
          <Link className="link" to={`/orders/${b.orderNo}`}>
            {b.orderNo}
          </Link>
        </dd>
      </dl>
      {b.displayStatus === "awaiting_approval" && b.approvalDueAt && (
        <div className="note">숙소가 확인하고 있어요. 늦어도 결제 후 30분 안에 결과를 문자로 알려드려요.</div>
      )}
      {b.displayStatus === "cancelling" && <div className="note">취소를 처리하고 있어요. 끝나면 문자로 알려드려요.</div>}
      {done && <div className="note" role="status">{done}</div>}

      {canCancel && !asking && (
        <div className="box">
          <button className="btn ghost wide" onClick={() => setAsking(true)}>
            예약 취소
          </button>
        </div>
      )}
      {asking && (
        <section className="box" aria-label="취소 확인">
          <h2>예약을 취소할까요?</h2>
          {preview.isPending ? (
            <p className="muted small">환불 금액을 계산하고 있어요…</p>
          ) : preview.isError ? (
            <p className="err">{errorMessage(preview.error)}</p>
          ) : preview.data.cancellable ? (
            <>
              <div className="sum">
                <span>결제 금액</span>
                <span>{won(preview.data.amount)}</span>
              </div>
              <div className="sum total">
                <span>환불 금액 ({preview.data.refundRateBps >= 10000 ? "전액" : `${preview.data.refundRateBps / 100}%`})</span>
                <span>{won(preview.data.refundAmount)}</span>
              </div>
              <p className="muted small">결제한 카드로 돌아가요 · {preview.data.expectedBy}</p>
              {cancel.isError && <p className="err" role="alert">{errorMessage(cancel.error)}</p>}
              <button
                className="btn wide"
                disabled={cancel.isPending}
                onClick={async () => {
                  const r = await cancel.mutateAsync({ bookingNo, token, idempotencyKey: key }).catch(() => null);
                  if (r) {
                    setAsking(false);
                    setDone(`취소를 접수했어요. ${won(r.refundAmount)}을 환불해 드려요.`);
                  }
                }}
              >
                {cancel.isPending ? "취소하는 중…" : `${won(preview.data.refundAmount)} 환불받고 취소`}
              </button>
              <button className="btn ghost wide" onClick={() => setAsking(false)}>
                그대로 둘게요
              </button>
            </>
          ) : (
            <p className="err">{preview.data.disabledReason ?? "지금은 취소할 수 없어요"}</p>
          )}
        </section>
      )}
    </div>
  );
}
