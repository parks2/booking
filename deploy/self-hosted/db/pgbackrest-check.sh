#!/usr/bin/env bash
# 마지막 백업이 36시간 안에 성공했는지 → node-exporter textfile로 내보낸다 (경보: BackupTooOld)
set -euo pipefail
OUT=/var/lib/node_exporter/textfile/pgbackrest.prom
stop=$(pgbackrest --stanza=booking --output=json info | python3 -c '
import json,sys; b=json.load(sys.stdin)[0]["backup"]; print(b[-1]["timestamp"]["stop"] if b else 0)')
{
  echo "# HELP booking_backup_last_success_timestamp_seconds 마지막으로 끝난 pgBackRest 백업"
  echo "# TYPE booking_backup_last_success_timestamp_seconds gauge"
  echo "booking_backup_last_success_timestamp_seconds $stop"
} > "$OUT.tmp" && mv "$OUT.tmp" "$OUT"
