import { useState } from "react";
import { Link, useNavigate, useParams } from "react-router-dom";
import {
  errorMessage,
  refundNeedsAccount,
  termLabel,
  useBanks,
  useCouponPage,
  usePhoneAuth,
  useRefundPreview,
  useRequestRefund,
  useUpdateRefundAccount,
  won,
} from "@yeogi/api";
import { store } from "../checkout/store";
import { PhoneGate, SignedAs } from "../components/PhoneGate";
import { Loading } from "../components/States";

/**
 * 만료 후 환불 신청 `/g/{token}/refund` (BR-42). 구매하신 분 번호로 인증 → 계좌·수집 동의 → 신청.
 * 예금주 확인이 안 된 신청은 같은 화면에서 계좌만 다시 받는다.
 */
export function RefundPage() {
  const { token = "" } = useParams();
  const nav = useNavigate();
  const page = useCouponPage(token);
  const preview = useRefundPreview(token);
  const banks = useBanks();
  const auth = usePhoneAuth(store, "refund");
  const request = useRequestRefund(token);
  const update = useUpdateRefundAccount(token);
  const [bankCode, setBankCode] = useState("");
  const [accountNo, setAccountNo] = useState("");
  const [holder, setHolder] = useState("");
  const [agreed, setAgreed] = useState<Set<string>>(new Set());
  const [idem] = useState(() => crypto.randomUUID());

  if (page.isPending || preview.isPending) return <Loading />;
  if (page.isError || preview.isError) {
    return (
      <div className="screen">
        <div className="state">
          <p>{errorMessage(page.error ?? preview.error)}</p>
        </div>
      </div>
    );
  }
  const c = page.data;
  const p = preview.data;
  const fixing = !!c.refund && refundNeedsAccount(c.refund);
  const back = `/g/${token}`;
  if (!p.available && !fixing) {
    return (
      <div className="screen flow">
        <section className="hero-msg">
          <h1>환불 신청</h1>
          <p className="muted">{p.disabledReason}</p>
        </section>
        <Link className="btn ghost wide" to={back}>
          쿠폰으로 돌아가기
        </Link>
      </div>
    );
  }
  if (!auth.guest) {
    return (
      <div className="screen flow">
        <PhoneGate auth={auth} title="환불 신청 — 본인 확인" lead="구매하신 분의 휴대폰 번호로 인증해 주세요. 환불금은 그 분 명의 계좌로 보내요." />
      </div>
    );
  }
  const guestToken = auth.guest.token;
  const accountOk = bankCode && accountNo.replace(/[-\s]/g, "").length >= 10 && holder.trim();
  const termsOk = p.terms.every((t) => agreed.has(t.id));
  const pending = request.isPending || update.isPending;
  const err = request.error ?? update.error;
  const onDone = () => nav(back, { replace: true, state: { refunded: true } });
  const submit = () => {
    const account = { bankCode, accountNo, accountHolder: holder.trim() };
    if (fixing) update.mutate({ body: account, guestToken }, { onSuccess: onDone });
    else request.mutate({ body: { ...account, agreedTermIds: [...agreed] }, guestToken, idempotencyKey: idem }, { onSuccess: onDone });
  };
  const status = (err as { status?: number } | null)?.status;

  return (
    <div className="screen flow">
      <section className="hero-msg">
        <p className="muted small">{c.brand}</p>
        <h1>{fixing ? "환불 계좌 다시 입력" : "환불 신청"}</h1>
        <p className="muted small">{c.productName}</p>
      </section>
      <dl className="info" aria-label="환불 금액">
        <dt>결제 금액</dt>
        <dd>{won(p.baseAmount)}</dd>
        <dt>환불 비율</dt>
        <dd>{p.refundRateBps / 100}% (유효기간이 지난 쿠폰)</dd>
        <dt>환불 금액</dt>
        <dd>
          <strong>{won(fixing && c.refund ? c.refund.refundAmount : p.refundAmount)}</strong>
        </dd>
        <dt>입금 예정</dt>
        <dd>{p.expectedPaidBy.replaceAll("-", ".")}까지</dd>
      </dl>
      {fixing && <div className="note">입력하신 계좌({c.refund?.accountMasked})의 예금주를 확인하지 못했어요. 구매하신 분 명의 계좌를 다시 입력해 주세요.</div>}
      <form
        className="box stack"
        aria-label="환불 계좌"
        onSubmit={(e) => {
          e.preventDefault();
          submit();
        }}
      >
        <label className="field">
          은행
          <select value={bankCode} onChange={(e) => setBankCode(e.target.value)} aria-label="은행">
            <option value="">은행 고르기</option>
            {(banks.data ?? []).map((b) => (
              <option key={b.code} value={b.code}>
                {b.name}
              </option>
            ))}
          </select>
        </label>
        <label className="field">
          계좌번호
          <input inputMode="numeric" placeholder="숫자만, 하이픈 없이도 돼요" value={accountNo} onChange={(e) => setAccountNo(e.target.value)} />
        </label>
        <label className="field">
          예금주
          <input autoComplete="name" placeholder="구매하신 분 이름" value={holder} maxLength={30} onChange={(e) => setHolder(e.target.value)} />
        </label>
        {!fixing && (
          <div className="terms">
            {p.terms.map((t) => (
              <label className="check small" key={t.id}>
                <input
                  type="checkbox"
                  checked={agreed.has(t.id)}
                  onChange={() =>
                    setAgreed((s) => {
                      const n = new Set(s);
                      if (n.has(t.id)) n.delete(t.id);
                      else n.add(t.id);
                      return n;
                    })
                  }
                />
                <span>(필수) {termLabel(t.kind)}</span>
                <a href={t.bodyUrl} target="_blank" rel="noreferrer">
                  보기
                </a>
              </label>
            ))}
          </div>
        )}
        {err && (
          <p className="err" role="alert">
            {status === 401 ? "인증이 끝났어요. 다시 인증해 주세요" : errorMessage(err)}
          </p>
        )}
        <button className="btn wide" disabled={!accountOk || (!fixing && !termsOk) || pending}>
          {pending ? "보내는 중…" : fixing ? "계좌 바꾸기" : `${won(p.refundAmount)} 환불 신청`}
        </button>
        <p className="muted small">입력한 계좌는 예금주 확인과 입금에만 쓰고, 입금이 끝나면 지워요.</p>
      </form>
      <SignedAs auth={auth} />
    </div>
  );
}
