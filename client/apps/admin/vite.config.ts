import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";

// 운영 어드민 (PC 웹). 개발 중에는 /api·/files를 Rust 서버로 넘긴다
const api = process.env.API_URL ?? "http://localhost:8080";
export default defineConfig({
  plugins: [react()],
  server: { port: 5174, proxy: { "/api": api, "/files": api } },
});
