// 웹과 앱이 같은 데이터 훅을 쓴다 (@tanstack/react-query는 React Native에서도 동작)
import { createContext, createElement, useContext, type ReactNode } from "react";
import { useInfiniteQuery, useMutation, useQuery } from "@tanstack/react-query";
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

/** 인증번호 보내기 (purpose=purchase) */
export function useSendOtp() {
  const api = useApi();
  return useMutation({
    mutationFn: (phone: string) => unwrap(api.POST("/api/v1/auth/otp", { body: { phone, purpose: "purchase" } })),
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
