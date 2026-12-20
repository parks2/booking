# 2단계: 사무실 → IDC 이전과 이중화

시장 반응을 확인한 뒤 사무실 단일 서버를 IDC로 옮기면서 이중화한다. 원칙:

- **새 서버를 먼저 IDC에 세워 사무실 서버의 데이터를 계속 따라오게 하고, 짧은 점검 시간에 한 번 전환한다.** 서버를 끄고 싣고 가는 방식(수 시간 중단)은 쓰지 않는다.
- 설정 파일은 그대로다. 바뀌는 것은 `compose.env`의 주소와 주석 해제 몇 줄이다([README §0](README.md#0-나중에-쉽게-옮기도록-처음부터-해-둔-것)).
- 전환 뒤 사무실 서버(srv1)는 IDC로 옮겨 **두 번째 서버**가 된다. 사무실 백업 장비는 사무실에 남겨 **IDC 밖 백업**으로 쓴다.

```
전환 전 (1단계)                         전환 후 (2단계)
┌ 사무실 ──────────────┐               ┌ IDC ───────────────────────────────┐
│ srv1: 전부           │──VPN──┐       │ srv2: 앞단·앱·MinIO·DB 주 (새 장비) │
│ backup: repo1        │       │       │ srv1: 앞단·앱·MinIO·DB 대기 (옮겨 옴)│
└──────────────────────┘       │       │ 가상 IP: 공인·S3(WEB), DB            │
                    ┌ IDC ─────┴─┐     └──────────────┬──────────────────────┘
                    │ srv2: 대기 │                    │ VPN
                    └────────────┘     ┌ 사무실 ──────┴──┐
                                       │ backup: repo1    │   + 클라우드 repo2 (변화 없음)
                                       └──────────────────┘
```

## 1. 준비 (전환 2~4주 전)

| 할 일 | 비고 |
|---|---|
| IDC 계약: 랙 4U 이상(서버 2대 + 스위치), 이중 전원, 회선, **공인 IP 블록**(/29 이상) | 가상 IP용으로 1개 더 필요 |
| 새 서버 srv2: srv1과 같은 사양(16코어·64GB·NVMe RAID1) | 두 대가 서로 대기이므로 한 대가 전부를 받을 수 있어야 한다 |
| **업체 허용 목록에 IDC 나가는 IP 추가** — 토스·솔라피·벤더 발급 API·공급사·예금주 확인 업체 | **가장 오래 걸린다(업체마다 수일).** 사무실 IP는 전환 뒤 지운다 |
| 사무실 ↔ IDC 사이트 간 VPN (WireGuard·IPsec) | 복제·백업·운영자 접속 |
| DNS TTL을 300초로 낮춤 (전환 최소 하루 전) | 전환 뒤 다시 올림 |
| 인증서를 srv2로 복사(`/etc/nginx/tls`) 또는 DNS 인증 방식으로 발급 | |
| `db/pg_hba.conf.example`에 IDC 대역 추가 → srv1에 반영(`reload`) | srv2가 복제로 붙을 수 있게 |

## 2. srv2 설치와 데이터 따라오기 (전환 1주 전~)

1. README §3 공통 준비. srv2의 `compose.env`: `BIND_IP`=srv2, **`DB_IP`·`DB1_IP`=사무실 srv1(VPN 주소)**, `APP1_IP`·`S3_IP`·`OPS_IP`=srv2, `BACKUP_IP`=사무실 백업 장비. → `sync-hosts.sh`.
2. **DB 대기로 붙이기** (클라우드 repo2에서 받아 VPN 부담을 줄인다):
   ```bash
   # srv2, postgres 사용자. booking.conf·zz-single.conf·pg_hba·pgbackrest.db.conf는 srv1과 같게 둔다
   pgbackrest --stanza=booking --repo=2 --type=standby \
     --recovery-option="primary_conninfo=host=db1.booking.internal user=replicator sslmode=require application_name=srv2" restore
   pg_ctlcluster 16 main start
   ```
   srv1에서 `select application_name, state, replay_lag from pg_stat_replication;` → `streaming`이면 계속 따라오는 중. (`replicator` 비밀번호는 srv2의 `~postgres/.pgpass`)
3. **MinIO 사이트 복제**: srv2에서 MinIO만 띄우고(`docker compose up -d minio`, `minio.env`는 srv1과 같게), srv1에서 `app/minio-init.sh add-site http://<srv2>:9000`. 기존 사진까지 복제되고, 이후로는 양쪽이 서로 맞춘다.
4. 앱 이미지 받기: `docker compose pull`. **api·worker는 아직 띄우지 않는다**(worker가 두 곳에서 돌면 안 되는 것은 코드가 막지만, 사무실 DB를 VPN 너머로 쓰게 된다).
5. 모니터링: srv2에 `monitoring/` 설치(이제 `ops`=srv2). 경보 대상은 전환 후 정리.
6. 리허설: srv2의 대기 DB를 건드리지 않고 스테이징에서 아래 §3을 한 번 해 본다.

## 3. 전환 (점검 공지 30분, 새벽)

| 순서 | 어디서 | 할 일 | 확인 |
|---|---|---|---|
| 1 | srv1 | `touch /etc/nginx/booking/maintenance.on` | 손님은 점검 화면, 사무실은 통과 |
| 2 | srv1 | `docker compose stop api worker` (worker는 하던 작업을 끝낸다) | |
| 3 | 양쪽 | srv1 `select pg_current_wal_lsn();` = srv2 `select pg_last_wal_replay_lsn();` | 같아질 때까지 |
| 4 | srv1 | `pg_ctlcluster 16 main stop -m fast` — **옛 주 DB를 확실히 멈춘다** | 두 곳이 동시에 쓰기를 받으면 안 된다 |
| 5 | srv2 | `pg_ctlcluster 16 main promote` | `select pg_is_in_recovery();` = `f` |
| 6 | srv2 | `compose.env`: `DB_IP`·`DB1_IP`=srv2 → `sync-hosts.sh` → `docker compose up -d` | 어드민 「운영 점검」 막힘 없음, `/healthz` |
| 7 | srv1 | `compose.env`: `APP1_IP`=srv2(VPN 주소) → `sync-hosts.sh` → `nginx -s reload` | DNS가 다 바뀌기 전까지 사무실로 오는 요청도 IDC로 넘긴다 |
| 8 | DNS | www·api·partner·admin·img의 A 레코드 → IDC 공인 IP | |
| 9 | 양쪽 | `rm /etc/nginx/booking/maintenance.on` | 실제 결제 1건(소액) → 쿠폰 발급·문자 → 취소 |
| 10 | 백업 장비 | `compose.env`: `DB1_IP`=srv2(VPN 주소) → `sync-hosts.sh` → `pgbackrest --stanza=booking check` → **전체 백업 1회**(repo1·2) | 승격으로 타임라인이 바뀌었다 |

- 토스 결제 결과·공급사 웹훅은 도메인으로 오므로 DNS를 따라온다. 점검 중 못 받은 결과는 업체가 다시 보낸다.
- 되돌리기(6번 전까지): srv2를 멈추고 srv1 PostgreSQL을 다시 켜고 점검 모드를 끈다. 6번 이후에 생긴 주문이 있으면 되돌리지 않고 앞으로 고친다.
- 예상 중단: 2~6번 10~20분.

## 4. 이중화 완성 (전환 후 1~2주)

1. srv1을 IDC로 옮겨 설치(같은 OS 디스크 그대로). 주소를 IDC 대역으로.
2. **srv1을 대기 DB로**: 옛 데이터 위에 차이만 받아 빠르다.
   ```bash
   pgbackrest --stanza=booking --delta --type=standby \
     --recovery-option="primary_conninfo=host=db1.booking.internal user=replicator sslmode=require application_name=srv1" restore
   ```
3. 두 서버의 `compose.env`를 최종값으로: `APP1_IP`=srv2, `APP2_IP`=srv1, `DB1_IP`=srv2, `DB2_IP`=srv1, **`DB_IP`=DB 가상 IP**, **`S3_IP`=내부 가상 IP**, `OPS_IP`=srv2. → 양쪽 `sync-hosts.sh`·`docker compose up -d`.
4. 주석 풀기:
   - `front/upstreams.conf`의 `app2` 줄 → 양쪽 `nginx -s reload`
   - `monitoring/targets/*.yml`의 `app2`·`db2` 줄, `docker compose --profile ha up -d`(pg-exporter-db2)
   - `db/pgbackrest.repo.conf`의 `pg2-host`·`backup-standby=y` (백업 장비)
5. **keepalived**(`front/keepalived.conf`) 양쪽 설치: WEB 가상 IP(공인 + 내부 S3)는 nginx가 살아 있는 쪽, DB 가상 IP는 쓰기 가능한 PostgreSQL이 있는 쪽으로 간다. DNS를 공인 가상 IP로.
6. 확인: srv2 nginx를 멈추면 WEB 가상 IP가 srv1로, api 한 대를 멈춰도 서비스 유지, 경보 `ApiDown`이 한 대만 가리킴, `ReplicationLag` 정상.
7. 사무실: 백업 장비와 UPS만 남는다(`ups/`는 백업 장비만). 사무실 IP를 업체 허용 목록에서 지운다. DNS TTL을 원래대로.
8. 사무실 서버실 경보(`site` 묶음)는 IDC에선 필요 없으면 지운다(UPS·온도는 IDC가 관리).

## 5. 2단계의 DB 장애 전환 (주 DB가 죽었을 때, 목표 1시간 안)

1. 경보 `PostgresDown` 확인 → 주 DB가 정말 죽었는지 확인. 살아 있으면 **확실히 멈춘다**(전원을 끄는 것까지).
2. 대기 쪽에서 `pg_ctlcluster 16 main promote`. DB 가상 IP는 keepalived가 쓰기 가능한 쪽으로 옮긴다(수 초). 앱은 끊긴 연결을 버리고 다시 붙는다.
3. 어드민 「운영 점검」·`/healthz`·경보 해제, worker 로그 확인.
4. 백업 장비: `pgbackrest check` → 전체 백업 1회. `pgbackrest.repo.conf`의 pg1·pg2 순서는 그대로 둬도 된다(pgBackRest가 주를 찾는다).
5. 죽었던 쪽을 고친 뒤 §4-2처럼 `--delta --type=standby` 복원으로 새 대기로 붙인다.

장애 전환 연습은 분기 1회(스테이징), 복원 연습은 월 1회.

## 6. 그 뒤 (3단계, 필요할 때만)

하루 1만 건을 크게 넘거나 한 서버의 부하가 커지면 역할을 나눈다: 앞단 2·앱 2·DB 2(DB 전용 서버면 `zz-single.conf` 삭제)·운영 관리 1. 같은 설정 파일을 그대로 쓰고 `compose.env`의 이름 주소와 `upstreams.conf`·`targets/`만 바꾼다. 사양은 [자체 서버 사양 검토 §3](../../docs/03-development/self-hosted-spec.md#3-확정-구성-하루-1만-건).
