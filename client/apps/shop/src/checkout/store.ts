import { checkoutStore, type KV } from "@yeogi/api";

const kv = (s: Storage): KV => ({
  get: (k) => s.getItem(k),
  set: (k, v) => s.setItem(k, v),
  remove: (k) => s.removeItem(k),
});

/** 결제 흐름은 탭 단위(sessionStorage) — 토스 결제창에서 돌아와도 이어진다. 구매자 자동 입력만 localStorage */
export const store = checkoutStore(kv(sessionStorage), kv(localStorage));
