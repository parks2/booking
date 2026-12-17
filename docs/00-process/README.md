# 진행 방식

**① 기획 → ② 설계·분석 → ③ 개발** 순서로 진행합니다. 각 단계가 끝날 때마다 사용자가 검토하고 확정한 뒤 다음 단계로 넘어갑니다.

| 단계 | 산출물 | 위치 | 상태 |
|---|---|---|---|
| ① 기획 | 조사 자료 5건 | `docs/01-planning/research/` | ✅ 완료 |
| | 방향성 토론(2라운드)과 결론 | `docs/01-planning/debate/` | ✅ 완료 |
| | 준비사항 체크리스트 | `docs/01-planning/01-preparation-checklist.md` | ✅ 완료 |
| | 기획서 (MVP 기능 명세, 사용자 여정) | `docs/01-planning/02-service-plan.md` | ✅ 확정 (D1~D4) |
| ② 설계·분석 | 요구사항 명세, 정보구조(IA)·화면 흐름, ERD, API 명세, 시스템 구성도, 시퀀스(결제·발급·발송) | `docs/02-design/` | 📝 v1.3 — 예약 1단계, 쿠폰 발송 방식 3가지(D8)·상품 등록 어드민·가맹점 어드민(별도 기획, 19주 확정) 반영, 확정 대기 |
| | 디자인 (브리프 → 시스템 → 와이어 → 시안 → 프로토타입) | `design/` | 대기 ([가이드](design-with-claude-code.md)) |
| ③ 개발 | Rust 서버, PostgreSQL, React 웹, React Native 앱 (D10) | `server/`, `client/`, [docs/03-development](../03-development/README.md) | 🚧 진행 중 (S0 착수 2026-12-17) |
