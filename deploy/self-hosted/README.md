# 자체 서버 배포 — 1단계 사무실 단일 서버 → 2단계 IDC 이중화

사양·근거: [자체 서버 사양 검토](../../docs/03-development/self-hosted-spec.md), 서버실 요건: [사무실 서버실](../../docs/03-development/office-server-room.md).
주소·도메인은 예시(`10.0.x.x`, `example.com`)이니 실제 값으로 바꾼다. **비밀값은 이 저장소에 넣지 않는다**(`*.example` 파일의 `<...>` 자리).

| 단계 | 언제 | 어디 | 구성 | 장비 고장 시 |
|---|---|---|---|---|
| **1단계** | 출시 ~ 시장 반응 확인 | 사무실 서버실 | **서버 1대**(전부) + 백업 장비 1대 + 클라우드 백업 | 수 시간 중단(부품 교체 또는 백업으로 복원), 데이터는 1분 이내 손실 |
| **2단계** | 반응 확인 후 | IDC | 서버 2대(서로 대기) 이상 + 사무실 백업 장비(IDC 밖 백업) + 클라우드 백업 | 1시간 이내 전환 |

2단계로 옮기는 절차: **[IDC 이전·이중화](IDC-MOVE.md)** — 점검 시간 15~30분 한 번.

## 0. 나중에 쉽게 옮기도록 처음부터 해 둔 것

1. **IP 대신 이름.** 모든 설정은 `*.booking.internal` 이름을 쓴다. 이름 → 주소는 `/etc/booking/compose.env` 한 곳에 두고 `sync-hosts.sh`가 서버의 `/etc/hosts`에, compose가 컨테이너에 똑같이 넣는다. 서버를 늘리거나 IDC로 옮길 때 앱·DB·백업 설정 파일은 그대로 두고 주소만 바꾼다.

   | 이름 | 뜻 | 1단계 | 2단계 |
   |---|---|---|---|
   | `app1`·`app2` | api·웹·MinIO 서버 | 단일 서버·(없음) | 서버 1·2 |
   | `db` | **주 DB** (앱이 접속) | 단일 서버 | DB 가상 IP (전환 때 옮김) |
   | `db1`·`db2` | DB 장비 각각 (백업·지표) | 단일 서버·(없음) | 서버 1·2 |
   | `s3` | 앱이 쓰는 S3 앞단 (nginx 9002) | 단일 서버 | 내부 가상 IP |
   | `ops` | 모니터링·로그 | 단일 서버 | 서버 2 또는 운영 관리 서버 |
   | `backup` | pgBackRest 저장소·사진 사본 | 사무실 백업 장비 | 그대로 (사무실 ↔ IDC VPN) |

2. **처음부터 켜 둔 것** (2단계에서 재시작·재구성이 필요 없게): PostgreSQL `wal_level=replica`·복제 슬롯·`replicator` 역할, WAL 보관(pgBackRest), MinIO 버킷 버전 관리(사이트 복제 조건), nginx 뒤쪽 목록 분리(`front/upstreams.conf`), Prometheus 대상 파일 분리(`monitoring/targets/`), 점검 모드(`front/maintenance.conf`).
3. **단계가 바뀔 때 고치는 파일은 정해져 있다**: `compose.env`(주소), `front/upstreams.conf`(주석 해제), `monitoring/targets/*.yml`(주석 해제), `db/pgbackrest.repo.conf`(pg2), `db/pg_hba.conf.example`(IDC 대역). 나머지는 그대로다.

## 1. 1단계 장비와 주소 (사무실)

| 이름 | 내부 IP | 역할 | 사양 | 이 폴더 |
|---|---|---|---|---|
| srv1 (= app1·db·db1·s3·ops) | 10.0.10.11 (서버 VLAN), BMC 10.0.30.11 (관리 VLAN) | nginx·api·worker·웹 3종·MinIO·PostgreSQL 16·모니터링·NUT | **16코어·64GB ECC·NVMe 2×1.92TB RAID1**, 전원 이중, 랙형 1U·2U | 전부 |
| backup | 10.0.40.10 (백업 VLAN) | pgBackRest 저장소(repo1), 사진 사본 | 4코어·16GB·HDD 2×8TB RAID1 (미니 PC·1U) — **서버와 다른 전원 회로·가능하면 다른 방** | `db/backup.cron` 등 |
| 클라우드 | — | pgBackRest repo2, 사진 사본 (국내 리전, 암호화) | 객체 저장소 | `db/pgbackrest.*.conf` |
| UPS | — | 온라인 방식, 전체 부하 15분 이상 | [서버실 요건](../../docs/03-development/office-server-room.md) | `ups/` |
| staging | 별도 PC·VM | 전부 한 대 (업체 테스트 키) | 8코어·16GB·SSD 500GB | 같은 파일 |

- srv1을 **랙형**으로 사는 이유: 2단계에서 IDC 랙으로 그대로 옮겨 이중화의 한 대(서버 2)로 다시 쓴다. 새로 사는 것은 같은 사양 1대다.
- 1단계 성능 여유: 실측 기준 하루 1만 건의 피크(초당 2~3건)는 한 대로 수십 배 여유가 있다. 막히는 것은 성능이 아니라 **장비 고장**이다(§7).

## 2. 열어 둘 포트 (1단계, 나머지는 막는다)

| 출발 → 도착 | 포트 | 용도 |
|---|---|---|
| 인터넷 → 사무실 방화벽(고정 공인 IP) → srv1 | 80, 443 | 웹·API·사진 (80은 https로 넘김·인증서 갱신) |
| srv1 → 인터넷 | 443 | 토스·솔라피·벤더·공급사 API (**사무실 고정 공인 IP**를 업체 허용 목록에 등록 — IDC로 옮기기 전에 IDC IP도 미리 등록) |
| srv1 ↔ backup | 22 | pgBackRest (backup이 SSH로 백업을 뜨고, WAL은 srv1이 보낸다) |
| backup → srv1 | 9000, 3493 | 사진 사본(`mc mirror`), UPS 상태(NUT) |
| srv1 → backup | 9100 | 백업 장비 지표 (백업 성공 시각 포함) |
| srv1·backup → 인터넷(클라우드 객체 저장소) | 443 | repo2·사진 사본, 외부 데드맨 신호 |
| 사무실·VPN → srv1 | 22, 3000(Grafana), 9001(MinIO 관리) | 운영자 (접속 기록 보관) |

DB(5432)·MinIO(9000)·내부 S3(9002)·지표 포트는 srv1 밖으로 열지 않는다(서버 방화벽 `ufw` + 사무실 방화벽 둘 다). **사무실 일반 PC망과 서버 VLAN은 나눈다.**

## 3. 공통 준비 (모든 장비)

- OS: Ubuntu 24.04 LTS, 자동 보안 업데이트(unattended-upgrades), 디스크 암호화(LUKS — 사무실은 도난 위험이 IDC보다 크다).
- 시각: `chrony` 동기화 필수 — 운영자 로그인 코드(TOTP 30초)와 KST 기준 배치가 시각에 묶여 있다.
- `/etc/booking/compose.env`(`compose.env.example` 참고)를 두고 `sudo ./sync-hosts.sh /etc/booking/compose.env`.
- 비밀값 파일은 `/etc/booking/` 아래 root 0600 (`app.env`, `minio.env`, `metrics_token`, `grafana.env`, `pg-exporter-db1.env`).
- srv1: Docker Engine + compose 플러그인, nginx, PostgreSQL 16, pgBackRest, NUT, `prometheus-nut-exporter`·`prometheus-ipmi-exporter`(apt).
- backup: pgBackRest, `mc`, `prometheus-node-exporter`(apt, `--collector.textfile.directory=/var/lib/node_exporter/textfile`), NUT(secondary).

## 4. 설치 순서 (1단계)

1. **DB** (srv1)
   - PostgreSQL 16 + pgBackRest. `db/postgresql.booking.conf` → `conf.d/booking.conf`, **`db/postgresql.single.conf` → `conf.d/zz-single.conf`**(한 대에 같이 도는 몫으로 메모리를 줄임), `db/pg_hba.conf.example` → `pg_hba.conf`.
   - 역할: `booking`(앱, 소유자), `replicator`(REPLICATION — 2단계용으로 미리), `exporter`(pg_monitor), `dba`. `CREATE EXTENSION pg_stat_statements;`
   - `db/pgbackrest.db.conf` → srv1의 `/etc/pgbackrest/pgbackrest.conf`.
2. **백업 장비**: `db/pgbackrest.repo.conf`, SSH 키 교환(backup의 pgbackrest ↔ srv1의 postgres), `pgbackrest --stanza=booking stanza-create` → `check`, `db/backup.cron` → `/etc/cron.d/booking-backup`, `db/pgbackrest-check.sh` → `/usr/local/bin/`. 첫 전체 백업을 손으로 한 번: `pgbackrest --stanza=booking --repo=1 --type=full backup` (repo2도).
3. **MinIO** (srv1): `app/compose.yml`의 `minio`를 먼저 올리고 `app/minio-init.sh` 한 번 → 출력된 서비스 계정을 `app.env`의 `S3_*`에.
4. **nginx** (srv1): `front/nginx.conf` → `/etc/nginx/nginx.conf`, `front/upstreams.conf`·`front/maintenance.conf` → `/etc/nginx/booking/`, 인증서. `nginx -t`. (keepalived는 2단계부터)
5. **앱** (srv1): `/opt/booking/app/`에 `app/` 폴더, `.env` → `/etc/booking/compose.env` 링크, `/etc/booking/app.env`(`app/app.env.example`).
   ```bash
   docker compose --profile deploy run --rm migrate
   docker compose up -d
   ```
6. **첫 관리자·기준 데이터**: `docker compose run --rm api api admin create <이메일> super` (2명) → 어드민 「메시지 템플릿」·「약관」 등록 → 「운영 점검」에 "막힘"이 없을 때 오픈.
7. **모니터링** (srv1): `/opt/booking/monitoring/`에 `monitoring/` 폴더, `.env` 링크, `/etc/booking/metrics_token`(app.env의 `METRICS_TOKEN`과 같은 값), `docker compose up -d`. 경보 수신처(`alertmanager.yml`)를 팀 메신저·문자로, **Watchdog 수신처를 외부 데드맨 서비스로**(§8).
8. **UPS** (srv1·backup): `ups/README.md`. 오픈 전에 정전 연습 한 번.

## 5. 배포 (새 버전)

```bash
# 빌드 PC에서
docker build -t registry.internal:5000/booking/server:2027.01.1 server/
for app in shop partner admin; do
  docker build -t registry.internal:5000/booking/web-$app:2027.01.1 --build-arg APP=$app \
    --build-arg VITE_API_URL=https://api.example.com --build-arg VITE_ASSET_ORIGINS=https://img.example.com client/
done
docker push ...   # 네 이미지
```

```bash
# srv1에서: 마이그레이션 먼저 (스키마는 이전 버전과 함께 돌 수 있게 추가만 하는 원칙)
TAG=2027.01.1 docker compose --profile deploy run --rm migrate
TAG=2027.01.1 docker compose up -d      # 1단계는 수 초 끊긴다(api 재시작). 2단계는 한 대씩
```

`compose.env`의 `TAG`를 바꿔 두면 다음 재시작도 같은 버전으로 뜬다. 되돌리기는 이전 `TAG`로 `up -d`(마이그레이션은 되돌리지 않는다).
사내 레지스트리가 아직 없으면 1단계는 `docker save | ssh srv1 docker load`로 옮겨도 된다(`REGISTRY`만 맞추면 된다).

## 6. 점검 모드

`sudo touch /etc/nginx/booking/maintenance.on` → 손님·가맹점은 점검 화면(503, `Retry-After`), 사무실·VPN은 그대로 통과해 결과를 확인한다. `rm`하면 끝(reload 필요 없음). DB 복원, IDC 전환, 긴 정전 대비 종료(`ups/`)에서 쓴다. 뒤쪽 api가 죽었을 때(502·504)도 같은 화면이 나간다.

## 7. 장애 대응 (1단계)

| 무엇이 | 어떻게 되나 | 할 일 |
|---|---|---|
| 디스크 1개 | RAID1로 계속 돈다 | 경보(node-exporter·BMC) → 예비 디스크로 교체 |
| 전원 장치 1개 | 이중 전원으로 계속 | 교체 |
| 정전 | 5분 뒤 점검 화면, 8분 뒤 순서 있는 종료 | `ups/README.md`, 복전 후 자동 켜짐 확인 |
| **서버 자체(메인보드·CPU·RAID 카드)** | **서비스 중단** | ① 유지보수 계약(익일 방문)으로 부품 교체 → 그대로 켬. ② 오래 걸리면 예비 장비(스테이징 PC 등)에 백업으로 복원: `pgbackrest --stanza=booking --repo=1 --delta restore` + MinIO는 백업 장비의 사본으로 → `compose.env` 주소만 새 장비로 → `sync-hosts.sh`. 목표 4시간 |
| 데이터 실수(잘못 지움 등) | — | 시점 복구(PITR)로 스테이징에 복원해 필요한 행만 옮긴다 (`db/restore-drill.sh`의 `TARGET`) |
| 사무실 화재·도난·침수 | 서버·백업 장비 모두 잃음 | 클라우드 repo2로 임시 서버(클라우드 VM 가능)에 복원. 목표 1일, 데이터 손실 수 분 이내 |
| 사무실 인터넷 | 서비스 접속 불가 | 회선 업체 장애 접수. 외부 데드맨·업타임 감시가 알린다. 장기화되면 2단계 일정을 앞당긴다 |

복원 연습(`db/restore-drill.sh`)은 **월 1회**(repo1), **분기 1회 repo2**(`REPO=2`). 복원해 보지 않은 백업은 없는 것으로 본다.

## 8. 자동으로 도는 것과 외부 감시

| 무엇 | 언제 | 어디 |
|---|---|---|
| 보존 기간 정리 (멱등 응답 24시간, OTP 25시간, 끝난 작업 14일, 인증 문자 차단 30일, 웹훅 원문 1년) | 매일 03:40 KST | worker (`housekeeping`) |
| DB 백업 repo1: 일요일 전체, 나머지 증분 | 02:10 KST | 백업 장비 cron |
| DB 백업 repo2(클라우드): 일요일 전체, 나머지 증분 | 03:00 KST | 백업 장비 cron |
| WAL 보관 (repo1·repo2 동시) | 1분마다 | DB (`archive-async`) |
| 사진·약관 원문 사본: 백업 장비 02:30, 클라우드 05:00 | 매일 | 백업 장비 cron (`mc mirror`) |
| 백업 성공 시각 지표(저장소별) | 06:00 KST | `pgbackrest-check.sh` → 경보 `BackupTooOld{repo}` |
| 업무·서버·UPS·온도 지표 | 30초~1분 | Prometheus → `monitoring/alerts.yml` (25개, 테스트 `alerts.test.yml`) |

**1단계는 감시하는 쪽도 같은 서버다.** 서버·전원·인터넷이 통째로 죽으면 경보도 못 보낸다. 그래서 두 가지를 사무실 밖에 둔다:
1. **외부 데드맨 서비스**: Alertmanager가 `Watchdog` 경보를 1분마다 보낸다. 5분 넘게 끊기면 그 서비스가 당번에게 문자·전화.
2. **외부 업타임 감시**: 사무실 밖에서 `https://api.example.com/healthz` 등을 1분마다 확인(인증서 만료 포함). 사무실 안의 `blackbox`는 공유기가 헤어핀 접속을 못 하면 지운다.

## 9. 확인한 것 (이 개발 환경)

- `front/`: nginx 1.24에서 `nginx -t` 통과. 이름(`app1.booking.internal`)으로 뒤쪽을 찾고, 점검 모드 켜면 503 점검 화면·`Retry-After: 600`, 사무실 대역은 통과(200), 끄면 즉시 200, 뒤쪽 api가 죽으면 같은 화면(502), 내부 S3 9002 통과. 이전 단계에서 `/internal/` 404, 어드민 IP 제한 403, 사진 주소 목록·쿼리 404·PUT 403, 인증 문자 429, SSE 통과 확인.
- `sync-hosts.sh`: `compose.env`의 빈 값은 건너뛰고, 다시 돌리면 같은 구역만 바뀐다.
- `db/`: `postgresql.booking.conf`를 PostgreSQL 16 임시 클러스터에 넣어 오류 0건. pgBackRest 두 저장소 설정 해석 통과, 임시 클러스터·암호화 저장소로 `restore-drill.sh` 최신 복원(원본과 주문 수 일치)·시점 복구(그 시각의 주문 수) 확인.
- `monitoring/`: `promtool check config`·`check rules`(25개), `promtool test rules alerts.test.yml`(UPS·온도·Watchdog·저장소별 백업·worker·dead·api), `amtool check-config`·경로 테스트(Watchdog → deadman) 통과.
- `ups/upssched-cmd`: 가짜 명령으로 단일 서버 순서 확인 — 5분에 점검 화면 + 앱 정지, 그 사이 복구되면 앱 재시작·점검 해제, 8분에 모니터링 → DB → 전원.
- `app/compose.yml`·`monitoring/compose.yml`: `docker compose config` 통과(`--profile ha` 포함). Docker 데몬이 없어 컨테이너를 실제로 띄워 보지는 않았다.
