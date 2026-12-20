// 운영 어드민(웹 전용) API 훅 — `/api/admin/v1`. 운영자 토큰은 탭을 닫으면 사라지게 sessionStorage에 둔다(앱에서 쓰지 않음).
import { createContext, createElement, useContext, type ReactNode } from "react";
import { keepPreviousData, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import createClient, { type Middleware } from "openapi-fetch";
import type { components, paths } from "./schema";
import { ApiError, unwrap } from "./client";

type S = components["schemas"];
export type AdminUser = S["AdminUser"];
export type AdminProduct = S["AdminProduct"];
export type MmsDraft = S["Draft"];
export type MmsTemplateSummary = S["TemplateSummary"];
export type MmsTemplateDetail = S["TemplateDetail"];
export type MmsPreview = S["Preview"];
export type MmsVersion = S["VersionInfo"];
export type ProductMmsPreview = S["ProductMmsPreview"];
export type Uploaded = S["Uploaded"];
export type DeliveryConfig = S["DeliveryConfig"];
export type DeliveryTest = S["DeliveryTest"];
export type DetailBlock = S["DetailBlock"];
export type DetailBlockView = S["DetailBlockView"];
export type DetailDraft = S["DetailDraft"];
export type BannedWord = S["BannedWord"];
export type AdminOrderSummary = S["AdminOrderSummary"];
export type AdminOrderDetail = S["AdminOrderDetail"];
export type AdminCouponSummary = S["AdminCouponSummary"];
export type AdminCouponDetail = S["AdminCouponDetail"];
export type AdminNotification = S["AdminNotificationView"];

/** 레이아웃 요소 (mms_render `Element`) */
export type LayoutElement = {
  type: "product_image" | "logo" | "rect" | "text" | "barcode" | "coupon_code";
  x: number;
  y: number;
  w: number;
  h: number;
  value?: string;
  size?: number;
  minSize?: number;
  bold?: boolean;
  color?: string;
  align?: "left" | "center" | "right";
};
export type Layout = { background?: string; elements: LayoutElement[] };

export type TokenStore = { get(): string | null; set(token: string | null): void };

export function sessionTokenStore(key = "yeogi.admin.token"): TokenStore {
  return {
    get: () => (typeof sessionStorage === "undefined" ? null : sessionStorage.getItem(key)),
    set: (t) => {
      if (typeof sessionStorage === "undefined") return;
      if (t) sessionStorage.setItem(key, t);
      else sessionStorage.removeItem(key);
    },
  };
}

export function createAdminClient(baseUrl: string, tokens: TokenStore, onUnauthorized?: () => void) {
  const auth: Middleware = {
    onRequest({ request }) {
      const t = tokens.get();
      if (t) request.headers.set("Authorization", `Bearer ${t}`);
      return request;
    },
    onResponse({ response, request }) {
      if (response.status === 401 && !request.url.endsWith("/auth/login")) {
        tokens.set(null);
        onUnauthorized?.();
      }
      return response;
    },
  };
  const api = createClient<paths>({ baseUrl });
  api.use(auth);
  /** 이미지 파일 그대로 올리기 (JPG·PNG·WebP) */
  async function upload(path: string, file: Blob): Promise<Uploaded> {
    const t = tokens.get();
    const res = await fetch(baseUrl + path, {
      method: "POST",
      headers: { "Content-Type": file.type || "application/octet-stream", ...(t ? { Authorization: `Bearer ${t}` } : {}) },
      body: file,
    });
    const body = await res.json().catch(() => ({}));
    if (res.status === 401) {
      tokens.set(null);
      onUnauthorized?.();
    }
    if (!res.ok) throw new ApiError(res.status, body);
    return body as Uploaded;
  }
  /** CSV 같은 첨부 파일 받기: 인증 헤더를 붙여 blob으로 받고 파일 이름은 Content-Disposition에서 */
  async function download(path: string): Promise<{ blob: Blob; filename: string }> {
    const t = tokens.get();
    const res = await fetch(baseUrl + path, { headers: t ? { Authorization: `Bearer ${t}` } : {} });
    if (res.status === 401) {
      tokens.set(null);
      onUnauthorized?.();
    }
    if (!res.ok) throw new ApiError(res.status, await res.json().catch(() => ({})));
    const cd = res.headers.get("Content-Disposition") ?? "";
    const m = /filename="?([^";]+)"?/.exec(cd);
    return { blob: await res.blob(), filename: m?.[1] ?? "download.csv" };
  }
  return { api, tokens, upload, download };
}

export type AdminClient = ReturnType<typeof createAdminClient>;

const Ctx = createContext<AdminClient | null>(null);

export function AdminProvider({ client, children }: { client: AdminClient; children: ReactNode }) {
  return createElement(Ctx.Provider, { value: client }, children);
}

function useAdmin(): AdminClient {
  const c = useContext(Ctx);
  if (!c) throw new Error("AdminProvider가 필요해요");
  return c;
}

export const adminKeys = {
  me: ["admin", "me"] as const,
  products: (q: string, mode: string, page = 1) => ["admin", "products", q, mode, page] as const,
  product: (id: string) => ["admin", "product", id] as const,
  templates: ["admin", "mms-templates"] as const,
  bannedWords: ["admin", "banned-words"] as const,
  orders: (q: string, status: string, page = 1) => ["admin", "orders", q, status, page] as const,
  order: (no: string) => ["admin", "order", no] as const,
  coupons: (phone: string, code: string) => ["admin", "coupons", phone, code] as const,
  coupon: (id: string) => ["admin", "coupon", id] as const,
  notifications: (status: string, page = 1) => ["admin", "notifications", status, page] as const,
  refunds: (status: string, kind: string, overdue: boolean, batch: string, page = 1) => ["admin", "refunds", status, kind, overdue, batch, page] as const,
  merchants: (q: string, page = 1) => ["admin", "merchants", q, page] as const,
  merchantRefund: (id: string) => ["admin", "merchant-refund", id] as const,
  vendors: ["admin", "vendors"] as const,
  vendorRefund: (id: string) => ["admin", "vendor-refund", id] as const,
  refund: (id: string) => ["admin", "refund", id] as const,
  settlements: (month: string, status: string, page = 1) => ["admin", "settlements", month, status, page] as const,
  settlement: (id: string) => ["admin", "settlement", id] as const,
  settleAccount: (id: string) => ["admin", "settle-account", id] as const,
  partnerSettlements: (month: string, kind: string, status: string, page = 1) =>
    ["admin", "partner-settlements", month, kind, status, page] as const,
  partnerSettlement: (id: string) => ["admin", "partner-settlement", id] as const,
  flightAffiliate: (month: string) => ["admin", "flight-affiliate", month] as const,
  merchantAccounts: (id: string) => ["admin", "merchant-accounts", id] as const,
  partnerNotices: (id: string, page: number) => ["admin", "partner-notices", id, page] as const,
  expiryNotice: ["admin", "settings", "expiry-notice"] as const,
  template: (id: string) => ["admin", "mms-template", id] as const,
  versions: (id: string) => ["admin", "mms-template", id, "versions"] as const,
};

export function useAdminLogin() {
  const { api, tokens } = useAdmin();
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (body: { email: string; password: string; otp: string }) => unwrap(api.POST("/api/admin/v1/auth/login", { body })),
    onSuccess: (r) => {
      tokens.set(r.token);
      qc.setQueryData(adminKeys.me, r.admin);
    },
  });
}

/** 로그아웃: 서버 세션을 끊고(`all`이면 모든 기기) 토큰을 지운다. 서버가 안 받아도 이 브라우저에서는 지운다 */
export function useAdminLogout() {
  const { api, tokens } = useAdmin();
  const qc = useQueryClient();
  return async (all = false) => {
    try {
      if (tokens.get()) await api.POST("/api/admin/v1/auth/logout", { params: { query: { all } } });
    } finally {
      tokens.set(null);
      qc.clear();
    }
  };
}

export function useAdminMe() {
  const { api, tokens } = useAdmin();
  return useQuery({
    queryKey: adminKeys.me,
    queryFn: () => unwrap(api.GET("/api/admin/v1/me")),
    enabled: !!tokens.get(),
    retry: false,
  });
}

/** 상품 목록 한 쪽 (`size`는 100까지) */
export function useAdminProducts(q: string, deliveryMode = "", page = 1, size?: number) {
  const { api } = useAdmin();
  return useQuery({
    queryKey: [...adminKeys.products(q, deliveryMode, page), size ?? 0],
    queryFn: () =>
      unwrap(api.GET("/api/admin/v1/products", { params: { query: { q: q || undefined, deliveryMode: deliveryMode || undefined, page, size } } })),
    placeholderData: keepPreviousData,
  });
}

export function useAdminProduct(id: string) {
  const { api } = useAdmin();
  return useQuery({
    queryKey: adminKeys.product(id),
    queryFn: () => unwrap(api.GET("/api/admin/v1/products/{id}", { params: { path: { id } } })),
  });
}

/** slot: main(대표) · gallery(추가, 끝에 붙음) · mms(MMS 합성용) · detail(상세 블록용 — 블록 저장 때 붙음) */
export function useUploadProductImage(id: string, slot: "main" | "gallery" | "mms" | "detail") {
  const { upload } = useAdmin();
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (file: Blob) =>
      upload(slot === "mms" ? `/api/admin/v1/products/${id}/mms-image` : `/api/admin/v1/products/${id}/images?slot=${slot}`, file),
    onSuccess: () => {
      qc.invalidateQueries({ queryKey: adminKeys.product(id) });
      qc.invalidateQueries({ queryKey: ["admin", "products"] });
    },
  });
}

export function useProductMmsPreview(id: string) {
  const { api } = useAdmin();
  return useMutation({
    mutationFn: () => unwrap(api.POST("/api/admin/v1/products/{id}/mms-preview", { params: { path: { id } } })),
  });
}

/** 이 설정으로 테스트 발송 (실제 쿠폰 도착 메시지와 같은 조립, 샘플 쿠폰번호) */
export function useProductDeliveryTest(id: string) {
  const { api } = useAdmin();
  return useMutation({
    mutationFn: (body: DeliveryConfig & { phone: string }) =>
      unwrap(api.POST("/api/admin/v1/products/{id}/test-send", { params: { path: { id } }, body })),
  });
}

/** 발송 설정 저장. 판매 중이면 같은 설정의 testId가 필요하다 */
export function useSaveProductDelivery(id: string) {
  const { api } = useAdmin();
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (body: DeliveryConfig & { testId?: string | null }) =>
      unwrap(api.PUT("/api/admin/v1/products/{id}/delivery", { params: { path: { id } }, body })),
    onSuccess: (p) => {
      qc.setQueryData(adminKeys.product(id), p);
      qc.invalidateQueries({ queryKey: ["admin", "products"] });
    },
  });
}

/** 추가 이미지 순서·빼기와 상세 블록 저장 */
export function useSaveProductDetail(id: string) {
  const { api } = useAdmin();
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (body: { gallery: string[]; detailBlocks: DetailBlock[] }) =>
      unwrap(api.PUT("/api/admin/v1/products/{id}/detail", { params: { path: { id } }, body })),
    onSuccess: (p) => {
      qc.setQueryData(adminKeys.product(id), p);
      qc.invalidateQueries({ queryKey: ["admin", "products"] });
    },
  });
}

/** 상세 확인(초안 반영)·반려·초안 버리기 (BR-76·77) */
export function useProductDetailReview(id: string) {
  const { api } = useAdmin();
  const qc = useQueryClient();
  const done = (p: AdminProduct) => {
    qc.setQueryData(adminKeys.product(id), p);
    qc.invalidateQueries({ queryKey: ["admin", "products"] });
  };
  const path = { params: { path: { id } } };
  return {
    review: useMutation({
      mutationFn: (draftAt: string | null) =>
        unwrap(api.POST("/api/admin/v1/products/{id}/detail/review", { ...path, body: { draftAt } })),
      onSuccess: done,
    }),
    reject: useMutation({
      mutationFn: (b: { draftAt: string | null; reason: string }) =>
        unwrap(api.POST("/api/admin/v1/products/{id}/detail/reject", { ...path, body: b })),
      onSuccess: done,
    }),
    discard: useMutation({
      mutationFn: () => unwrap(api.DELETE("/api/admin/v1/products/{id}/detail/draft", path)),
      onSuccess: done,
    }),
  };
}

/** 주문 검색: 주문번호·휴대폰 번호·구매자 이름. 비우면 최근 주문 */
export function useAdminOrders(q: string, status = "", page = 1) {
  const { api } = useAdmin();
  return useQuery({
    queryKey: adminKeys.orders(q, status, page),
    queryFn: () => unwrap(api.GET("/api/admin/v1/orders", { params: { query: { q: q || undefined, status: status || undefined, page } } })),
    placeholderData: keepPreviousData,
  });
}

export function useAdminOrder(orderNo: string) {
  const { api } = useAdmin();
  return useQuery({
    queryKey: adminKeys.order(orderNo),
    queryFn: () => unwrap(api.GET("/api/admin/v1/orders/{orderNo}", { params: { path: { orderNo } } })),
  });
}

/** 쿠폰 검색: 받는 분 번호 또는 쿠폰번호 (둘 다 비면 부르지 않는다) */
export function useAdminCoupons(phone: string, code: string) {
  const { api } = useAdmin();
  return useQuery({
    queryKey: adminKeys.coupons(phone, code),
    queryFn: () => unwrap(api.GET("/api/admin/v1/coupons", { params: { query: { phone: phone || undefined, code: code || undefined } } })),
    enabled: !!(phone || code),
  });
}

export function useAdminCoupon(id: string) {
  const { api } = useAdmin();
  return useQuery({
    queryKey: adminKeys.coupon(id),
    queryFn: () => unwrap(api.GET("/api/admin/v1/coupons/{id}", { params: { path: { id } } })),
  });
}

/** 쿠폰번호 원문 보기 (사유 필수, 감사 로그) */
export function useRevealCouponCode(id: string) {
  const { api } = useAdmin();
  return useMutation({
    mutationFn: (reason: string) => unwrap(api.POST("/api/admin/v1/coupons/{id}/reveal-code", { params: { path: { id } }, body: { reason } })),
  });
}

/** 운영자 재발송 (같은 번호·같은 방식, 하루 3번) */
/** 링크 재발급 (BR-24): 이전 링크는 410, 새 링크를 받는 분에게 보낸다 */
export function useReissueCouponLink(id: string) {
  const { api } = useAdmin();
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (body: { reason: string; leakSuspected: boolean }) =>
      unwrap(api.POST("/api/admin/v1/coupons/{id}/reissue-link", { params: { path: { id } }, body })),
    onSuccess: () => {
      qc.invalidateQueries({ queryKey: adminKeys.coupon(id) });
      qc.invalidateQueries({ queryKey: ["admin", "order"] });
      qc.invalidateQueries({ queryKey: ["admin", "notifications"] });
    },
  });
}

export function useResendCoupon(id: string) {
  const { api } = useAdmin();
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (reason: string) => unwrap(api.POST("/api/admin/v1/coupons/{id}/resend", { params: { path: { id } }, body: { reason } })),
    onSuccess: () => {
      qc.invalidateQueries({ queryKey: adminKeys.coupon(id) });
      qc.invalidateQueries({ queryKey: ["admin", "order"] });
      qc.invalidateQueries({ queryKey: ["admin", "notifications"] });
    },
  });
}

export function useAdminNotifications(status = "failed", page = 1) {
  const { api } = useAdmin();
  return useQuery({
    queryKey: adminKeys.notifications(status, page),
    queryFn: () => unwrap(api.GET("/api/admin/v1/notifications", { params: { query: { status, page } } })),
    placeholderData: keepPreviousData,
  });
}

export const ORDER_STATUS_LABELS: Record<string, string> = {
  pending_payment: "결제 대기",
  paid: "결제 완료",
  partially_refunded: "부분 환불",
  refunded: "환불",
  payment_failed: "결제 실패",
  expired: "결제 기한 지남",
};

export const COUPON_STATUS_LABELS: Record<string, string> = {
  issuing: "발급 중",
  active: "사용 가능",
  used: "사용함",
  expired: "만료",
  cancelled: "취소",
  refund_pending: "환불 진행",
  refunded: "환불",
  issue_failed: "발급 실패",
};

export const NOTIFICATION_STATUS_LABELS: Record<string, string> = {
  queued: "대기",
  sending: "보내는 중",
  accepted: "접수",
  delivered: "도달",
  failed: "실패",
};

export function useBannedWords() {
  const { api } = useAdmin();
  return useQuery({ queryKey: adminKeys.bannedWords, queryFn: () => unwrap(api.GET("/api/admin/v1/banned-words")) });
}

export function useAddBannedWord() {
  const { api } = useAdmin();
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (body: { word: string; note?: string | null }) => unwrap(api.POST("/api/admin/v1/banned-words", { body })),
    onSuccess: () => qc.invalidateQueries({ queryKey: adminKeys.bannedWords }),
  });
}

export function useRemoveBannedWord() {
  const { api } = useAdmin();
  const qc = useQueryClient();
  return useMutation({
    mutationFn: async (id: string) => {
      const r = await api.DELETE("/api/admin/v1/banned-words/{id}", { params: { path: { id } } });
      if (!r.response.ok) throw new ApiError(r.response.status, (r.error ?? {}) as ConstructorParameters<typeof ApiError>[1]);
    },
    onSuccess: () => qc.invalidateQueries({ queryKey: adminKeys.bannedWords }),
  });
}

/** 글을 넣어 걸리는 금칙어 확인 */
export function useCheckBannedWords() {
  const { api } = useAdmin();
  return useMutation({
    mutationFn: (text: string) => unwrap(api.POST("/api/admin/v1/banned-words/check", { body: { text } })),
  });
}

export function useMmsTemplates() {
  const { api } = useAdmin();
  return useQuery({ queryKey: adminKeys.templates, queryFn: () => unwrap(api.GET("/api/admin/v1/mms-templates")) });
}

export function useMmsTemplate(id: string) {
  const { api } = useAdmin();
  return useQuery({
    queryKey: adminKeys.template(id),
    queryFn: () => unwrap(api.GET("/api/admin/v1/mms-templates/{id}", { params: { path: { id } } })),
  });
}

export function useCreateMmsTemplate() {
  const { api } = useAdmin();
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (body: { name: string; preset: string; barcodeFormat: string }) => unwrap(api.POST("/api/admin/v1/mms-templates", { body })),
    onSuccess: () => qc.invalidateQueries({ queryKey: adminKeys.templates }),
  });
}

function useTemplateMutation<V>(id: string, fn: (api: AdminClient["api"], v: V) => Promise<MmsTemplateDetail>) {
  const { api } = useAdmin();
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (v: V) => fn(api, v),
    onSuccess: (d) => {
      qc.setQueryData(adminKeys.template(id), d);
      qc.invalidateQueries({ queryKey: adminKeys.templates });
      qc.invalidateQueries({ queryKey: adminKeys.versions(id) });
    },
  });
}

export function useSaveMmsTemplate(id: string) {
  return useTemplateMutation(id, (api, body: { name?: string; draft: MmsDraft }) =>
    unwrap(api.PUT("/api/admin/v1/mms-templates/{id}", { params: { path: { id } }, body })),
  );
}

export function usePublishMmsTemplate(id: string) {
  return useTemplateMutation(id, (api, scanChecked: boolean) =>
    unwrap(api.POST("/api/admin/v1/mms-templates/{id}/publish", { params: { path: { id } }, body: { scanChecked } })),
  );
}

export function useRepublishMmsTemplate(id: string) {
  return useTemplateMutation(id, (api, version: number) =>
    unwrap(api.POST("/api/admin/v1/mms-templates/{id}/republish", { params: { path: { id }, query: { version } } })),
  );
}

export function usePreviewMmsTemplate(id: string) {
  const { api } = useAdmin();
  return useMutation({
    mutationFn: (body: { draft?: MmsDraft; productId?: string }) =>
      unwrap(api.POST("/api/admin/v1/mms-templates/{id}/preview", { params: { path: { id } }, body })),
  });
}

export function useTestSendMmsTemplate(id: string) {
  const { api } = useAdmin();
  return useMutation({
    mutationFn: (body: { phone: string; productId?: string }) =>
      unwrap(api.POST("/api/admin/v1/mms-templates/{id}/test-send", { params: { path: { id } }, body })),
  });
}

export function useMmsVersions(id: string) {
  const { api } = useAdmin();
  return useQuery({
    queryKey: adminKeys.versions(id),
    queryFn: () => unwrap(api.GET("/api/admin/v1/mms-templates/{id}/versions", { params: { path: { id } } })),
  });
}

// ── 생성기 화면 도우미 (순수 함수, 테스트 있음) ──

export const ELEMENT_LABELS: Record<LayoutElement["type"], string> = {
  product_image: "상품 이미지",
  logo: "서비스 로고",
  rect: "색 띠",
  text: "문구",
  barcode: "바코드",
  coupon_code: "쿠폰번호 숫자",
};

export const PRESET_LABELS: Record<string, string> = {
  image_top: "상품 이미지 위 + 바코드 아래",
  brand_color: "브랜드 색 배경 + 가운데 바코드",
  image_full: "상품 이미지 전체 + 흰 카드",
};

/** 문구에 넣을 수 있는 값 (BR-25g) */
export const TEXT_VARIABLES: [string, string][] = [
  ["{brand}", "브랜드명"],
  ["{display_name}", "제휴 상품명"],
  ["{valid_until}", "유효기간"],
  ["{usage_place}", "사용처"],
  ["{service_name}", "서비스 이름"],
];

/** 바코드·쿠폰번호는 뺄 수 없다 (DB 제약·BR-25g) */
export function isRequiredElement(t: LayoutElement["type"]): boolean {
  return t === "barcode" || t === "coupon_code";
}

export function draftLayout(d: MmsDraft): Layout {
  return d.layout as unknown as Layout;
}

/** i번째 요소를 고친 새 초안 (숫자는 정수로) */
export function patchElement(d: MmsDraft, i: number, patch: Partial<LayoutElement>): MmsDraft {
  const layout = draftLayout(d);
  const fixed: Partial<LayoutElement> = { ...patch };
  for (const k of ["x", "y", "w", "h", "size", "minSize"] as const) {
    const v = fixed[k];
    if (typeof v === "number") fixed[k] = Math.max(0, Math.round(v));
  }
  const elements = layout.elements.map((e, k) => (k === i ? { ...e, ...fixed } : e));
  return { ...d, layout: { ...layout, elements } as unknown as MmsDraft["layout"] };
}

/** 요소 빼기 (필수 요소는 그대로) */
export function removeElement(d: MmsDraft, i: number): MmsDraft {
  const layout = draftLayout(d);
  const e = layout.elements[i];
  if (!e || isRequiredElement(e.type)) return d;
  return { ...d, layout: { ...layout, elements: layout.elements.filter((_, k) => k !== i) } as unknown as MmsDraft["layout"] };
}

/** 문구 요소 더하기 (아래쪽 빈 곳에) */
export function addTextElement(d: MmsDraft, value = "매장 직원에게 이 화면을 보여 주세요"): MmsDraft {
  const layout = draftLayout(d);
  const el: LayoutElement = { type: "text", x: 40, y: Math.max(0, d.canvasH - 120), w: Math.max(40, d.canvasW - 80), h: 34, value, size: 22, minSize: 16, align: "center", color: "#5C5852" };
  return { ...d, layout: { ...layout, elements: [...layout.elements, el] } as unknown as MmsDraft["layout"] };
}

/** "12.3KB" */
export function kb(bytes: number): string {
  return `${(bytes / 1024).toFixed(1)}KB`;
}

export const DELIVERY_MODE_LABELS: Record<string, string> = {
  link: "쿠폰 페이지 링크 (알림톡 → 문자)",
  mms_image: "바코드 이미지 (MMS → 문자)",
  text_code: "쿠폰번호 문자 (LMS → SMS)",
};

/** 서버와 같은 정리: 앞뒤 공백, 빈 값은 없음, 템플릿은 바코드 이미지 방식에서만 */
export function normalizeDelivery(c: DeliveryConfig): DeliveryConfig {
  const clean = (v?: string | null) => (v ?? "").trim() || null;
  return {
    deliveryMode: c.deliveryMode,
    mmsTemplateId: c.deliveryMode === "mms_image" ? c.mmsTemplateId || null : null,
    mmsDisplayName: clean(c.mmsDisplayName),
    mmsUsagePlace: clean(c.mmsUsagePlace),
  };
}

export function deliveryOf(p: AdminProduct): DeliveryConfig {
  return normalizeDelivery({
    deliveryMode: p.deliveryMode,
    mmsTemplateId: p.mmsTemplateId,
    mmsDisplayName: p.mmsDisplayName,
    mmsUsagePlace: p.mmsUsagePlace,
  });
}

export function sameDelivery(a: DeliveryConfig, b: DeliveryConfig): boolean {
  const x = normalizeDelivery(a);
  const y = normalizeDelivery(b);
  return (
    x.deliveryMode === y.deliveryMode &&
    x.mmsTemplateId === y.mmsTemplateId &&
    x.mmsDisplayName === y.mmsDisplayName &&
    x.mmsUsagePlace === y.mmsUsagePlace
  );
}

/** 목록에서 i번째를 위(-1)·아래(+1)로 옮긴 새 배열. 끝이면 그대로 */
export function moveItem<T>(list: readonly T[], i: number, dir: -1 | 1): T[] {
  const j = i + dir;
  if (i < 0 || i >= list.length || j < 0 || j >= list.length) return [...list];
  const out = [...list];
  const tmp = out[i] as T;
  out[i] = out[j] as T;
  out[j] = tmp;
  return out;
}

/** 저장할 블록 모양 (화면용 url 빼기) */
export function blocksForSave(blocks: readonly DetailBlockView[]): DetailBlock[] {
  return blocks.map((b): DetailBlock => {
    if (b.type === "image") return { type: "image", key: b.key ?? "", alt: (b.alt ?? "").trim() };
    if (b.type === "notice") {
      const title = (b.title ?? "").trim();
      return { type: "notice", text: (b.text ?? "").trim(), ...(title ? { title } : {}) };
    }
    return { type: "text", text: (b.text ?? "").trim() };
  });
}


// ---------- 환불 (BR-40·42) ----------

export type AdminRefundSummary = S["AdminRefundSummary"];
export type AdminRefundDetail = S["AdminRefundDetail"];

export function useAdminRefunds(status = "open", kind = "", overdue = false, batch = "", page = 1) {
  const { api } = useAdmin();
  return useQuery({
    queryKey: adminKeys.refunds(status, kind, overdue, batch, page),
    queryFn: () =>
      unwrap(
        api.GET("/api/admin/v1/refunds", {
          params: { query: { status, kind: kind || undefined, overdue: overdue || undefined, batch: batch || undefined, page } },
        }),
      ),
    placeholderData: keepPreviousData,
  });
}

export function useAdminRefund(id: string) {
  const { api } = useAdmin();
  return useQuery({
    queryKey: adminKeys.refund(id),
    enabled: !!id,
    queryFn: () => unwrap(api.GET("/api/admin/v1/refunds/{id}", { params: { path: { id } } })),
  });
}

/** 승인·예금주 확인·지급 완료·거절·확인 필요 판단. 성공하면 상세를 응답으로 바꾼다 */
export function useRefundAction(id: string) {
  const { api } = useAdmin();
  const qc = useQueryClient();
  const path = { params: { path: { id } } };
  return useMutation({
    mutationFn: (
      a:
        | { type: "approve" | "verify-holder" | "paid" }
        | { type: "holder-check"; result: "verified" | "mismatch" | "not_found"; memo: string }
        | { type: "reject"; reason: string }
        | { type: "resolve"; action: "retry" | "vendor_cancelled"; reason: string },
    ) => {
      switch (a.type) {
        case "approve":
          return unwrap(api.POST("/api/admin/v1/refunds/{id}/approve", path));
        case "verify-holder":
          return unwrap(api.POST("/api/admin/v1/refunds/{id}/verify-holder", path));
        case "holder-check":
          return unwrap(api.POST("/api/admin/v1/refunds/{id}/holder-check", { ...path, body: { result: a.result, memo: a.memo } }));
        case "paid":
          return unwrap(api.POST("/api/admin/v1/refunds/{id}/paid", path));
        case "reject":
          return unwrap(api.POST("/api/admin/v1/refunds/{id}/reject", { ...path, body: { reason: a.reason } }));
        case "resolve":
          return unwrap(api.POST("/api/admin/v1/refunds/{id}/resolve", { ...path, body: { action: a.action, reason: a.reason } }));
      }
    },
    onSuccess: (d) => {
      qc.setQueryData(adminKeys.refund(id), d);
      qc.invalidateQueries({ queryKey: ["admin", "refunds"] });
      qc.invalidateQueries({ queryKey: ["admin", "coupon"] });
      qc.invalidateQueries({ queryKey: ["admin", "order"] });
    },
  });
}

/** 이체할 계좌 원문 (지급 담당, 사유) */
export function useRevealRefundAccount(id: string) {
  const { api } = useAdmin();
  return useMutation({
    mutationFn: (reason: string) =>
      unwrap(api.POST("/api/admin/v1/refunds/{id}/reveal-account", { params: { path: { id } }, body: { reason } })),
  });
}

export const REFUND_STATUS_LABELS: Record<string, string> = {
  requested: "접수",
  vendor_cancelling: "벤더 취소 중",
  approved: "승인",
  processing: "카드 취소 중",
  needs_review: "확인 필요",
  completed: "완료",
  rejected: "거절",
};

export const REFUND_KIND_LABELS: Record<string, string> = {
  withdrawal_7d: "7일 청약철회",
  after_expiry: "만료 후 환불",
  issue_failed: "발급 실패",
  booking_cancel: "예약 취소",
  booking_failed: "예약 실패",
  supplier_cancel: "공급사 취소",
  merchant_unavailable: "사용 불가",
  withdrawal_member: "탈퇴 회원",
  transferee: "선물 받은 분",
  admin: "운영자",
};

export const HOLDER_CHECK_LABELS: Record<string, string> = {
  pending: "확인 전",
  verified: "확인됨",
  mismatch: "예금주 다름",
  not_found: "없는 계좌",
};

// ── 만료 통지 설정 (BR-50) ──
export type ExpiryNoticeSettings = S["ExpiryNoticeSettings"];
export type ExpiryNoticeOverview = S["ExpiryNoticeOverview"];
export type ExpiryRunSummary = S["ExpiryRunSummary"];

export function useExpiryNoticeSettings() {
  const { api } = useAdmin();
  return useQuery({
    queryKey: adminKeys.expiryNotice,
    queryFn: () => unwrap(api.GET("/api/admin/v1/settings/expiry-notice")),
  });
}

export function useSaveExpiryNoticeSettings() {
  const { api } = useAdmin();
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (body: ExpiryNoticeSettings) => unwrap(api.PUT("/api/admin/v1/settings/expiry-notice", { body })),
    onSuccess: (o) => qc.setQueryData(adminKeys.expiryNotice, o),
  });
}

export function useRunExpiryNotice() {
  const { api } = useAdmin();
  const qc = useQueryClient();
  return useMutation({
    mutationFn: () => unwrap(api.POST("/api/admin/v1/settings/expiry-notice/run")),
    onSuccess: () => qc.invalidateQueries({ queryKey: adminKeys.expiryNotice }),
  });
}

/** 회차 번호 → 이름 */
export const EXPIRY_ROUND_LABELS: Record<number, string> = { 1: "30일 전", 2: "7일 전", 3: "1일 전" };

export const EXPIRY_STATUS_LABELS: Record<string, string> = {
  pending: "대기",
  sent: "발송",
  delivered: "도달",
  failed: "실패",
  skipped_duplicate: "중복 생략",
};

// ── 가맹점 사용 불가 일괄 환불 (BR-43a) ──
export type MerchantSummary = S["MerchantSummary"];
export type MerchantRefundPreview = S["MerchantRefundPreview"];
export type RefundBatch = S["RefundBatch"];

export function useAdminMerchants(q = "", page = 1) {
  const { api } = useAdmin();
  return useQuery({
    queryKey: adminKeys.merchants(q, page),
    queryFn: () => unwrap(api.GET("/api/admin/v1/merchants", { params: { query: { q: q || undefined, page } } })),
    placeholderData: keepPreviousData,
  });
}

export function useMerchantRefundPreview(id: string) {
  const { api } = useAdmin();
  return useQuery({
    queryKey: adminKeys.merchantRefund(id),
    queryFn: () => unwrap(api.GET("/api/admin/v1/merchants/{id}/refund-all", { params: { path: { id } } })),
  });
}

export function useMerchantRefundAll(id: string) {
  const { api } = useAdmin();
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (body: { reason: string; expectedCount: number; skipVendorCancel?: boolean }) =>
      unwrap(api.POST("/api/admin/v1/merchants/{id}/refund-all", { params: { path: { id } }, body })),
    onSettled: () => {
      qc.invalidateQueries({ queryKey: adminKeys.merchantRefund(id) });
      qc.invalidateQueries({ queryKey: ["admin", "merchants"] });
      qc.invalidateQueries({ queryKey: ["admin", "refunds"] });
    },
  });
}

export type VendorSummary = S["VendorSummary"];
export type VendorRefundPreview = S["VendorRefundPreview"];

export function useAdminVendors() {
  const { api } = useAdmin();
  return useQuery({ queryKey: adminKeys.vendors, queryFn: () => unwrap(api.GET("/api/admin/v1/vendors")) });
}

export function useVendorRefundPreview(id: string) {
  const { api } = useAdmin();
  return useQuery({
    queryKey: adminKeys.vendorRefund(id),
    queryFn: () => unwrap(api.GET("/api/admin/v1/vendors/{id}/refund-all", { params: { path: { id } } })),
  });
}

export function useVendorRefundAll(id: string) {
  const { api } = useAdmin();
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (body: { reason: string; expectedCount: number; skipVendorCancel?: boolean }) =>
      unwrap(api.POST("/api/admin/v1/vendors/{id}/refund-all", { params: { path: { id } }, body })),
    onSettled: () => {
      qc.invalidateQueries({ queryKey: adminKeys.vendorRefund(id) });
      qc.invalidateQueries({ queryKey: adminKeys.vendors });
      qc.invalidateQueries({ queryKey: ["admin", "refunds"] });
    },
  });
}

export const MERCHANT_STATUS_LABELS: Record<string, string> = { active: "영업 중", suspended: "정지", terminated: "계약 종료" };

export const PRODUCT_STATUS_LABELS: Record<string, string> = { draft: "작성 중", on_sale: "판매 중", paused: "판매 중지", ended: "판매 종료" };

export type SettlementSummary = S["SettlementSummary"];
export type SettlementDetail = S["SettlementDetail"];
export type SettlementItem = S["SettlementItem"];
export type SettlementGenerateResult = S["GenerateResult"];
export type SettleAccountView = S["SettleAccountView"];

export const SETTLEMENT_STATUS_LABELS: Record<string, string> = { draft: "작성 중", confirmed: "확정", paid: "지급 완료" };

export function useSettlements(month: string, status = "", page = 1) {
  const { api } = useAdmin();
  return useQuery({
    queryKey: adminKeys.settlements(month, status, page),
    queryFn: () =>
      unwrap(
        api.GET("/api/admin/v1/settlements", {
          params: { query: { month: month || undefined, status: status || undefined, page } },
        }),
      ),
    placeholderData: keepPreviousData,
  });
}

export function useSettlement(id: string) {
  const { api } = useAdmin();
  return useQuery({
    queryKey: adminKeys.settlement(id),
    queryFn: () => unwrap(api.GET("/api/admin/v1/settlements/{id}", { params: { path: { id } } })),
  });
}

export function useGenerateSettlements() {
  const { api } = useAdmin();
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (month: string) =>
      unwrap(api.POST("/api/admin/v1/settlements/generate", { params: { query: { month } } })),
    onSettled: () => qc.invalidateQueries({ queryKey: ["admin", "settlements"] }),
  });
}

/** 확정(confirm) · 지급 완료(paid) */
export function useSettlementAction(id: string) {
  const { api } = useAdmin();
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (action: "confirm" | "paid") =>
      action === "confirm"
        ? unwrap(api.POST("/api/admin/v1/settlements/{id}/confirm", { params: { path: { id } } }))
        : unwrap(api.POST("/api/admin/v1/settlements/{id}/paid", { params: { path: { id } } })),
    onSuccess: (d) => qc.setQueryData(adminKeys.settlement(id), d),
    onSettled: () => qc.invalidateQueries({ queryKey: ["admin", "settlements"] }),
  });
}

export function useMerchantSettleAccount(id: string) {
  const { api } = useAdmin();
  return useQuery({
    queryKey: adminKeys.settleAccount(id),
    queryFn: () => unwrap(api.GET("/api/admin/v1/merchants/{id}/settle-account", { params: { path: { id } } })),
  });
}

export function useSetSettleAccount(id: string) {
  const { api } = useAdmin();
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (body: { bankCode: string; account: string; holder: string; manualConfirmed?: boolean }) =>
      unwrap(api.PUT("/api/admin/v1/merchants/{id}/settle-account", { params: { path: { id } }, body })),
    onSuccess: (d) => {
      qc.setQueryData(adminKeys.settleAccount(id), d);
      qc.invalidateQueries({ queryKey: ["admin", "settlements"] });
      qc.invalidateQueries({ queryKey: ["admin", "settlement"] });
    },
  });
}

/** 인증이 필요한 파일을 받아 브라우저 저장으로 넘김 */
export function useAdminDownload() {
  const { download } = useAdmin();
  return useMutation({
    mutationFn: async (path: string) => {
      const { blob, filename } = await download(path);
      const url = URL.createObjectURL(blob);
      const a = document.createElement("a");
      a.href = url;
      a.download = filename;
      document.body.appendChild(a);
      a.click();
      a.remove();
      setTimeout(() => URL.revokeObjectURL(url), 1000);
      return filename;
    },
  });
}

/** 정산 계좌 은행 목록 (공개 API를 어드민 클라이언트로) */
export function useAdminBanks() {
  const { api } = useAdmin();
  return useQuery({ queryKey: ["admin", "banks"], staleTime: Infinity, queryFn: () => unwrap(api.GET("/api/v1/banks")) });
}

export type PartnerSettlementSummary = S["PartnerSettlementSummary"];
export type PartnerSettlementLine = S["PartnerSettlementLine"];
export type AffiliateStatement = S["AffiliateStatement"];
export const PARTNER_KIND_LABELS: Record<string, string> = { vendor: "쿠폰 벤더", supplier: "숙소·렌터카 공급사" };
export const RECONCILE_LABELS: Record<string, string> = {
  pending: "정산서 전",
  matched: "일치",
  amount_diff: "금액 다름",
  missing_in_statement: "정산서에 없음",
  missing_in_ledger: "우리 원장에 없음",
};

/** 벤더·공급사 정산 목록 (BR-93): 원장의 매입 − 회수를 상대 정산서와 맞춘다 */
export function usePartnerSettlements(month: string, kind = "", status = "", page = 1) {
  const { api } = useAdmin();
  return useQuery({
    queryKey: adminKeys.partnerSettlements(month, kind, status, page),
    queryFn: () =>
      unwrap(
        api.GET("/api/admin/v1/partner-settlements", {
          params: { query: { month: month || undefined, kind: kind || undefined, status: status || undefined, page } },
        }),
      ),
    placeholderData: keepPreviousData,
  });
}

export function useGeneratePartnerSettlements() {
  const { api } = useAdmin();
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (month: string) =>
      unwrap(api.POST("/api/admin/v1/partner-settlements/generate", { params: { query: { month } } })),
    onSettled: () => qc.invalidateQueries({ queryKey: ["admin", "partner-settlements"] }),
  });
}

export function usePartnerSettlement(id: string) {
  const { api } = useAdmin();
  return useQuery({
    queryKey: adminKeys.partnerSettlement(id),
    queryFn: () => unwrap(api.GET("/api/admin/v1/partner-settlements/{id}", { params: { path: { id } } })),
  });
}

/** 정산서 올리기(CSV 본문) · 확정(차이 사유) · 지급 완료 */
export function usePartnerSettlementAction(id: string) {
  const { api } = useAdmin();
  const qc = useQueryClient();
  const path = { params: { path: { id } } };
  return useMutation({
    mutationFn: (a: { action: "statement"; csv: string } | { action: "confirm"; diffReason?: string } | { action: "paid" }) =>
      a.action === "statement"
        ? unwrap(
            api.POST("/api/admin/v1/partner-settlements/{id}/statement", {
              ...path,
              body: a.csv,
              bodySerializer: (b: string) => b,
              headers: { "Content-Type": "text/csv" },
            }),
          )
        : a.action === "confirm"
          ? unwrap(api.POST("/api/admin/v1/partner-settlements/{id}/confirm", { ...path, body: { diffReason: a.diffReason || null } }))
          : unwrap(api.POST("/api/admin/v1/partner-settlements/{id}/paid", path)),
    onSuccess: (d) => qc.setQueryData(adminKeys.partnerSettlement(id), d),
    onSettled: () => qc.invalidateQueries({ queryKey: ["admin", "partner-settlements"] }),
  });
}

/** 항공 제휴 월 기록 (BR-95) */
export function useFlightAffiliate(month: string) {
  const { api } = useAdmin();
  return useQuery({
    queryKey: adminKeys.flightAffiliate(month),
    enabled: /^\d{4}-\d{2}$/.test(month),
    queryFn: () => unwrap(api.GET("/api/admin/v1/affiliate/flight/{month}", { params: { path: { month } } })),
  });
}

export function useFlightAffiliateAction(month: string) {
  const { api } = useAdmin();
  const qc = useQueryClient();
  const path = { params: { path: { month } } };
  return useMutation({
    mutationFn: (a: { action: "record"; body: S["AffiliateInput"] } | { action: "received" }) =>
      a.action === "record"
        ? unwrap(api.PUT("/api/admin/v1/affiliate/flight/{month}", { ...path, body: a.body }))
        : unwrap(api.POST("/api/admin/v1/affiliate/flight/{month}/received", path)),
    onSuccess: (d) => qc.setQueryData(adminKeys.flightAffiliate(month), d),
  });
}

export type MerchantAccount = S["MerchantAccount"];
export type IssuedPassword = S["IssuedPassword"];

/** 가맹점 어드민 계정 (대표·직원) */
export function useMerchantAccounts(id: string) {
  const { api } = useAdmin();
  return useQuery({
    queryKey: adminKeys.merchantAccounts(id),
    queryFn: () => unwrap(api.GET("/api/admin/v1/merchants/{id}/accounts", { params: { path: { id } } })),
  });
}

/** 계정 만들기 · 비밀번호 초기화 (임시 비밀번호는 응답에만) · 정지/다시 쓰기 */
export function useMerchantAccountAction(id: string) {
  const { api } = useAdmin();
  const qc = useQueryClient();
  return useMutation({
    mutationFn: async (
      a:
        | { action: "create"; body: S["NewMerchantAccount"] }
        | { action: "reset"; accountId: string }
        | { action: "active"; accountId: string; active: boolean },
    ): Promise<IssuedPassword | MerchantAccount> =>
      a.action === "create"
        ? unwrap(api.POST("/api/admin/v1/merchants/{id}/accounts", { params: { path: { id } }, body: a.body }))
        : a.action === "reset"
          ? unwrap(
              api.POST("/api/admin/v1/merchants/{id}/accounts/{account_id}/reset-password", {
                params: { path: { id, account_id: a.accountId } },
              }),
            )
          : unwrap(
              api.PUT("/api/admin/v1/merchants/{id}/accounts/{account_id}/active", {
                params: { path: { id, account_id: a.accountId } },
                body: { active: a.active },
              }),
            ),
    onSettled: () => qc.invalidateQueries({ queryKey: adminKeys.merchantAccounts(id) }),
  });
}

export type OtpOverview = S["OtpOverview"];

export const OTP_BLOCK_REASON_LABELS: Record<string, string> = {
  ip_burst: "IP 10분 건수",
  ip_phones: "IP 여러 번호",
  ip_daily: "IP 하루 건수",
  global: "전체 분당 한도",
};

/** 인증 문자 현황 (1분마다 새로고침) */
export function useOtpOverview() {
  const { api } = useAdmin();
  return useQuery({
    queryKey: ["admin", "otp-overview"],
    refetchInterval: 60_000,
    queryFn: () => unwrap(api.GET("/api/admin/v1/otp-overview")),
  });
}

// ── 직접 계약 숙소 노쇼 확인 (BR-104) ──
export type NoShowReport = S["NoShowReport"];

export function useNoShowReports(page = 1) {
  const { api } = useAdmin();
  return useQuery({
    queryKey: ["admin", "no-show-reports", page],
    queryFn: () => unwrap(api.GET("/api/admin/v1/no-show-reports", { params: { query: { page } } })),
    placeholderData: keepPreviousData,
  });
}

export function useDecideNoShow() {
  const { api } = useAdmin();
  const qc = useQueryClient();
  return useMutation({
    mutationFn: async (a: { no: string; confirm: boolean; memo: string }) => {
      const r = await api.POST("/api/admin/v1/bookings/{no}/no-show-decision", {
        params: { path: { no: a.no } },
        body: { confirm: a.confirm, memo: a.memo },
      });
      if (!r.response.ok) throw new ApiError(r.response.status, (r.error ?? {}) as ConstructorParameters<typeof ApiError>[1]);
    },
    onSettled: () => qc.invalidateQueries({ queryKey: ["admin", "no-show-reports"] }),
  });
}

// ── 가맹점 안내 기록·운영자 수동 안내 (BR-114) ──

export type AdminPartnerNotice = components["schemas"]["AdminPartnerNotice"];
export type AdminNoticeInput = components["schemas"]["AdminNoticeInput"];

export function usePartnerNotices(merchantId: string, page = 1) {
  const { api } = useAdmin();
  return useQuery({
    queryKey: adminKeys.partnerNotices(merchantId, page),
    queryFn: () => unwrap(api.GET("/api/admin/v1/merchants/{id}/partner-notices", { params: { path: { id: merchantId }, query: { page, size: 10 } } })),
    placeholderData: keepPreviousData,
  });
}
export function useSendPartnerNotice(merchantId: string) {
  const { api } = useAdmin();
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (body: AdminNoticeInput) =>
      unwrap(api.POST("/api/admin/v1/merchants/{id}/partner-notices", { params: { path: { id: merchantId } }, body })),
    onSettled: () => qc.invalidateQueries({ queryKey: ["admin", "partner-notices", merchantId] }),
  });
}

// ── 운영 기준 데이터: 메시지 템플릿·약관 ──

export type MessageTemplate = S["MessageTemplate"];
export type MessageTemplateDetail = S["MessageTemplateDetail"];
export type MessageTemplateInput = S["MessageTemplateInput"];
export type MessageTemplatePreview = S["MessageTemplatePreview"];
export type TermView = S["TermView"];
export type NewTerm = S["NewTerm"];

export const MESSAGE_CHANNEL_LABELS: Record<string, string> = { alimtalk: "알림톡", sms: "문자", mms: "MMS" };
export const TERM_KIND_LABELS: Record<string, string> = {
  service: "이용약관",
  privacy: "개인정보 처리방침",
  marketing: "마케팅 수신",
  refund: "환불 정책",
  privacy_recipient_refund: "환불 받는 분 개인정보",
  travel_terms: "여행 상품 약관",
  minor_notice: "미성년자 안내",
  privacy_third_party: "개인정보 제3자 제공",
};

export function useMessageTemplates() {
  const { api } = useAdmin();
  return useQuery({ queryKey: ["admin", "message-templates"], queryFn: () => unwrap(api.GET("/api/admin/v1/message-templates")) });
}

export function useMessageTemplate(code: string) {
  const { api } = useAdmin();
  return useQuery({
    queryKey: ["admin", "message-template", code],
    queryFn: () => unwrap(api.GET("/api/admin/v1/message-templates/{code}", { params: { path: { code } } })),
  });
}

export function useSaveMessageTemplate(code: string) {
  const { api } = useAdmin();
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (body: MessageTemplateInput) =>
      unwrap(api.PUT("/api/admin/v1/message-templates/{code}", { params: { path: { code } }, body })),
    onSuccess: (d) => {
      qc.setQueryData(["admin", "message-template", code], d);
      qc.invalidateQueries({ queryKey: ["admin", "message-templates"] });
    },
  });
}

export function usePreviewMessageTemplate(code: string) {
  const { api } = useAdmin();
  return useMutation({
    mutationFn: (body: MessageTemplateInput) =>
      unwrap(api.POST("/api/admin/v1/message-templates/{code}/preview", { params: { path: { code } }, body })),
  });
}

export function useAdminTerms() {
  const { api } = useAdmin();
  return useQuery({ queryKey: ["admin", "terms"], queryFn: () => unwrap(api.GET("/api/admin/v1/terms")) });
}

export function useCreateTerm() {
  const { api } = useAdmin();
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (body: NewTerm) => unwrap(api.POST("/api/admin/v1/terms", { body })),
    onSuccess: () => qc.invalidateQueries({ queryKey: ["admin", "terms"] }),
  });
}

export type LaunchCheck = S["LaunchCheck"];

/** 운영 전환 점검 */
export function useLaunchCheck() {
  const { api } = useAdmin();
  return useQuery({ queryKey: ["admin", "launch-check"], queryFn: () => unwrap(api.GET("/api/admin/v1/launch-check")) });
}
