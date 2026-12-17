# booking

모바일 쿠폰 판매 채널(레저쿠폰, 외식·문화상품권 등을 판매하고 쿠폰을 문자로 발송하는 시스템)과 숙박·렌터카·항공 통합 예약 서비스입니다.

- **스택**: 서버 Rust(axum, sqlx) · DB PostgreSQL · 웹 React(Vite, TypeScript) · 앱 React Native(Expo)
- **진행 방식**: ① 기획 → ② 설계·분석 → ③ 개발(진행 중) — [docs/00-process](docs/00-process/README.md)

## 코드

- `server/` — Rust API·worker, 마이그레이션
- `client/` — 쇼핑몰 웹(`apps/shop`), 앱(`apps/mobile`), 공용 패키지
- 로컬 실행·검사·작업 규칙: [docs/03-development](docs/03-development/README.md)

## 문서

- **개발 안내(③)**: [docs/03-development](docs/03-development/README.md)
- **서비스 기획서**: [docs/01-planning/02-service-plan.md](docs/01-planning/02-service-plan.md)
- **설계 문서(②)**: [docs/02-design](docs/02-design/README.md)
- 방향성 토론 결론: [docs/01-planning/debate/00-conclusion.md](docs/01-planning/debate/00-conclusion.md)
- 준비사항: [docs/01-planning/01-preparation-checklist.md](docs/01-planning/01-preparation-checklist.md)
- 조사 자료: [docs/01-planning/research](docs/01-planning/research/)
- Claude Code로 디자인하기: [docs/00-process/design-with-claude-code.md](docs/00-process/design-with-claude-code.md)
- 디자인 브리프(작성 필요): [design/BRIEF.md](design/BRIEF.md)
