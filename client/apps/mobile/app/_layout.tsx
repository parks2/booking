import { useState } from "react";
import { Stack } from "expo-router";
import { StatusBar } from "expo-status-bar";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { ApiProvider, createApiClient } from "@yeogi/api";
import { color } from "@yeogi/tokens";
import { API_URL } from "../src/config";

const api = createApiClient(API_URL);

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
        </Stack>
      </ApiProvider>
    </QueryClientProvider>
  );
}
