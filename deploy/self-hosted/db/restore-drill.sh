#!/usr/bin/env bash
# 월 1회 복원 연습 (스테이징 서버에서). 백업으로 실제 복원해 보고 숫자가 맞는지 본다.
# 사용: restore-drill.sh ["2027-01-15 13:00:00+09"]   ← 시각을 주면 그 시점으로(PITR), 없으면 가장 최근
#       REPO=2 restore-drill.sh                       ← 사무실 밖 클라우드 백업으로 (분기 1회는 이쪽으로도)
set -euo pipefail
TARGET=${1:-}
DATA=/var/lib/postgresql/16/drill
PORT=55432
sudo -u postgres rm -rf "$DATA"
sudo -u postgres mkdir -p "$DATA"
if [[ -n "$TARGET" ]]; then
  sudo -u postgres pgbackrest --stanza=booking --pg1-path="$DATA" --type=time --target="$TARGET" \
    --target-action=promote --repo=${REPO:-1} restore
else
  sudo -u postgres pgbackrest --stanza=booking --pg1-path="$DATA" --repo=${REPO:-1} restore
fi
# Ubuntu는 설정 파일이 데이터 폴더 밖(/etc)이라 백업에 없다 → 복원 연습용 최소 설정
# 복원본은 WAL을 보관하지 않게 (운영 저장소를 더럽히지 않음), 로컬 소켓으로만
sudo -u postgres tee "$DATA/postgresql.conf" >/dev/null <<CONF
port = $PORT
listen_addresses = ''
unix_socket_directories = '/tmp'
shared_buffers = '2GB'
archive_mode = off
hot_standby = on
CONF
echo "local all all peer" | sudo -u postgres tee "$DATA/pg_hba.conf" >/dev/null
sudo -u postgres /usr/lib/postgresql/16/bin/pg_ctl -D "$DATA" -l "$DATA/drill.log" -w -t 600 start
psql() { sudo -u postgres /usr/bin/psql -h /tmp -p "$PORT" -d booking -Atc "$1"; }
echo "마지막 주문 시각: $(psql "SELECT max(created_at) FROM orders")"
echo "주문 수:          $(psql "SELECT count(*) FROM orders")"
echo "원장 행 수:       $(psql "SELECT count(*) FROM ledger_entries")"
echo "마이그레이션:     $(psql "SELECT max(version) FROM _sqlx_migrations")"
sudo -u postgres /usr/lib/postgresql/16/bin/pg_ctl -D "$DATA" -m fast stop
echo "복원 연습 끝. 결과를 운영 기록에 남기세요 (날짜·대상 시각·걸린 시간·위 숫자)."
