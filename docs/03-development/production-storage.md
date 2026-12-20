# 운영 저장소 설정 (사진·약관 원문)

운영(`APP_ENV=production`)에서는 `STORAGE_PROVIDER=s3`와 **https 공개 주소(CDN)** 만 쓸 수 있다. 서버가 여러 대이므로 로컬 폴더에 둔 파일은 다른 서버에서 보이지 않는다. 클라우드(E2: AWS · NCP)와 버킷·CDN(D11)은 아직 정하지 않았고, 아래 둘 중 하나로 정하면 환경 변수만 바꾸면 된다(코드 같음). **자체 서버(IDC)** 로 운영하면 MinIO를 쓴다: [자체 서버 사양 검토 §4](self-hosted-spec.md).

## 공통 원칙

- **비공개 버킷 + CDN만 공개.** 버킷을 공개로 열지 않는다. CDN이 원본에 접근하도록 제한한다(AWS OAC · NCP 인증 원본).
- **키는 바뀌지 않는 이름.** 상품 사진은 `products/{상품}/{칸}/{uuid}.{확장자}`, 약관은 `terms/{종류}/{판}-{sha 12자}.html`. 같은 키를 다시 쓰지 않으므로 서버가 올릴 때 `Cache-Control: public, max-age=31536000, immutable`을 붙이고, CDN 캐시를 비울 일이 없다.
- **DB에는 키만** 둔다(약관 원문 주소만 예외: 동의 당시 주소를 그대로 남긴다). 공개 주소 = `STORAGE_PUBLIC_URL` + 키.
- 서버 접근 키는 버킷 하나에 `GetObject`·`PutObject`·`DeleteObject`만 주고, 비밀 관리 서비스에 둔다.
- 어드민 빌드 때 `VITE_ASSET_ORIGINS`에 CDN 주소를 넣어야 어드민 CSP가 사진을 허용한다.

| 변수 | AWS (서울) | NCP |
|---|---|---|
| `STORAGE_PROVIDER` | `s3` | `s3` |
| `S3_ENDPOINT` | `https://s3.ap-northeast-2.amazonaws.com` | `https://kr.object.ncloudstorage.com` |
| `S3_REGION` | `ap-northeast-2` | `kr-standard` |
| `S3_PATH_STYLE` | `false` | `true` |
| `S3_BUCKET` | 예: `booking-media-prod` | 예: `booking-media-prod` |
| `S3_ACCESS_KEY_ID` · `S3_SECRET_ACCESS_KEY` | IAM 사용자/역할 키 | 서브 계정 API 인증키 |
| `STORAGE_PUBLIC_URL` | `https://img.example.com` (CloudFront) | `https://img.example.com` (CDN+ / Global Edge) |

## AWS: S3 + CloudFront

1. S3 버킷(서울) 생성: 퍼블릭 액세스 차단 4개 모두 켬, 버전 관리 켬(실수로 지운 파일 복구), 기본 암호화 SSE-S3.
2. CloudFront 배포: 원본 = 버킷, **OAC(Origin Access Control)** 로 서명 요청, 뷰어 프로토콜 HTTPS만, 캐시 정책 `CachingOptimized`(원본 `Cache-Control` 존중), 대체 도메인 `img.example.com` + ACM 인증서(us-east-1).
3. 버킷 정책: CloudFront 배포(`AWS:SourceArn`)만 `s3:GetObject` 허용 (콘솔이 OAC 만들 때 주는 정책 그대로).
4. 서버용 IAM 정책: `arn:aws:s3:::booking-media-prod/*`에 `s3:GetObject`·`s3:PutObject`·`s3:DeleteObject`. ECS·EC2면 키 대신 역할을 권하지만, 지금 어댑터는 고정 키(SigV4)를 쓰므로 키를 Secrets Manager에 둔다.

## NCP: Object Storage + CDN

1. Object Storage 버킷 생성: 공개 설정 끔(비공개), 버킷 잠금은 쓰지 않음(정리 작업이 지운다).
2. 서브 계정을 만들어 Object Storage 권한만 주고 API 인증키 발급 → `S3_ACCESS_KEY_ID`·`S3_SECRET_ACCESS_KEY`.
3. CDN+(또는 Global Edge) 생성: 원본 = Object Storage 버킷, **원본 인증(비공개 버킷 접근)** 켬, 서비스 프로토콜 HTTPS, 캐시 만료는 원본 헤더 따름, 도메인 `img.example.com` + Certificate Manager 인증서.
4. Object Storage는 path style만 지원하므로 `S3_PATH_STYLE=true`.

## 로컬 → 운영 저장소 옮기기

개발·시범 운영 동안 로컬 폴더(`STORAGE_DIR`)에 쌓인 파일을 같은 키로 옮긴다. 운영 DB·운영 저장소 설정으로 실행한다.

```bash
# 미리 보기 (아무것도 바꾸지 않음)
api media migrate /data/storage --from-url /files --dry-run
# 실행: 파일 복사(이미 같은 내용이면 건너뜀) + 약관 원문 주소를 /files/... → https://img.example.com/... 로
api media migrate /data/storage --from-url /files
```

- 같은 키에 다른 내용이 있으면 덮어쓰지 않고 실패로 끝난다(정상이면 생기지 않음).
- 다시 실행해도 안전하다(이미 옮긴 파일은 `already`).
- 옮긴 뒤 어드민 「운영 점검」에서 저장소·약관 원문 위치가 "준비됨"인지 본다.

로컬 확인: moto S3 서버를 버킷 `booking-media`로 띄워 개발 DB 복사본으로 실행 → 5개 복사, 다시 실행하면 0개, 약관 주소가 CDN 주소로 바뀌고, 올린 객체에 `Content-Type`·`Cache-Control: public, max-age=31536000, immutable`이 붙는 것을 확인.

## 배포 이미지

- 서버: [`server/Dockerfile`](../../server/Dockerfile) — `api`(기본, 8080)·`worker` 두 바이너리, 마이그레이션·글꼴 내장, 비루트 사용자.
- 웹: [`client/Dockerfile`](../../client/Dockerfile) — `--build-arg APP=shop|admin|partner`, nginx 8080, [`client/deploy/spa.conf`](../../client/deploy/spa.conf) 보안 헤더·`/assets` 1년 캐시·`index.html` no-store.
- 이 개발 환경에는 Docker 데몬이 없어 이미지는 빌드해 보지 않았다. 웹은 같은 명령(`pnpm install --frozen-lockfile --filter @yeogi/<앱>...` → build)을 깨끗한 복사본에서 돌려 세 앱 모두 빌드되는 것을 확인했다.
