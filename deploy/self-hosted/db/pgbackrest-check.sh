#!/usr/bin/env bash
# 저장소별 마지막 백업 완료 시각 → node-exporter textfile (경보: BackupTooOld, repo 라벨로 구분)
set -euo pipefail
OUT=/var/lib/node_exporter/textfile/pgbackrest.prom
{
  echo "# HELP booking_backup_last_success_timestamp_seconds 저장소별 마지막으로 끝난 pgBackRest 백업"
  echo "# TYPE booking_backup_last_success_timestamp_seconds gauge"
  for repo in 1 2; do
    stop=$(pgbackrest --stanza=booking --repo=$repo --output=json info 2>/dev/null | python3 -c '
import json,sys
try:
    b=json.load(sys.stdin)[0]["backup"]; print(b[-1]["timestamp"]["stop"] if b else 0)
except Exception: print(0)')
    echo "booking_backup_last_success_timestamp_seconds{repo=\"$repo\"} $stop"
  done
} > "$OUT.tmp" && mv "$OUT.tmp" "$OUT"
