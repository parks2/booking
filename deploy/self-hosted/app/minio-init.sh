#!/usr/bin/env bash
# MinIO 설정. 필요: mc (MinIO Client), /etc/booking/minio.env
#
#   ./minio-init.sh                         1단계: 처음 한 번 (단일 서버). 버킷·익명 내려받기·앱 서비스 계정
#   ./minio-init.sh add-site http://<새 MinIO>:9000
#                                           2단계: 비어 있는 새 MinIO를 사이트 복제로 붙인다
#                                           (IDC 이전·이중화). 버킷·정책·서비스 계정과 기존 사진까지 따라간다
#
# 새 MinIO는 버킷이 없는 빈 상태여야 하고 관리자 계정이 같아야 한다(minio.env를 그대로 복사).
set -euo pipefail
source /etc/booking/minio.env
M1=${M1:-http://app1.booking.internal:9000}
BUCKET=booking-media
mc alias set m1 "$M1" "$MINIO_ROOT_USER" "$MINIO_ROOT_PASSWORD" >/dev/null

if [[ "${1:-}" == "add-site" ]]; then
  M2=${2:?새 MinIO 주소 (예: http://10.20.0.12:9000)}
  mc alias set m2 "$M2" "$MINIO_ROOT_USER" "$MINIO_ROOT_PASSWORD" >/dev/null
  mc admin replicate add m1 m2
  mc admin replicate resync start m1 m2     # 붙이기 전에 있던 사진도 보낸다
  mc admin replicate info m1
  echo "진행 상황: mc admin replicate resync status m1 m2 — 끝나면 객체 수 비교: mc ls -r --summarize m1/$BUCKET / m2/$BUCKET"
  exit 0
fi

# 버전 관리를 켜 둔다: 사이트 복제의 조건이라 2단계에서 다시 만들 필요가 없다
mc mb --ignore-existing --with-versioning "m1/$BUCKET"

cat > /tmp/booking-app-policy.json <<JSON
{ "Version": "2012-10-17",
  "Statement": [{ "Effect": "Allow",
    "Action": ["s3:GetObject", "s3:PutObject", "s3:DeleteObject"],
    "Resource": ["arn:aws:s3:::$BUCKET/*"] }] }
JSON
mc admin policy create m1 booking-app /tmp/booking-app-policy.json
# 공개 주소(img.example.com)는 앞단 nginx가 MinIO로 넘긴다. MinIO는 내부망에서만 열려 있으므로
# 버킷은 "객체 내려받기만" 익명 허용한다 (목록 보기는 막힘 — 키를 모르면 못 읽는다)
mc anonymous set download "m1/$BUCKET"
# 지운 사진의 옛 버전은 30일 뒤 정리 (버전 관리로 용량이 계속 늘지 않게)
mc ilm rule add --noncurrent-expire-days 30 "m1/$BUCKET"
echo "앱 서비스 계정 (app.env의 S3_ACCESS_KEY_ID·S3_SECRET_ACCESS_KEY에 넣는다):"
mc admin user svcacct add --policy /tmp/booking-app-policy.json m1 "$MINIO_ROOT_USER"
rm -f /tmp/booking-app-policy.json
