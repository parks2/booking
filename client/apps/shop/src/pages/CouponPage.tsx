import { Link, useLocation, useParams } from "react-router-dom";
import { couponActionLabel, couponStatusLabel, errorMessage, groupCode, refundNeedsAccount, refundStatusText, useCouponPage, useExtendCoupon, useSelfResendCoupon, validText, won } from "@yeogi/api";
import { Barcode } from "../components/Barcode";
import { Loading } from "../components/States";

/**
 * 받는 분 쿠폰 페이지 `/g/{token}` — 문자 링크로 들어온다. 가입·인증 없이 링크 토큰만으로 (R-02).
 * 바코드는 서버가 준 형식·값으로 화면에서 그린다 (MMS 이미지와 같은 번호, 05-api §2.4).
 */
export function CouponPage() {
  const { token = "" } = useParams();
  const page = useCouponPage(token);
  const extend = useExtendCoupon();
  const resend = useSelfResendCoupon();
  const justRefunded = !!(useLocation().state as { refunded?: boolean } | null)?.refunded;

  if (page.isPending) return <Loading />;
  if (page.isError) {
    const st = (page.error as { status?: number }).status;
    return (
      <div className="screen">
        <div className="state">
          <p>{st === 404 ? "쿠폰을 찾을 수 없어요. 링크를 다시 확인해 주세요." : st === 410 ? errorMessage(page.error) : "잠시 연결이 원활하지 않아요."}</p>
          {st !== 404 && st !== 410 && (
            <button className="btn ghost" onClick={() => page.refetch()}>
              다시 시도
            </button>
          )}
        </div>
      </div>
    );
  }
  const c = page.data;
  const active = c.status === "active";
  return (
    <div className="screen flow">
      <section className="hero-msg">
        <span className={`badge ${active ? "done" : "warn"}`}>{couponStatusLabel(c.status)}</span>
        <p className="muted small">{c.brand}</p>
        <h1>{c.productName}</h1>
        <p className="muted small">{validText(c.validUntil)}</p>
      </section>
      {(c.senderName || c.cardMessage) && (
        <div className="note">
          {c.senderName && <strong>{c.senderName}님이 보낸 선물 </strong>}
          {c.cardMessage && <p style={{ margin: "4px 0 0", whiteSpace: "pre-wrap" }}>{c.cardMessage}</p>}
        </div>
      )}
      <section className="box" aria-label="쿠폰 번호">
        {active && c.code ? (
          <>
            <p className="muted small">매장에서 이 화면을 보여 주세요{c.barcode ? " · 화면을 밝게 하면 잘 읽혀요" : ""}</p>
            {c.barcode && <Barcode format={c.barcode.format} value={c.barcode.value} />}
            <p className="code" aria-label="쿠폰 번호">
              {c.codeFormatted ?? groupCode(c.code)}
            </p>
          </>
        ) : (
          <p className="muted">{c.status === "issuing" ? "쿠폰을 발급하고 있어요. 잠시 뒤 새로고침해 주세요." : "이 쿠폰은 지금 쓸 수 없어요."}</p>
        )}
      </section>
      <dl className="info">
        <dt>사용처</dt>
        <dd>{c.usagePlace}</dd>
        <dt>사용 방법</dt>
        <dd>{c.usageGuide}</dd>
      </dl>
      {c.extensionPending && <div className="note">유효기간 연장을 처리하고 있어요.</div>}
      {c.refund && (
        <section className={`note${c.refund.status === "rejected" ? " warn" : ""}`} aria-label="환불" aria-live={justRefunded ? "polite" : undefined}>
          <strong>{refundStatusText(c.refund)}</strong>
          <p className="small" style={{ margin: "4px 0 0" }}>
            {won(c.refund.refundAmount)}
            {c.refund.accountMasked ? ` · 계좌 ${c.refund.accountMasked}` : ""}
            {c.refund.rejectReason ? ` · 사유: ${c.refund.rejectReason}` : ""}
          </p>
          {refundNeedsAccount(c.refund) && (
            <Link className="btn ghost wide" style={{ marginTop: 8 }} to={`/g/${token}/refund`}>
              계좌 다시 입력
            </Link>
          )}
        </section>
      )}
      {extend.isSuccess && <div className="note" role="status">유효기간을 {extend.data.newValidUntil.replaceAll("-", ".")}까지로 연장{extend.data.status === "applied" ? "했어요" : " 신청했어요"}.</div>}
      {extend.isError && <p className="err pad" role="alert">{errorMessage(extend.error)}</p>}
      {resend.isSuccess && (
        <div className="note" role="status">
          {resend.data.toMasked}로 쿠폰 문자를 다시 보냈어요. 잠시 뒤 문자함을 확인해 주세요.
        </div>
      )}
      {resend.isError && <p className="err pad" role="alert">{errorMessage(resend.error)}</p>}
      {c.actions.length > 0 && c.status !== "refunded" && (
        <section className="box" aria-label="쿠폰 관리">
          {c.actions.map((a) =>
            a.type === "resend" ? (
              <div key={a.type}>
                <button className="btn ghost wide" disabled={!a.enabled || resend.isPending} onClick={() => resend.mutate(token)}>
                  {couponActionLabel(a.type)}
                </button>
                <p className="muted small">
                  {!a.enabled && a.disabledReason
                    ? a.disabledReason
                    : `오늘 ${c.resendRemaining.today}번 더 받을 수 있어요 (남은 횟수 ${c.resendRemaining.total}번)`}
                </p>
              </div>
            ) : a.type === "refund" ? (
              a.enabled ? (
                <div key={a.type}>
                  <Link className="btn ghost wide" to={`/g/${token}/refund`}>
                    {couponActionLabel(a.type)}
                  </Link>
                  <p className="muted small">유효기간이 지난 쿠폰은 결제 금액의 90~95%를 계좌로 돌려받을 수 있어요</p>
                </div>
              ) : null
            ) : a.type === "extend" ? (
              <div key={a.type}>
                <button className="btn ghost wide" disabled={!a.enabled || extend.isPending} onClick={() => extend.mutate(token)}>
                  {couponActionLabel(a.type)}
                  {c.extendPreview ? ` (${c.extendPreview.replaceAll("-", ".")}까지)` : ""}
                </button>
                {!a.enabled && a.disabledReason && <p className="muted small">{a.disabledReason}</p>}
              </div>
            ) : (
              <p key={a.type} className="muted small">
                {couponActionLabel(a.type)}: {a.enabled ? "구매하신 분이 '휴대폰 번호로 주문 조회'에서 할 수 있어요" : a.disabledReason}
              </p>
            ),
          )}
        </section>
      )}
    </div>
  );
}
