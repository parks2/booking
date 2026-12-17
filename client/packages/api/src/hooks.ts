// 웹과 앱이 같은 데이터 훅을 쓴다 (@tanstack/react-query는 React Native에서도 동작)
import { createContext, createElement, useContext, type ReactNode } from "react";
import { useInfiniteQuery, useQuery } from "@tanstack/react-query";
import { unwrap, type ApiClient } from "./client";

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
