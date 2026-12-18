import { useState } from "react";
import { Stack } from "expo-router";
import { StatusBar } from "expo-status-bar";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { ApiProvider, createApiClient, setAssetBase } from "@yeogi/api";
import { color } from "@yeogi/tokens";
import { API_URL } from "../src/config";

const api = createApiClient(API_URL);
// 로컬 저장소 이미지(`/files/…`)는 API 서버가 내려준다
setAssetBase(API_URL);

export default function RootLayout() {
  const [queryClient] = useState(() => new QueryClient({ defaultOptions: { queries: { staleTime: 60_000 } } }));
  return (
    <QueryClientProvider client={queryClient}>
      <ApiProvider client={api}>
        <StatusBar style="dark" />
        <Stack
          screenOptions={{
            headerTintColor: color.ink,
            headerStyle: { backgroundColor: color.ground },
            contentStyle: { backgroundColor: color.ground },
            headerBackButtonDisplayMode: "minimal",
          }}
        >
          <Stack.Screen name="(tabs)" options={{ headerShown: false }} />
          <Stack.Screen name="products/index" options={{ title: "상품 찾기" }} />
          <Stack.Screen name="products/[id]" options={{ title: "쿠폰 상품 상세" }} />
          <Stack.Screen name="gift/[productId]" options={{ title: "선물하기" }} />
          <Stack.Screen name="checkout" options={{ title: "주문서" }} />
          <Stack.Screen name="pay/mock" options={{ title: "테스트 결제", presentation: "modal" }} />
          <Stack.Screen name="orders/[orderNo]" options={{ title: "주문 상세" }} />
          <Stack.Screen name="orders/index" options={{ title: "주문 조회" }} />
          <Stack.Screen name="bookings/[bookingNo]" options={{ title: "예약 상세" }} />
        </Stack>
      </ApiProvider>
    </QueryClientProvider>
  );
}
