import { Platform } from "react-native";

// 앱은 브라우저가 아니라 같은 출처 프록시가 없다. EXPO_PUBLIC_API_URL로 서버 주소를 준다.
// 기본값: Android 에뮬레이터는 호스트 PC가 10.0.2.2, iOS 시뮬레이터는 localhost.
const fallback = Platform.OS === "android" ? "http://10.0.2.2:8080" : "http://localhost:8080";
export const API_URL = process.env.EXPO_PUBLIC_API_URL ?? fallback;
