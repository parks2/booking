import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { RefundPage } from "./pages/RefundPage";
import { RefundsPage } from "./pages/RefundsPage";
import { ExpiryNoticePage } from "./pages/ExpiryNoticePage";
import { MerchantPage } from "./pages/MerchantPage";
import { MerchantsPage } from "./pages/MerchantsPage";
import { VendorPage } from "./pages/VendorPage";
import { VendorsPage } from "./pages/VendorsPage";
import { PartnerSettlementsPage } from "./pages/PartnerSettlementsPage";
import { NoShowPage } from "./pages/NoShowPage";
import { PartnerSettlementPage } from "./pages/PartnerSettlementPage";
import { SettlementPage } from "./pages/SettlementPage";
import { SettlementsPage } from "./pages/SettlementsPage";
import { BrowserRouter, Navigate, Route, Routes } from "react-router-dom";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { AdminProvider, createAdminClient, sessionTokenStore, setAssetBase } from "@yeogi/api";
import { cssVariables } from "@yeogi/tokens";
import "./styles.css";
import { Shell } from "./Shell";
import { LoginPage } from "./pages/LoginPage";
import { ProductsPage } from "./pages/ProductsPage";
import { ProductPage } from "./pages/ProductPage";
import { TemplatesPage } from "./pages/TemplatesPage";
import { MessageTemplatePage, MessageTemplatesPage } from "./pages/MessageTemplatesPage";
import { TermsPage } from "./pages/TermsPage";
import { LaunchCheckPage } from "./pages/LaunchCheckPage";
import { BannedWordsPage } from "./pages/BannedWordsPage";
import { CouponPage } from "./pages/CouponPage";
import { CouponsPage } from "./pages/CouponsPage";
import { FailedPage } from "./pages/FailedPage";
import { OrderPage } from "./pages/OrderPage";
import { OrdersPage } from "./pages/OrdersPage";
import { TemplatePage } from "./pages/TemplatePage";

const style = document.createElement("style");
style.textContent = cssVariables();
document.head.prepend(style);

const base = import.meta.env.VITE_API_URL ?? "";
setAssetBase(base);
const queryClient = new QueryClient({ defaultOptions: { queries: { staleTime: 10_000, retry: 1 } } });
// 토큰 만료·유휴 60분·다른 곳에서 로그아웃·비활성화되면 로그인으로 (끊겼다는 안내와 함께)
const client = createAdminClient(base, sessionTokenStore(), () => {
  queryClient.clear();
  if (!location.pathname.startsWith("/login")) location.assign(`/login?expired=1&next=${encodeURIComponent(location.pathname)}`);
});

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <QueryClientProvider client={queryClient}>
      <AdminProvider client={client}>
        <BrowserRouter>
          <Routes>
            <Route path="login" element={<LoginPage />} />
            <Route element={<Shell />}>
              <Route index element={<Navigate to="/products" replace />} />
              <Route path="products" element={<ProductsPage />} />
              <Route path="products/:id" element={<ProductPage />} />
              <Route path="mms-templates" element={<TemplatesPage />} />
              <Route path="mms-templates/:id" element={<TemplatePage />} />
              <Route path="banned-words" element={<BannedWordsPage />} />
              <Route path="message-templates" element={<MessageTemplatesPage />} />
              <Route path="message-templates/:code" element={<MessageTemplatePage />} />
              <Route path="terms" element={<TermsPage />} />
              <Route path="launch-check" element={<LaunchCheckPage />} />
              <Route path="orders" element={<OrdersPage />} />
              <Route path="orders/:orderNo" element={<OrderPage />} />
              <Route path="coupons" element={<CouponsPage />} />
              <Route path="coupons/:id" element={<CouponPage />} />
              <Route path="notifications" element={<FailedPage />} />
              <Route path="refunds" element={<RefundsPage />} />
              <Route path="refunds/:id" element={<RefundPage />} />
              <Route path="expiry-notice" element={<ExpiryNoticePage />} />
              <Route path="merchants" element={<MerchantsPage />} />
              <Route path="merchants/:id" element={<MerchantPage />} />
              <Route path="vendors" element={<VendorsPage />} />
              <Route path="vendors/:id" element={<VendorPage />} />
              <Route path="settlements" element={<SettlementsPage />} />
              <Route path="settlements/:id" element={<SettlementPage />} />
              <Route path="no-show" element={<NoShowPage />} />
              <Route path="partner-settlements" element={<PartnerSettlementsPage />} />
              <Route path="partner-settlements/:id" element={<PartnerSettlementPage />} />
            </Route>
          </Routes>
        </BrowserRouter>
      </AdminProvider>
    </QueryClientProvider>
  </StrictMode>,
);
