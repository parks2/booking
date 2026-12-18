import { useParams } from "react-router-dom";
import { couponActionLabel, couponStatusLabel, errorMessage, groupCode, useCouponPage, useExtendCoupon, validText } from "@yeogi/api";
import { Loading } from "../components/States";

/**
 * 받는 분 쿠폰 페이지 `/g/{token}` — 문자 링크로 들어온다. 가입·인증 없이 링크 토큰만으로 (R-02).
 * 바코드 이미지는 mms_render(바코드 렌더러) 연결 때 코드 위에 붙인다.
 */
export function CouponPage() {
  const { token = "" } = useParams();
  const page = useCouponPage(token);
  const extend = useExtendCoupon();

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
            <p className="muted small">매장에서 이 번호를 보여 주세요</p>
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
      {extend.isSuccess && <div className="note" role="status">유효기간을 {extend.data.newValidUntil.replaceAll("-", ".")}까지로 연장{extend.data.status === "applied" ? "했어요" : " 신청했어요"}.</div>}
      {extend.isError && <p className="err pad" role="alert">{errorMessage(extend.error)}</p>}
      {c.actions.length > 0 && (
        <section className="box" aria-label="쿠폰 관리">
          {c.actions.map((a) =>
            a.type === "extend" ? (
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
