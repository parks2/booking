// 가맹점 어드민(반응형 웹) API 훅 — `/api/partner/v1`. 운영 어드민과 토큰·저장 키가 따로다.
// 토큰은 탭을 닫으면 사라지게 sessionStorage (카운터 PC를 여러 사람이 쓰므로)
import { createContext, createElement, useContext, useEffect, useState, type ReactNode } from "react";
import { keepPreviousData, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import type { components } from "./schema";
import { createAdminClient, type TokenStore } from "./admin";
import { ApiError, unwrap } from "./client";

type S = components["schemas"];
export type MerchantUser = S["MerchantUser"];
export type PartnerSettlement = S["PartnerSettlement"];
export type PartnerSettlementView = S["PartnerSettlementView"];

/** 가맹점 클라이언트: 인증 헤더·401 처리·파일 받기는 운영 어드민 클라이언트와 같다 */
export function createPartnerClient(baseUrl: string, tokens: TokenStore, onUnauthorized?: () => void) {
  return { ...createAdminClient(baseUrl, tokens, onUnauthorized), baseUrl };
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

// ── 쿠폰 확인·사용 처리 (BR-45·46) ──

export type CouponCheck = S["CouponCheck"];
export type Redeemed = S["Redeemed"];
export type PinStatus = S["PinStatus"];
export type Redemptions = S["Redemptions"];

export function usePinStatus() {
  const { api } = usePartner();
  return useQuery({ queryKey: ["partner", "pin"], queryFn: () => unwrap(api.GET("/api/partner/v1/me/pin")) });
}

export function useSetPin() {
  const { api } = usePartner();
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (body: { password: string; pin: string }) => unwrap(api.PUT("/api/partner/v1/me/pin", { body })),
    onSuccess: (d) => qc.setQueryData(["partner", "pin"], d),
  });
}

/** 쿠폰번호(QR·바코드 값도 같음)로 조회 */
export function useCouponLookup() {
  const { api } = usePartner();
  return useMutation({
    mutationFn: (code: string) => unwrap(api.GET("/api/partner/v1/coupons/lookup", { params: { query: { code } } })),
  });
}

export function useRedeem() {
  const { api } = usePartner();
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (a: { id: string; pin: string }) =>
      unwrap(api.POST("/api/partner/v1/coupons/{id}/redeem", { params: { path: { id: a.id } }, body: { pin: a.pin } })),
    onSettled: () => qc.invalidateQueries({ queryKey: ["partner", "redemptions"] }),
  });
}

export function useRedeemCancel() {
  const { api } = usePartner();
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (a: { id: string; pin: string }) =>
      unwrap(api.POST("/api/partner/v1/coupons/{id}/redeem-cancel", { params: { path: { id: a.id } }, body: { pin: a.pin } })),
    onSettled: () => qc.invalidateQueries({ queryKey: ["partner", "redemptions"] }),
  });
}

/** 하루(KST) 사용 내역. date 비우면 오늘 */
export function useRedemptions(date = "") {
  const { api } = usePartner();
  return useQuery({
    queryKey: ["partner", "redemptions", date],
    queryFn: () => unwrap(api.GET("/api/partner/v1/redemptions", { params: { query: { date: date || undefined } } })),
    placeholderData: keepPreviousData,
  });
}

// ── 예약·객실 (08-partner-admin §4.1) ──
export type PartnerBooking = S["PartnerBooking"];
export type PartnerBookingDetail = S["PartnerBookingDetail"];
export type BookingToday = S["BookingToday"];
export type PartnerRoom = S["PartnerRoom"];
export type RoomCalendar = S["RoomCalendar"];
export type CalendarDay = S["CalendarDay"];
export type CalendarChange = S["CalendarChange"];

export const PARTNER_BOOKING_STATUS: Record<string, string> = {
  awaiting_approval: "승인 대기",
  confirmed: "확정",
  cancel_requested: "취소 중",
  cancelled: "취소",
  cancelled_by_supplier: "취소",
  failed: "거절·자동 취소",
  completed: "이용 완료",
  no_show: "노쇼",
};
export const REJECT_REASONS: Record<string, string> = { full: "객실이 없어요", facility: "시설 문제", other: "기타 (메모)" };

export function useBookingToday() {
  const { api } = usePartner();
  return useQuery({ queryKey: ["partner", "bookings", "today"], queryFn: () => unwrap(api.GET("/api/partner/v1/bookings/today")), refetchInterval: 60_000 });
}
export function usePartnerBookings(f: { from?: string; to?: string; status?: string; page?: number }) {
  const { api } = usePartner();
  return useQuery({
    queryKey: ["partner", "bookings", "list", f],
    queryFn: () =>
      unwrap(
        api.GET("/api/partner/v1/bookings", {
          params: { query: { from: f.from || undefined, to: f.to || undefined, status: f.status || undefined, page: f.page, size: 20 } },
        }),
      ),
    placeholderData: keepPreviousData,
  });
}
export function usePartnerBooking(no: string) {
  const { api } = usePartner();
  return useQuery({
    queryKey: ["partner", "bookings", "detail", no],
    queryFn: () => unwrap(api.GET("/api/partner/v1/bookings/{no}", { params: { path: { no } } })),
  });
}
type BookingAction =
  | { action: "approve" | "check-in" | "no-show" }
  | { action: "reject"; reason: string; memo?: string };
export function usePartnerBookingAction(no: string) {
  const { api } = usePartner();
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (a: BookingAction) => {
      const path = { path: { no } };
      switch (a.action) {
        case "approve":
          return unwrap(api.POST("/api/partner/v1/bookings/{no}/approve", { params: path }));
        case "check-in":
          return unwrap(api.POST("/api/partner/v1/bookings/{no}/check-in", { params: path }));
        case "no-show":
          return unwrap(api.POST("/api/partner/v1/bookings/{no}/no-show", { params: path }));
        case "reject":
          return unwrap(api.POST("/api/partner/v1/bookings/{no}/reject", { params: path, body: { reason: a.reason, memo: a.memo || null } }));
      }
    },
    onSuccess: (d) => qc.setQueryData(["partner", "bookings", "detail", no], d),
    onSettled: () => qc.invalidateQueries({ queryKey: ["partner", "bookings"] }),
  });
}
export function useRevealGuestPhone(no: string) {
  const { api } = usePartner();
  return useMutation({ mutationFn: () => unwrap(api.POST("/api/partner/v1/bookings/{no}/reveal-phone", { params: { path: { no } } })) });
}
export function usePartnerRooms() {
  const { api } = usePartner();
  return useQuery({ queryKey: ["partner", "rooms"], queryFn: () => unwrap(api.GET("/api/partner/v1/rooms")) });
}
export function useRoomCalendar(id: string, month: string) {
  const { api } = usePartner();
  return useQuery({
    queryKey: ["partner", "rooms", id, month],
    queryFn: () => unwrap(api.GET("/api/partner/v1/rooms/{id}/calendar", { params: { path: { id }, query: { month } } })),
    enabled: !!id,
    placeholderData: keepPreviousData,
  });
}
export function useUpdateRoomCalendar(id: string) {
  const { api } = usePartner();
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (changes: CalendarChange[]) => unwrap(api.PUT("/api/partner/v1/rooms/{id}/calendar", { params: { path: { id } }, body: { changes } })),
    onSettled: () => qc.invalidateQueries({ queryKey: ["partner", "rooms", id] }),
  });
}

// ── 안내 팝업 (BR-112·113) ──
export type PartnerNotice = S["PartnerNotice"];

/** 확인 안 한 팝업 (실시간 연결이 끊겼으면 30초마다 다시 읽는다) */
export function useUnackedNotices(polling: boolean) {
  const { api } = usePartner();
  return useQuery({
    queryKey: ["partner", "notices", "unacked"],
    queryFn: () => unwrap(api.GET("/api/partner/v1/notices", { params: { query: { unacked: true, size: 20 } } })),
    refetchInterval: polling ? 30_000 : false,
  });
}
export function useNoticeAck() {
  const { api } = usePartner();
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (id: string) => unwrap(api.POST("/api/partner/v1/notices/{id}/ack", { params: { path: { id } } })),
    onSettled: () => qc.invalidateQueries({ queryKey: ["partner", "notices"] }),
  });
}

/**
 * 실시간 안내: `GET /events`(SSE)를 fetch로 읽는다(토큰을 헤더로 보내야 해서 EventSource 대신).
 * 이벤트가 오면 안내·예약을 다시 읽고, 끊기면 5초 뒤 다시 잇는다. 돌려주는 값: 지금 연결돼 있는지
 */
export function useNoticeStream(enabled: boolean) {
  const { tokens, baseUrl } = usePartner();
  const qc = useQueryClient();
  const [live, setLive] = useState(false);
  useEffect(() => {
    if (!enabled) return;
    let stop = false;
    let ctrl: AbortController | null = null;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const connect = async () => {
      ctrl = new AbortController();
      try {
        const t = tokens.get();
        const res = await fetch(`${baseUrl}/api/partner/v1/events`, {
          headers: { Accept: "text/event-stream", ...(t ? { Authorization: `Bearer ${t}` } : {}) },
          signal: ctrl.signal,
        });
        if (!res.ok || !res.body) throw new Error(String(res.status));
        setLive(true);
        const reader = res.body.pipeThrough(new TextDecoderStream()).getReader();
        let buf = "";
        for (;;) {
          const { value, done } = await reader.read();
          if (done) break;
          buf += value;
          let i;
          while ((i = buf.indexOf("\n\n")) >= 0) {
            const chunk = buf.slice(0, i);
            buf = buf.slice(i + 2);
            if (chunk.split("\n").some((l) => l === "event: notice")) {
              qc.invalidateQueries({ queryKey: ["partner", "notices"] });
              qc.invalidateQueries({ queryKey: ["partner", "bookings"] });
            }
          }
        }
      } catch {
        /* 끊김 → 폴링으로 대신하고 다시 잇기 */
      }
      setLive(false);
      if (!stop) timer = setTimeout(connect, 5_000);
    };
    connect();
    return () => {
      stop = true;
      clearTimeout(timer);
      ctrl?.abort();
    };
  }, [enabled, tokens, baseUrl, qc]);
  return live;
}

// ── 직원 계정 (대표, BR-107) ──
export function useStaffAccounts() {
  const { api } = usePartner();
  return useQuery({ queryKey: ["partner", "staff"], queryFn: () => unwrap(api.GET("/api/partner/v1/staff")) });
}
export function useStaffAction() {
  const { api } = usePartner();
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (
      a: { action: "create"; loginId: string; name: string } | { action: "reset"; id: string } | { action: "active"; id: string; active: boolean },
    ): Promise<{ temporaryPassword?: string; loginId?: string }> => {
      switch (a.action) {
        case "create":
          return unwrap(api.POST("/api/partner/v1/staff", { body: { loginId: a.loginId, name: a.name } })).then((r) => ({ temporaryPassword: r.temporaryPassword, loginId: r.account.loginId }));
        case "reset":
          return unwrap(api.POST("/api/partner/v1/staff/{id}/reset-password", { params: { path: { id: a.id } } })).then((r) => ({ temporaryPassword: r.temporaryPassword, loginId: r.account.loginId }));
        case "active":
          return unwrap(api.PUT("/api/partner/v1/staff/{id}/active", { params: { path: { id: a.id } }, body: { active: a.active } })).then(() => ({}));
      }
    },
    onSettled: () => qc.invalidateQueries({ queryKey: ["partner", "staff"] }),
  });
}

// ---------------------------------------------------------------- 알림 설정·알림 번호 (대표, BR-110·111·115)

export type NotifySettings = components["schemas"]["NotifySettings"];
export type EventSetting = components["schemas"]["EventSetting"];
export type PartnerContact = components["schemas"]["PartnerContact"];

export function useNotifySettings() {
  const { api } = usePartner();
  return useQuery({ queryKey: ["partner", "notify-settings"], queryFn: () => unwrap(api.GET("/api/partner/v1/notify-settings")) });
}
export function useSaveNotifySettings() {
  const { api } = usePartner();
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (body: NotifySettings) => unwrap(api.PUT("/api/partner/v1/notify-settings", { body })),
    onSuccess: (d) => qc.setQueryData(["partner", "notify-settings"], d),
  });
}
export function usePartnerContacts() {
  const { api } = usePartner();
  return useQuery({ queryKey: ["partner", "contacts"], queryFn: () => unwrap(api.GET("/api/partner/v1/contacts")) });
}
export function useContactAction() {
  const { api } = usePartner();
  const qc = useQueryClient();
  return useMutation({
    mutationFn: async (
      a: { action: "start"; name: string; phone: string } | { action: "verify"; id: string; code: string } | { action: "remove"; id: string },
    ): Promise<{ id?: string; phoneMasked?: string; resendAfter?: number }> => {
      switch (a.action) {
        case "start":
          return unwrap(api.POST("/api/partner/v1/contacts", { body: { name: a.name, phone: a.phone } }));
        case "verify":
          return unwrap(api.POST("/api/partner/v1/contacts/{id}/verify", { params: { path: { id: a.id } }, body: { code: a.code } }));
        case "remove": {
          const r = await api.DELETE("/api/partner/v1/contacts/{id}", { params: { path: { id: a.id } } });
          if (!r.response.ok) throw new ApiError(r.response.status, (r.error ?? {}) as ConstructorParameters<typeof ApiError>[1]);
          return {};
        }
      }
    },
    onSettled: () => {
      qc.invalidateQueries({ queryKey: ["partner", "contacts"] });
      qc.invalidateQueries({ queryKey: ["partner", "notify-settings"] });
    },
  });
}
