import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { BrowserRouter, Navigate, Route, Routes } from "react-router-dom";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { createPartnerClient, PartnerProvider, sessionTokenStore, setAssetBase } from "@yeogi/api";
import { cssVariables } from "@yeogi/tokens";
import "./styles.css";
import { Shell } from "./Shell";
import { LoginPage } from "./pages/LoginPage";
import { PasswordPage } from "./pages/PasswordPage";
import { HomePage } from "./pages/HomePage";
import { SettlementsPage } from "./pages/SettlementsPage";
import { SettlementPage } from "./pages/SettlementPage";
import { CouponCheckPage } from "./pages/CouponCheckPage";
import { RedemptionsPage } from "./pages/RedemptionsPage";
import { PinPage } from "./pages/PinPage";
import { BookingsPage } from "./pages/BookingsPage";
import { BookingPage } from "./pages/BookingPage";
import { RoomsPage } from "./pages/RoomsPage";
import { StaffPage } from "./pages/StaffPage";
import { NotifyPage } from "./pages/NotifyPage";

const style = document.createElement("style");
style.textContent = cssVariables();
document.head.prepend(style);

const base = import.meta.env.VITE_API_URL ?? "";
setAssetBase(base);
const queryClient = new QueryClient({ defaultOptions: { queries: { staleTime: 10_000, retry: 1 } } });
// 세션 만료·2시간 미사용·다른 곳에서 로그아웃·비밀번호 초기화·계정 정지면 로그인으로
const client = createPartnerClient(base, sessionTokenStore("yeogi.partner.token"), () => {
  queryClient.clear();
  if (!location.pathname.startsWith("/login")) location.assign(`/login?expired=1&next=${encodeURIComponent(location.pathname)}`);
});

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <QueryClientProvider client={queryClient}>
      <PartnerProvider client={client}>
        <BrowserRouter>
          <Routes>
            <Route path="login" element={<LoginPage />} />
            <Route element={<Shell />}>
              <Route index element={<HomePage />} />
              <Route path="password" element={<PasswordPage />} />
              <Route path="coupons" element={<CouponCheckPage />} />
              <Route path="redemptions" element={<RedemptionsPage />} />
              <Route path="pin" element={<PinPage />} />
              <Route path="bookings" element={<BookingsPage />} />
              <Route path="bookings/:no" element={<BookingPage />} />
              <Route path="rooms" element={<RoomsPage />} />
              <Route path="staff" element={<StaffPage />} />
              <Route path="notify" element={<NotifyPage />} />
              <Route path="settlements" element={<SettlementsPage />} />
              <Route path="settlements/:id" element={<SettlementPage />} />
              <Route path="*" element={<Navigate to="/" replace />} />
            </Route>
          </Routes>
        </BrowserRouter>
      </PartnerProvider>
    </QueryClientProvider>
  </StrictMode>,
);
