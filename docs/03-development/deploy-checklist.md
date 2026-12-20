# 배포 점검표 (스테이징·운영)

서버(`api`, `worker`)는 아래가 맞지 않으면 **시작하지 않는다**. 운영 저장소·호스팅을 정할 때(D11) 이 표를 기준으로 설정한다.

## 1. 실행 환경

| 변수 | 값 | 비고 |
|---|---|---|
| `APP_ENV` | `local` · `staging` · `production` (필수) | 없거나 다른 값이면 시작 안 함. `local`은 개발용 고정 키·mock을 켠다 |
| `ALLOW_LOCAL_REMOTE_DB` | `true`일 때만 | `APP_ENV=local`인데 DB가 로컬(localhost·127.0.0.1·::1·소켓·`postgres`·`db`)이 아니면 시작 안 함 |
| `DATABASE_URL` | 필수 | |
| `RUN_MIGRATIONS` | `false`면 api가 마이그레이션 안 함 | 배포 때 `api migrate`로 한 번 돌리고 api는 false로 |
| `METRICS_TOKEN` | 32자 이상일 때만 `/internal/metrics`를 연다 | 모니터링 서버만. 앞단에서 `/internal/` 차단 |

## 2. 비밀값 (저장소 밖, 비밀 관리 서비스)

| 변수 | 비고 |
|---|---|
| `JWT_SECRET` | 32바이트 이상 |
| `PII_ENC_KEY`, `PII_HASH_KEY`, `LINK_TOKEN_KEY` | base64 32바이트. `PII_KEY_ID`와 함께 |
| `TOSS_SECRET_KEY`, `SOLAPI_*`, `S3_*` | 업체 계약 후 |

## 3. 외부 연동

| 변수 | 비고 |
|---|---|
| `ACCOUNT_VERIFY_PROVIDER=manual` | 예금주 조회 업체 계약 전. 환불·정산 계좌는 운영자가 통장 사본으로 확인하고 기록(감사 로그) |
| `PAYMENT_PROVIDER`, `MESSAGING_PROVIDER`, `ACCOUNT_VERIFY_PROVIDER` | 하나라도 mock이면 `APP_ENV=local`이거나 `ALLOW_MOCK_INTEGRATIONS=true`일 때만 시작 |
| `ALLOW_MOCK_INTEGRATIONS` | 내부 테스트 서버(staging)용. **production에서는 쓸 수 없음** |
| 공급사 웹훅 | 어댑터마다 서명 검증(`integrations::webhook`: HMAC-SHA256, 5분 창, 상수 시간 비교)과 계약 테스트 |

## 4. 네트워크·남용 방지

| 변수 | 기본 | 비고 |
|---|---|---|
| `TRUSTED_PROXY_HOPS` | 0 | 로드밸런서 뒤면 프록시 수(보통 1). 0이면 `X-Forwarded-For`를 믿지 않음 — 로드밸런서 뒤에서 0이면 모든 요청이 한 IP로 묶인다 |
| `CORS_ORIGINS` | `http://localhost:5173` | 쇼핑몰 웹 주소 |
| `OTP_IP_PER_10MIN` · `OTP_IP_PHONES_PER_HOUR` · `OTP_IP_PER_DAY` · `OTP_GLOBAL_PER_MINUTE` | 10 · 5 · 30 · 200 | 인증 문자 한도 (BR-11) |
| 경보 | | 로그 `인증 문자 전체 한도 도달`(error), `운영자 로그인 IP 잠금`(warn)을 모니터링 경보에 연결 |
| 앞단 | | WAF·로드밸런서 요청 한도를 함께 둔다 |

## 5. 운영 어드민 웹

- `VITE_API_URL`(API가 다른 주소면), `VITE_ASSET_ORIGINS`(이미지 CDN 주소, 쉼표로)로 빌드 → 빌드한 `index.html`에 CSP meta가 들어간다(`script-src 'self'`).
- 호스팅 헤더는 [`client/apps/admin/deploy/nginx.conf`](../../client/apps/admin/deploy/nginx.conf)처럼: HSTS, `X-Frame-Options: DENY`, `frame-ancestors 'none'`, nosniff, `index.html` no-store.
- 사내망·VPN 또는 사무실 IP만 허용을 권한다.

## 6. API 응답

- 모든 응답에 nosniff, `X-Frame-Options: DENY`, `Referrer-Policy: no-referrer`, `Content-Security-Policy: default-src 'none'`, 기본 `Cache-Control: no-store`. `APP_ENV`가 local이 아니면 HSTS.

## 7. 저장소

- production은 `STORAGE_PROVIDER=s3` + `STORAGE_PUBLIC_URL`이 `https://`가 아니면 시작하지 않는다.
- 설정·CDN·로컬에서 옮기기: [운영 저장소 설정](production-storage.md). 자체 서버 구성·사양: [자체 서버 사양 검토](self-hosted-spec.md), 1단계 사무실: [사무실 서버실](office-server-room.md), 2단계: [IDC 이전](../../deploy/self-hosted/IDC-MOVE.md). 자체 서버에서는 `DATABASE_URL`·`S3_ENDPOINT`에 IP 대신 `db.booking.internal`·`s3.booking.internal:9002`를 쓴다.

## 8. 운영 기준 데이터와 운영 점검

- 운영 DB에는 개발 시드가 없다. 첫 슈퍼 관리자는 `api admin create <이메일> super`로 만들고, 어드민 「메시지 템플릿」에서 문구(알림톡은 카카오 검수 템플릿 ID), 「약관」에서 법률 검토를 마친 원문을 올린다.
- 어드민 「운영 점검」(`GET /api/admin/v1/launch-check`)에서 "막힘"이 없어야 한다: 가짜 연동, 로컬 저장소·http 공개 주소, 판매 중인 벤더·공급사의 연동 모듈, 등록 안 된 템플릿, 시행 중이 아닌 필수 약관. 슈퍼 관리자는 2명 이상 권장.
