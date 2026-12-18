import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";

// 개발 중에는 /api를 Rust 서버로 넘긴다 (같은 출처라 CORS 불필요)
export default defineConfig({
  plugins: [react()],
  server: {
    port: 5173,
    proxy: {
      "/api": process.env.API_URL ?? "http://localhost:8080",
      // 로컬 저장소 이미지 (STORAGE_PROVIDER=local)
      "/files": process.env.API_URL ?? "http://localhost:8080",
    },
  },
});
