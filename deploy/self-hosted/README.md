# 자체 서버 배포 (하루 주문 1만 건 기준)

사양·근거: [자체 서버 사양 검토](../../docs/03-development/self-hosted-spec.md). 이 폴더는 그 구성을 그대로 세우는 설정 파일이다. 주소·도메인은 예시(`10.0.x.x`, `example.com`)이니 실제 값으로 바꾼다. **비밀값은 이 저장소에 넣지 않는다**(`*.example` 파일의 `<...>` 자리).

## 1. 서버와 주소

| 이름 | 내부 IP | 역할 | 사양 | 이 폴더 |
|---|---|---|---|---|
| front1·front2 | 10.0.10.21·22 (가상 IP 10.0.10.10 / 공인 203.0.113.10) | nginx·keepalived, TLS | 2코어·4GB·SSD 50GB | `front/` |
| app1·app2 | 10.0.10.11·12 | api·worker·웹 3종·MinIO·node-exporter·promtail | 4코어·8GB·SSD 100GB + MinIO용 SSD 200GB | `app/` |
| db1·db2 | 10.0.20.11·12 (가상 IP 10.0.20.10) | PostgreSQL 16 주·대기 | 8코어·32GB·NVMe RAID1 1TB | `db/` |
| ops | 10.0.30.10 | Prometheus·Alertmanager·Grafana·Loki·VPN/점프 | 4코어·16GB·SSD 1TB | `monitoring/` |
| backup | 10.0.40.10 (**다른 장소**) | pgBackRest 저장소, 사진 사본 | 2코어·4GB·HDD 4TB | `db/backup.cron` |
| staging | 별도 | 전부 한 대 (업체 테스트 키) | 8코어·16GB·SSD 500GB | `app/` 그대로 |

DB 주·대기는 서로 다른 물리 장비(가상화라면 다른 호스트)에 둔다.

## 2. 열어 둘 포트 (나머지는 막는다)

| 출발 → 도착 | 포트 | 용도 |
|---|---|---|
| 인터넷 → front 가상 IP | 80, 443 | 웹·API·사진 (80은 https로 넘김·인증서 갱신) |
| front → app | 8080~8083, 9000 | api·웹·MinIO |
| app → front 내부 가상 IP | 9000 | `s3.internal` (앱이 쓰는 S3 주소) |
| app → db 가상 IP | 5432 | DB (TLS) |
| db1 ↔ db2 | 5432 | 복제 |
| db·app → backup | 22 | pgBackRest (backup이 SSH로 가져가고, WAL은 DB가 보낸다) |
| ops → 모든 서버 | 9100, 8080(`/internal/metrics`), 9000(MinIO 지표), 5432(exporter) | 모니터링 |
| app·front → ops | 3100 | 로그(Loki) |
| app → 인터넷 | 443 | 토스·솔라피·벤더·공급사 API (**나가는 고정 공인 IP**를 업체 허용 목록에 등록) |
| VPN → ops(점프) → 모든 서버 | 22 | 운영자 접속 (접속 기록 보관) |

## 3. 공통 준비 (모든 서버)

- OS: Ubuntu 24.04 LTS, 자동 보안 업데이트(unattended-upgrades), 디스크 암호화(LUKS).
- 시각: `chrony` 동기화 필수 — 운영자 로그인 코드(TOTP 30초)와 KST 기준 배치가 시각에 묶여 있다.
- front1·2: `sysctl net.ipv4.ip_nonlocal_bind=1` — 가상 IP가 없는 쪽에서도 nginx가 `10.0.10.10:9000`을 열 수 있게.
- app1·2: Docker Engine + compose 플러그인, 사내 레지스트리 로그인.
- 비밀값 파일은 `/etc/booking/` 아래 root 0600 (`app.env`, `minio.env`, `metrics_token` 등). Vault를 쓰면 배포 때 이 파일을 만들어 준다.

## 4. 설치 순서

1. **DB** (db1·db2)
   - PostgreSQL 16 + pgBackRest 설치, `db/postgresql.booking.conf`를 `conf.d/`에, `db/pg_hba.conf.example`을 `pg_hba.conf`로.
   - db1에서 역할 생성: `booking`(앱, 소유자), `replicator`(REPLICATION), `exporter`(pg_monitor), `dba`. `CREATE EXTENSION pg_stat_statements;`
   - db2는 `pg_basebackup -h 10.0.20.11 -U replicator -R -X stream -D ...`로 대기 DB를 만든다.
   - DB 가상 IP 10.0.20.10은 keepalived로 db1에 둔다(자동 이동은 끄고 전환 때 손으로 옮긴다 — §6).
   - backup 서버에 `db/pgbackrest.conf`(백업 저장소 쪽 설정), `stanza-create`, `check`, `db/backup.cron`, `db/pgbackrest-check.sh`.
2. **MinIO** (app1·app2): `app/compose.yml`의 `minio`를 먼저 올리고, app1에서 `app/minio-init.sh` 한 번 → 출력된 서비스 계정을 `app.env`의 `S3_*`에.
3. **front** (front1·2): `front/nginx.conf`, `front/keepalived.conf`(front2는 BACKUP·priority 100), 인증서. `nginx -t`.
4. **app** (app1·app2): `/etc/booking/app.env`(`app/app.env.example` 참고), `app/.env`(서버마다 `APP_HOST_IP`).
   ```bash
   docker compose --profile deploy run --rm migrate    # app1에서 한 번
   docker compose up -d                                 # app1·app2
   ```
5. **첫 관리자·기준 데이터**: `docker compose run --rm api api admin create <이메일> super` (2명) → 어드민 「메시지 템플릿」·「약관」 등록 → 「운영 점검」에 "막힘"이 없을 때 오픈.
6. **모니터링** (ops): `monitoring/compose.yml`, `/etc/booking/metrics_token`(app.env의 `METRICS_TOKEN`과 같은 값), 경보 수신처(`alertmanager.yml`의 webhook)를 팀 메신저·문자로.

## 5. 배포 (새 버전)

```bash
# 빌드 서버에서
docker build -t registry.internal:5000/booking/server:2027.01.1 server/
for app in shop partner admin; do
  docker build -t registry.internal:5000/booking/web-$app:2027.01.1 --build-arg APP=$app \
    --build-arg VITE_API_URL=https://api.example.com --build-arg VITE_ASSET_ORIGINS=https://img.example.com client/
done
docker push ...   # 네 이미지
```

```bash
# app1에서: 마이그레이션 먼저 (스키마는 이전 버전과 함께 돌 수 있게 추가만 하는 원칙)
TAG=2027.01.1 docker compose --profile deploy run --rm migrate
# 한 대씩: app1 → 확인 → app2. 앞단이 내려간 쪽을 빼고 보낸다
TAG=2027.01.1 docker compose up -d
```

`.env`의 `TAG`를 바꿔 두면 다음 재시작도 같은 버전으로 뜬다. 되돌리기는 이전 `TAG`로 `up -d`(마이그레이션은 되돌리지 않는다).

## 6. DB 장애 전환 (주 DB가 죽었을 때, 목표 1시간 안)

1. 경보 `PostgresDown`(db1) 확인 → db1이 정말 죽었는지 확인(두 주 DB가 동시에 쓰기를 받으면 안 된다). 살아 있으면 **db1 PostgreSQL을 확실히 멈춘다**.
2. db2: `pg_ctl promote` (또는 `SELECT pg_promote();`).
3. DB 가상 IP 10.0.20.10을 db2로 옮긴다(keepalived 우선순위 변경). 앱은 재연결한다(풀이 끊긴 연결을 버림).
4. 어드민 「운영 점검」·`/healthz`·경보 해제 확인, worker 로그에 오류가 없는지.
5. 옛 db1은 지우고 새 대기로 다시 만든다(`pg_basebackup` 또는 `pgbackrest restore --type=standby`). pgBackRest 설정의 주·대기 순서를 바꾼다.

장애 전환 연습은 분기 1회 스테이징에서, 복원 연습(`db/restore-drill.sh`)은 월 1회.

## 7. 자동으로 도는 것

| 무엇 | 언제 | 어디 |
|---|---|---|
| 보존 기간 정리 (멱등 응답 24시간, OTP 25시간, 끝난 작업 14일, 인증 문자 차단 30일, 웹훅 원문 1년) | 매일 03:40 KST | worker (`housekeeping`) |
| DB 백업: 일요일 전체, 나머지 증분, WAL 1분마다 | 02:10 KST | backup 서버 cron |
| 사진·약관 원문 사본 | 03:00 KST | backup 서버 cron (`mc mirror`) |
| 백업 성공 여부 지표 | 06:00 KST | `pgbackrest-check.sh` → 경보 `BackupTooOld` |
| 업무 지표 (`/internal/metrics`) | 1분마다 | Prometheus → `monitoring/alerts.yml` |

## 8. 확인한 것 (이 개발 환경)

- `front/nginx.conf`: nginx 1.24에서 `nginx -t` 통과(가상 IP 없는 곳의 bind 오류는 §3 sysctl로 해결). 로컬 api를 뒤에 두고 `/internal/` 404, 어드민 사무실 IP 밖 403, 사진 주소 목록·쿼리 404·PUT 403, 인증 문자 4번째부터 429, SSE 경로 통과, JSON 접속 기록을 확인.
- `db/postgresql.booking.conf`: PostgreSQL 16 임시 클러스터에 넣어 오류 0건으로 기동.
- `monitoring/`: `promtool check config`·`check rules`(16개), 경보 단위 테스트(WorkerStalled·NotificationFailureRate·OutboxDeadIncreased), `amtool check-config` 통과. 실제 `/internal/metrics` 출력이 `promtool check metrics` 통과.
- `app/compose.yml`·`monitoring/compose.yml`: `docker compose config` 통과. Docker 데몬이 없어 컨테이너를 실제로 띄워 보지는 않았다.
