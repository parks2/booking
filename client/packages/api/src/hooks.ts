// 웹과 앱이 같은 데이터 훅을 쓴다 (@tanstack/react-query는 React Native에서도 동작)
import { createContext, createElement, useContext, type ReactNode } from "react";
import { useInfiniteQuery, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { unwrap, type ApiClient } from "./client";
import { orderSettled, type CreateOrderRequest } from "./checkout";

const ApiContext = createContext<ApiClient | null>(null);

export function ApiProvider({ client, children }: { client: ApiClient; children: ReactNode }) {
  return createElement(ApiContext.Provider, { value: client }, children);
}

function useApi(): ApiClient {
  const c = useContext(ApiContext);
  if (!c) throw new Error("ApiProvider가 필요해요");
  return c;
}

export const queryKeys = {
  home: ["home"] as const,
  products: (f: ProductFilter) => ["products", f] as const,
  product: (id: string) => ["product", id] as const,
  terms: ["terms"] as const,
  order: (orderNo: string) => ["order", orderNo] as const,
  stays: (q: StayQuery) => ["stays", q] as const,
  myOrders: ["me", "orders"] as const,
  myTrips: ["me", "trips"] as const,
  booking: (no: string) => ["booking", no] as const,
  cancelPreview: (no: string) => ["booking", no, "cancel-preview"] as const,
  coupon: (token: string) => ["coupon", token] as const,
};

export function useHome() {
  const api = useApi();
  return useQuery({ queryKey: queryKeys.home, queryFn: () => unwrap(api.GET("/api/v1/home")) });
}

export type ProductFilter = { category?: string; region?: string; q?: string };

export function useProducts(filter: ProductFilter, limit = 20) {
  const api = useApi();
  return useInfiniteQuery({
    queryKey: queryKeys.products(filter),
    initialPageParam: undefined as string | undefined,
    queryFn: ({ pageParam }) =>
      unwrap(api.GET("/api/v1/products", { params: { query: { ...filter, cursor: pageParam, limit } } })),
    getNextPageParam: (last) => last.nextCursor ?? undefined,
  });
}

export function useProduct(id: string) {
  const api = useApi();
  return useQuery({
    queryKey: queryKeys.product(id),
    queryFn: () => unwrap(api.GET("/api/v1/products/{id}", { params: { path: { id } } })),
    retry: (count, err) => !(err as { status?: number }).status?.toString().startsWith("4") && count < 2,
  });
}

// ---------- 주문서·결제 ----------

const bearer = (token: string) => ({ Authorization: `Bearer ${token}` });

export function useTerms() {
  const api = useApi();
  return useQuery({ queryKey: queryKeys.terms, queryFn: () => unwrap(api.GET("/api/v1/terms/current")) });
}

/** 인증번호 보내기. purchase(주문서) · order_lookup(내 주문·내 이용권) */
export function useSendOtp(purpose: "purchase" | "order_lookup" | "refund" = "purchase") {
  const api = useApi();
  return useMutation({
    mutationFn: (phone: string) => unwrap(api.POST("/api/v1/auth/otp", { body: { phone, purpose } })),
  });
}

/** 인증번호 확인 → 그 번호로만 쓸 수 있는 guestToken */
export function useVerifyOtp() {
  const api = useApi();
  return useMutation({
    mutationFn: (v: { verificationId: string; code: string }) => unwrap(api.POST("/api/v1/auth/otp/verify", { body: v })),
  });
}

export function useCreateOrder() {
  const api = useApi();
  return useMutation({
    mutationFn: (v: { body: CreateOrderRequest; token: string; idempotencyKey: string }) =>
      unwrap(
        api.POST("/api/v1/orders", {
          body: v.body,
          params: { header: { "Idempotency-Key": v.idempotencyKey } },
          headers: bearer(v.token),
        }),
      ),
  });
}

/** 토스 successUrl로 돌아온 값으로 승인. 200 paid · 202 confirming 모두 성공 */
export function useConfirmPayment() {
  const api = useApi();
  return useMutation({
    mutationFn: (v: { paymentKey: string; orderId: string; amount: number; token: string; idempotencyKey: string }) =>
      unwrap(
        api.POST("/api/v1/payments/toss/confirm", {
          body: { paymentKey: v.paymentKey, orderId: v.orderId, amount: v.amount },
          params: { header: { "Idempotency-Key": v.idempotencyKey } },
          headers: bearer(v.token),
        }),
      ),
  });
}

/** 주문 상세. 확정·발송이 끝날 때까지 2초마다 다시 읽는다 */
export function useOrder(orderNo: string, token: string | null | undefined) {
  const api = useApi();
  return useQuery({
    queryKey: queryKeys.order(orderNo),
    enabled: !!token && !!orderNo,
    queryFn: () =>
      unwrap(api.GET("/api/v1/orders/{orderNo}", { params: { path: { orderNo } }, headers: bearer(token ?? "") })),
    refetchInterval: (q) => (q.state.data && orderSettled(q.state.data) ? false : 2000),
    staleTime: 0,
  });
}

export type StayQuery = { region?: string; checkIn: string; checkOut: string; adults: number };

export function useStays(q: StayQuery | null) {
  const api = useApi();
  return useQuery({
    queryKey: queryKeys.stays(q ?? { checkIn: "", checkOut: "", adults: 0 }),
    enabled: !!q,
    // 서버가 5분 캐시를 둔다. 화면은 1분만 들고 있는다
    queryFn: () => unwrap(api.GET("/api/v1/stays", { params: { query: q! } })),
  });
}

/** 결제 직전 견적. expectedAmount와 다르면 changed=true (BR-82) */
export function useQuote() {
  const api = useApi();
  return useMutation({
    mutationFn: (v: { offerId: string; checkIn: string; checkOut: string; adults: number; expectedAmount: number }) =>
      unwrap(api.POST("/api/v1/booking-quotes", { body: v })),
  });
}

// ---------- 내 주문·내 이용권·발급 후 ----------

const noRetry4xx = (count: number, err: unknown) => {
  const st = (err as { status?: number }).status ?? 0;
  return !(st >= 400 && st < 500) && count < 2;
};

export function useMyOrders(token: string | null | undefined) {
  const api = useApi();
  return useQuery({
    queryKey: queryKeys.myOrders,
    enabled: !!token,
    staleTime: 0,
    retry: noRetry4xx,
    queryFn: () => unwrap(api.GET("/api/v1/me/orders", { headers: bearer(token ?? "") })),
  });
}

export function useMyTrips(token: string | null | undefined) {
  const api = useApi();
  return useQuery({
    queryKey: queryKeys.myTrips,
    enabled: !!token,
    staleTime: 0,
    retry: noRetry4xx,
    queryFn: () => unwrap(api.GET("/api/v1/me/trips", { headers: bearer(token ?? "") })),
  });
}

export function useBooking(bookingNo: string, token: string | null | undefined) {
  const api = useApi();
  return useQuery({
    queryKey: queryKeys.booking(bookingNo),
    enabled: !!token && !!bookingNo,
    staleTime: 0,
    retry: noRetry4xx,
    queryFn: () =>
      unwrap(api.GET("/api/v1/bookings/{bookingNo}", { params: { path: { bookingNo } }, headers: bearer(token ?? "") })),
    // 확정·취소가 진행 중이면 계속 읽는다
    refetchInterval: (q) =>
      q.state.data && ["confirming", "awaiting_approval", "cancelling"].includes(q.state.data.displayStatus) ? 3000 : false,
  });
}

export function useCancelPreview(bookingNo: string, token: string | null | undefined, enabled: boolean) {
  const api = useApi();
  return useQuery({
    queryKey: queryKeys.cancelPreview(bookingNo),
    enabled: enabled && !!token,
    staleTime: 0,
    retry: noRetry4xx,
    queryFn: () =>
      unwrap(
        api.GET("/api/v1/bookings/{bookingNo}/cancel-preview", { params: { path: { bookingNo } }, headers: bearer(token ?? "") }),
      ),
  });
}

export function useCancelBooking() {
  const api = useApi();
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (v: { bookingNo: string; token: string; idempotencyKey: string }) =>
      unwrap(
        api.POST("/api/v1/bookings/{bookingNo}/cancel", {
          params: { path: { bookingNo: v.bookingNo }, header: { "Idempotency-Key": v.idempotencyKey } },
          headers: bearer(v.token),
        }),
      ),
    onSuccess: () => qc.invalidateQueries(),
  });
}

/** 7일 청약철회 (BR-40). 번호 인증한 구매자만 */
export function useWithdrawCoupon() {
  const api = useApi();
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (v: { orderNo: string; couponId: string; token: string; idempotencyKey: string }) =>
      unwrap(
        api.POST("/api/v1/orders/{orderNo}/coupons/{couponId}/withdraw", {
          params: { path: { orderNo: v.orderNo, couponId: v.couponId }, header: { "Idempotency-Key": v.idempotencyKey } },
          headers: bearer(v.token),
        }),
      ),
    onSuccess: () => qc.invalidateQueries(),
  });
}

/** 받는 분 쿠폰 페이지 (링크 토큰만으로) */
export function useCouponPage(token: string) {
  const api = useApi();
  return useQuery({
    queryKey: queryKeys.coupon(token),
    enabled: !!token,
    staleTime: 0,
    retry: noRetry4xx,
    queryFn: () => unwrap(api.GET("/api/v1/g/{token}", { params: { path: { token } } })),
  });
}

/** 셀프 재발송 (BR-29): 같은 번호·같은 링크로 문자를 다시 보낸다. 하루 3번, 누적 5번 */
export function useSelfResendCoupon() {
  const api = useApi();
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (token: string) => unwrap(api.POST("/api/v1/g/{token}/resend", { params: { path: { token } } })),
    onSuccess: (_d, token) => qc.invalidateQueries({ queryKey: queryKeys.coupon(token) }),
  });
}

/** 만료 후 환불 미리보기 (BR-42) */
export function useRefundPreview(token: string) {
  const api = useApi();
  return useQuery({
    queryKey: [...queryKeys.coupon(token), "refund-preview"],
    enabled: !!token,
    retry: noRetry4xx,
    queryFn: () => unwrap(api.GET("/api/v1/g/{token}/refund-preview", { params: { path: { token } } })),
  });
}

/** 환불 계좌 은행 목록 */
export function useBanks() {
  const api = useApi();
  return useQuery({ queryKey: ["banks"], staleTime: Infinity, queryFn: () => unwrap(api.GET("/api/v1/banks")) });
}

export type RefundAccountInput = { bankCode: string; accountNo: string; accountHolder: string };

/** 만료 후 환불 신청: 구매자 번호로 인증한 guest 토큰, 멱등키 */
export function useRequestRefund(token: string) {
  const api = useApi();
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (v: { body: RefundAccountInput & { agreedTermIds: string[] }; guestToken: string; idempotencyKey: string }) =>
      unwrap(
        api.POST("/api/v1/g/{token}/refund-requests", {
          params: { path: { token }, header: { "Idempotency-Key": v.idempotencyKey } },
          body: v.body,
          headers: bearer(v.guestToken),
        }),
      ),
    onSuccess: () => qc.invalidateQueries({ queryKey: queryKeys.coupon(token) }),
  });
}

/** 예금주 확인이 안 된 환불 계좌 바꾸기 */
export function useUpdateRefundAccount(token: string) {
  const api = useApi();
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (v: { body: RefundAccountInput; guestToken: string }) =>
      unwrap(api.PUT("/api/v1/g/{token}/refund-account", { params: { path: { token } }, body: v.body, headers: bearer(v.guestToken) })),
    onSuccess: () => qc.invalidateQueries({ queryKey: queryKeys.coupon(token) }),
  });
}

export function useExtendCoupon() {
  const api = useApi();
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (token: string) => unwrap(api.POST("/api/v1/g/{token}/extend", { params: { path: { token } } })),
    onSuccess: (_d, token) => qc.invalidateQueries({ queryKey: queryKeys.coupon(token) }),
  });
}
