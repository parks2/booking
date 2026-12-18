import { useEffect, useState } from "react";
import { Link } from "react-router-dom";
import {
  DELIVERY_MODE_LABELS,
  deliveryOf,
  errorMessage,
  kb,
  normalizeDelivery,
  sameDelivery,
  useMmsTemplates,
  useProductDeliveryTest,
  useSaveProductDelivery,
  type AdminProduct,
  type DeliveryConfig,
  type DeliveryTest,
} from "@yeogi/api";
import { useCan } from "../Shell";

const CHANNEL: Record<string, string> = { alimtalk: "알림톡", sms: "SMS", lms: "LMS", mms: "MMS" };

/**
 * 발송 설정 (F-809·810, BR-77): 방식·템플릿·문구를 고르고 → 그 설정으로 테스트 발송 → 저장.
 * 판매 중 상품은 테스트한 설정 그대로여야 저장된다. 판매 전이면 테스트 없이도 저장되지만 판매 시작 조건(테스트)이 지워진다.
 */
export function DeliveryPanel({ p }: { p: AdminProduct }) {
  const canEdit = useCan("ops");
  const saved = deliveryOf(p);
  const [form, setForm] = useState<DeliveryConfig>(saved);
  const [phone, setPhone] = useState("");
  const [tested, setTested] = useState<{ config: DeliveryConfig; result: DeliveryTest } | null>(null);
  const templates = useMmsTemplates();
  const test = useProductDeliveryTest(p.id);
  const save = useSaveProductDelivery(p.id);

  // 저장 뒤 서버 값으로 맞춘다
  const savedKey = JSON.stringify(saved);
  useEffect(() => setForm(deliveryOf(p)), [savedKey]); // eslint-disable-line react-hooks/exhaustive-deps

  const set = (patch: Partial<DeliveryConfig>) => setForm((f) => ({ ...f, ...patch }));
  const changed = !sameDelivery(form, saved);
  const testMatches = !!tested && sameDelivery(tested.config, form);
  const onSale = p.status === "on_sale";
  const published = (templates.data ?? []).filter((t) => t.publishedVersion != null && t.status !== "archived");
  const direct = p.source === "direct";
  const blockedReason = !canEdit
    ? "운영 권한이 있어야 바꿀 수 있어요"
    : onSale && changed && !testMatches
      ? "판매 중이에요. 바꿀 설정으로 테스트 발송을 먼저 해 주세요"
      : null;
  const canSave = canEdit && !save.isPending && (changed || (testMatches && !p.deliveryTestedAt)) && !blockedReason;

  return (
    <section className="panel stack" aria-label="발송 설정">
      <div className="row" style={{ justifyContent: "space-between" }}>
        <h2 style={{ margin: 0 }}>발송 설정</h2>
        {p.deliveryTestedAt ? (
          <span className="badge ok">테스트 완료 {new Date(p.deliveryTestedAt).toLocaleDateString("ko-KR")}</span>
        ) : (
          <span className="badge warn">테스트 발송 필요</span>
        )}
      </div>

      <fieldset className="choices" disabled={!canEdit} aria-label="발송 방식">
        {Object.entries(DELIVERY_MODE_LABELS).map(([mode, label]) => {
          const off = direct && mode !== "link";
          return (
            <label key={mode} className={`choice${form.deliveryMode === mode ? " on" : ""}${off ? " off" : ""}`}>
              <input type="radio" name="deliveryMode" value={mode} checked={form.deliveryMode === mode} disabled={off}
                onChange={() => set({ deliveryMode: mode })} />
              {label}
            </label>
          );
        })}
      </fieldset>
      {direct && <p className="muted small" style={{ margin: 0 }}>직접 계약 이용권은 쿠폰 페이지에서 직원 확인을 하므로 링크 방식만 쓸 수 있어요.</p>}

      {form.deliveryMode === "mms_image" && (
        <label className="field">
          바코드 템플릿 (게시된 것만)
          <div className="row">
            <select value={form.mmsTemplateId ?? ""} onChange={(e) => set({ mmsTemplateId: e.target.value || null })} disabled={!canEdit}
              aria-label="바코드 템플릿" style={{ flex: 1 }}>
              <option value="">고르세요</option>
              {published.map((t) => (
                <option key={t.id} value={t.id}>{t.name} (v{t.publishedVersion})</option>
              ))}
            </select>
            {form.mmsTemplateId && <Link className="small" to={`/mms-templates/${form.mmsTemplateId}`}>템플릿 보기</Link>}
          </div>
        </label>
      )}

      <div className="row" style={{ alignItems: "flex-start" }}>
        <label className="field" style={{ flex: 1 }}>
          제휴 상품명 ({(form.mmsDisplayName ?? "").length}/40, 비우면 상품명)
          <input value={form.mmsDisplayName ?? ""} maxLength={40} disabled={!canEdit} placeholder={p.name}
            onChange={(e) => set({ mmsDisplayName: e.target.value })} aria-label="제휴 상품명" />
        </label>
        <label className="field" style={{ flex: 1 }}>
          사용처 문구 ({(form.mmsUsagePlace ?? "").length}/60)
          <input value={form.mmsUsagePlace ?? ""} maxLength={60} disabled={!canEdit} placeholder="비우면 가맹점명·브랜드"
            onChange={(e) => set({ mmsUsagePlace: e.target.value })} aria-label="사용처 문구" />
        </label>
      </div>

      <div className="panel-inner stack">
        <p className="muted small" style={{ margin: 0 }}>
          실제 쿠폰 도착 메시지와 같은 문구·이미지를 샘플 쿠폰번호로 보내요. 받은 메시지를 확인한 뒤 저장하세요.
        </p>
        <div className="row">
          <input type="tel" placeholder="운영자 휴대폰 번호" value={phone} onChange={(e) => setPhone(e.target.value)}
            aria-label="테스트 받을 번호" disabled={!canEdit} />
          <button className="btn" disabled={!canEdit || !phone || test.isPending}
            onClick={() => {
              const config = normalizeDelivery(form);
              test.mutate({ ...config, phone }, { onSuccess: (result) => setTested({ config, result }) });
            }}>
            {test.isPending ? "보내는 중…" : "이 설정으로 테스트 발송"}
          </button>
        </div>
        {test.isError && <p className="err" role="alert">{errorMessage(test.error)}</p>}
        {tested && (
          <div className={`test-result${testMatches ? "" : " stale"}`} role="status" aria-label="테스트 발송 결과">
            <p className="small" style={{ margin: 0 }}>
              <strong>{tested.result.toMasked}</strong>로 {CHANNEL[tested.result.channel] ?? tested.result.channel} 보냈어요
              {tested.result.imageBytes != null && ` · 이미지 ${kb(tested.result.imageBytes)}`}
              {!testMatches && " — 그 뒤 설정을 바꿨어요. 다시 테스트해야 저장돼요"}
            </p>
            <pre className="sms">{tested.result.text}</pre>
            {tested.result.fallbackText && (
              <>
                <p className="muted small" style={{ margin: 0 }}>알림톡을 못 받으면 대체 문자</p>
                <pre className="sms">{tested.result.fallbackText}</pre>
              </>
            )}
          </div>
        )}
      </div>

      <div className="row">
        <button className="btn primary" disabled={!canSave}
          onClick={() => save.mutate({ ...normalizeDelivery(form), testId: testMatches ? tested!.result.testId : null })}>
          {save.isPending ? "저장 중…" : "발송 설정 저장"}
        </button>
        {changed && <button className="btn" onClick={() => setForm(saved)}>되돌리기</button>}
        {blockedReason && changed && <span className="muted small">{blockedReason}</span>}
        {!blockedReason && changed && !onSale && !testMatches && (
          <span className="muted small">테스트 없이 저장하면 판매 시작 전에 다시 테스트해야 해요</span>
        )}
        {save.isSuccess && !changed && <span className="ok-msg small" role="status">저장했어요</span>}
      </div>
      {save.isError && <p className="err" role="alert">{errorMessage(save.error)}</p>}
    </section>
  );
}
