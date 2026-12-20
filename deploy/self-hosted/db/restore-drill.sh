#!/usr/bin/env bash
# 월 1회 복원 연습 (스테이징 서버에서). 백업으로 실제 복원해 보고 숫자가 맞는지 본다.
# 사용: restore-drill.sh ["2027-01-15 13:00:00+09"]   ← 시각을 주면 그 시점으로(PITR), 없으면 가장 최근
set -euo pipefail
TARGET=${1:-}
DATA=/var/lib/postgresql/16/drill
PORT=55432
sudo -u postgres rm -rf "$DATA"
sudo -u postgres mkdir -p "$DATA"
if [[ -n "$TARGET" ]]; then
  sudo -u postgres pgbackrest --stanza=booking --pg1-path="$DATA" --type=time --target="$TARGET" \
    --target-action=promote restore
else
  sudo -u postgres pgbackrest --stanza=booking --pg1-path="$DATA" restore
fi
# 복원본은 WAL을 보관하지 않게 (운영 저장소를 더럽히지 않음)
echo "archive_mode = off" | sudo -u postgres tee -a "$DATA/postgresql.auto.conf" >/dev/null
sudo -u postgres /usr/lib/postgresql/16/bin/pg_ctl -D "$DATA" -o "-p $PORT" -w -t 600 start
psql() { sudo -u postgres /usr/bin/psql -p "$PORT" -d booking -Atc "$1"; }
echo "마지막 주문 시각: $(psql "SELECT max(created_at) FROM orders")"
echo "주문 수:          $(psql "SELECT count(*) FROM orders")"
echo "원장 행 수:       $(psql "SELECT count(*) FROM ledger_entries")"
echo "마이그레이션:     $(psql "SELECT max(version) FROM _sqlx_migrations")"
sudo -u postgres /usr/lib/postgresql/16/bin/pg_ctl -D "$DATA" -m fast stop
echo "복원 연습 끝. 결과를 운영 기록에 남기세요 (날짜·대상 시각·걸린 시간·위 숫자)."
