#!/usr/bin/env bash
# compose.env 의 *_IP 값을 /etc/hosts 의 "booking" 구역에 그대로 옮긴다 (그 구역만 다시 쓴다).
# 사용: sudo ./sync-hosts.sh /etc/booking/compose.env [/etc/hosts]
set -euo pipefail
ENV_FILE=${1:?compose.env 경로}
HOSTS=${2:-/etc/hosts}
declare -A NAMES=([APP1_IP]=app1 [APP2_IP]=app2 [DB_IP]=db [DB1_IP]=db1 [DB2_IP]=db2
                  [S3_IP]=s3 [OPS_IP]=ops [BACKUP_IP]=backup)
block="# >>> booking (sync-hosts.sh가 관리 — 직접 고치지 말 것)"$'\n'
while IFS='=' read -r key val; do
  val=${val%%#*}; val=${val//[[:space:]]/}
  [[ -n "${NAMES[$key]:-}" && -n "$val" ]] || continue
  [[ "$val" =~ ^[0-9]+(\.[0-9]+){3}$ ]] || { echo "잘못된 주소: $key=$val" >&2; exit 1; }
  block+="$val ${NAMES[$key]}.booking.internal"$'\n'
done < <(grep -E '^[A-Z0-9_]+_IP=' "$ENV_FILE")
block+="# <<< booking"
tmp=$(mktemp)
awk '/^# >>> booking/{skip=1} !skip{print} /^# <<< booking/{skip=0}' "$HOSTS" > "$tmp"
printf '%s\n' "$block" >> "$tmp"
cat "$tmp" > "$HOSTS" && rm -f "$tmp"
echo "$HOSTS 갱신:"; sed -n '/^# >>> booking/,/^# <<< booking/p' "$HOSTS"
