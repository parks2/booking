/// <reference types="vite/client" />
interface ImportMetaEnv {
  readonly VITE_API_URL?: string;
  /** mock(기본) | toss — 서버 PAYMENT_PROVIDER와 맞춘다 */
  readonly VITE_PAYMENT_PROVIDER?: string;
  readonly VITE_TOSS_CLIENT_KEY?: string;
}
interface ImportMeta {
  readonly env: ImportMetaEnv;
}
