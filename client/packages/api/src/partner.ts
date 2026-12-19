// 가맹점 어드민(반응형 웹) API 훅 — `/api/partner/v1`. 운영 어드민과 토큰·저장 키가 따로다.
// 토큰은 탭을 닫으면 사라지게 sessionStorage (카운터 PC를 여러 사람이 쓰므로)
import { createContext, createElement, useContext, type ReactNode } from "react";
import { keepPreviousData, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import type { components } from "./schema";
import { createAdminClient, type TokenStore } from "./admin";
import { unwrap } from "./client";

type S = components["schemas"];
export type MerchantUser = S["MerchantUser"];
export type PartnerSettlement = S["PartnerSettlement"];
export type PartnerSettlementView = S["PartnerSettlementView"];

/** 가맹점 클라이언트: 인증 헤더·401 처리·파일 받기는 운영 어드민 클라이언트와 같다 */
export function createPartnerClient(baseUrl: string, tokens: TokenStore, onUnauthorized?: () => void) {
  return createAdminClient(baseUrl, tokens, onUnauthorized);
}
export type PartnerClient = ReturnType<typeof createPartnerClient>;

const Ctx = createContext<PartnerClient | null>(null);

export function PartnerProvider({ client, children }: { client: PartnerClient; children: ReactNode }) {
  return createElement(Ctx.Provider, { value: client }, children);
}

function usePartner(): PartnerClient {
  const c = useContext(Ctx);
  if (!c) throw new Error("PartnerProvider가 필요해요");
  return c;
}

export const partnerKeys = {
  me: ["partner", "me"] as const,
  settlements: (year: string, page: number) => ["partner", "settlements", year, page] as const,
  settlement: (id: string) => ["partner", "settlement", id] as const,
};

export const PARTNER_SETTLEMENT_STATUS: Record<string, string> = { confirmed: "지급 예정", paid: "지급 완료" };

export function usePartnerLogin() {
  const { api, tokens } = usePartner();
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (body: { loginId: string; password: string }) => unwrap(api.POST("/api/partner/v1/auth/login", { body })),
    onSuccess: (r) => {
      tokens.set(r.token);
      qc.setQueryData(partnerKeys.me, r.user);
    },
  });
}

export function usePartnerLogout() {
  const { api, tokens } = usePartner();
  const qc = useQueryClient();
  return async (all = false) => {
    try {
      if (tokens.get()) await api.POST("/api/partner/v1/auth/logout", { params: { query: { all } } });
    } finally {
      tokens.set(null);
      qc.clear();
    }
  };
}

export function usePartnerMe() {
  const { api, tokens } = usePartner();
  return useQuery({
    queryKey: partnerKeys.me,
    queryFn: () => unwrap(api.GET("/api/partner/v1/me")),
    enabled: !!tokens.get(),
    retry: false,
  });
}

/** 비밀번호 바꾸기 (임시 비밀번호 포함). 다른 기기 로그인은 끊긴다 */
export function usePartnerChangePassword() {
  const { api } = usePartner();
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (body: { currentPassword: string; newPassword: string }) => unwrap(api.PUT("/api/partner/v1/me/password", { body })),
    onSuccess: (u) => qc.setQueryData(partnerKeys.me, u),
  });
}

/** 내 가맹점 정산 (대표 계정, 확정·지급분) */
export function useMySettlements(year = "", page = 1) {
  const { api } = usePartner();
  return useQuery({
    queryKey: partnerKeys.settlements(year, page),
    queryFn: () =>
      unwrap(api.GET("/api/partner/v1/settlements", { params: { query: { year: year ? Number(year) : undefined, page } } })),
    placeholderData: keepPreviousData,
  });
}

export function useMySettlement(id: string) {
  const { api } = usePartner();
  return useQuery({
    queryKey: partnerKeys.settlement(id),
    queryFn: () => unwrap(api.GET("/api/partner/v1/settlements/{id}", { params: { path: { id } } })),
  });
}

/** 정산 명세 CSV 받기 */
export function usePartnerDownload() {
  const { download } = usePartner();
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
