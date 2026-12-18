import { checkoutStore, memoryKV } from "@yeogi/api";

// 1단계 앱은 내부 테스트용(O-18): 결제가 앱 안에서 끝나 리다이렉트를 견딜 필요가 없어 메모리에 둔다.
// 스토어 출시(1.5단계) 때 "다음에도 자동 입력"은 SecureStore로 옮긴다.
export const store = checkoutStore(memoryKV(), memoryKV());

/** mock(기본) | toss — 서버 PAYMENT_PROVIDER와 맞춘다 */
export const PAYMENT_PROVIDER = process.env.EXPO_PUBLIC_PAYMENT_PROVIDER ?? "mock";
