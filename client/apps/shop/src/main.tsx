import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { BrowserRouter, Route, Routes } from "react-router-dom";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { ApiProvider, createApiClient } from "@yeogi/api";
import { cssVariables } from "@yeogi/tokens";
import "./styles.css";
import { Layout } from "./components/Layout";
import { HomePage } from "./pages/HomePage";
import { ProductListPage } from "./pages/ProductListPage";
import { ProductPage } from "./pages/ProductPage";
import { ComingSoon } from "./pages/ComingSoon";

const style = document.createElement("style");
style.textContent = cssVariables();
document.head.prepend(style);

const queryClient = new QueryClient({ defaultOptions: { queries: { staleTime: 60_000 } } });
const api = createApiClient(import.meta.env.VITE_API_URL ?? "");

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <QueryClientProvider client={queryClient}>
      <ApiProvider client={api}>
        <BrowserRouter>
          <Routes>
            <Route element={<Layout />}>
              <Route index element={<HomePage />} />
              <Route path="products" element={<ProductListPage />} />
              <Route path="booking" element={<ComingSoon title="예약" sprint="S4~S6" />} />
              <Route path="gift" element={<ComingSoon title="쿠폰·선물" sprint="S2~S3" />} />
              <Route path="trips" element={<ComingSoon title="내 이용권" sprint="S3" />} />
              <Route path="my" element={<ComingSoon title="마이" sprint="S3" />} />
            </Route>
            <Route path="products/:id" element={<ProductPage />} />
          </Routes>
        </BrowserRouter>
      </ApiProvider>
    </QueryClientProvider>
  </StrictMode>,
);
