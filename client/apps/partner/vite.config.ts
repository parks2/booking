import { defineConfig, type Plugin } from "vite";
import react from "@vitejs/plugin-react";

// 가맹점 어드민 (PC·휴대폰 반응형 웹, 운영 어드민과 주소·로그인 분리). 개발 중에는 /api·/files를 Rust 서버로 넘긴다
const api = process.env.API_URL ?? "http://localhost:8080";

/** 배포용 CSP: 스크립트는 같은 출처만(XSS로 토큰을 빼 가지 못하게). 스타일은 React style 속성·토큰 CSS 때문에 inline 허용 */
export function partnerCsp(env: { VITE_API_URL?: string; VITE_ASSET_ORIGINS?: string }): string {
  const origin = (u?: string) => {
    try {
      return u ? new URL(u).origin : "";
    } catch {
      return "";
    }
  };
  const apiOrigin = origin(env.VITE_API_URL);
  const assets = (env.VITE_ASSET_ORIGINS ?? "").split(",").map((s) => origin(s.trim())).filter(Boolean);
  return [
    "default-src 'self'",
    "script-src 'self'",
    "style-src 'self' 'unsafe-inline'",
    `img-src 'self' data: blob: ${[apiOrigin, ...assets].join(" ")}`.trim(),
    `connect-src 'self' ${apiOrigin}`.trim(),
    "font-src 'self'",
    "object-src 'none'",
    "base-uri 'none'",
    "form-action 'self'",
  ].join("; ");
}

/** 빌드한 index.html에만 CSP meta를 넣는다 (개발 서버는 HMR용 inline 스크립트가 필요) */
function cspMeta(): Plugin {
  return {
    name: "partner-csp",
    apply: "build",
    transformIndexHtml(html) {
      const csp = partnerCsp({ VITE_API_URL: process.env.VITE_API_URL, VITE_ASSET_ORIGINS: process.env.VITE_ASSET_ORIGINS });
      return html.replace("<head>", `<head>\n    <meta http-equiv="Content-Security-Policy" content="${csp}" />`);
    },
  };
}

/** meta로는 못 거는 헤더 (프레임 금지 등). 배포 서버 설정은 deploy/nginx.conf와 같게 */
const securityHeaders = {
  "X-Frame-Options": "DENY",
  "X-Content-Type-Options": "nosniff",
  "Referrer-Policy": "no-referrer",
  "Permissions-Policy": "camera=(self), microphone=(), geolocation=()",
};

export default defineConfig({
  plugins: [react(), cspMeta()],
  server: { port: 5175, proxy: { "/api": api, "/files": api }, headers: { ...securityHeaders } },
  preview: { port: 5175, proxy: { "/api": api, "/files": api }, headers: { ...securityHeaders } },
});
