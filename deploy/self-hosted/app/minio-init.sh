#!/usr/bin/env bash
# MinIO 처음 설정 (앱 서버 1에서 한 번). 필요: mc (MinIO Client), /etc/booking/minio.env
# 1) 두 MinIO 별칭 2) 버킷 3) 두 서버 사이트 복제 4) 내려받기만 익명 허용 5) 앱용 서비스 계정(이 버킷만)
set -euo pipefail
source /etc/booking/minio.env
M1=http://10.0.10.11:9000
M2=http://10.0.10.12:9000
BUCKET=booking-media

mc alias set m1 "$M1" "$MINIO_ROOT_USER" "$MINIO_ROOT_PASSWORD"
mc alias set m2 "$M2" "$MINIO_ROOT_USER" "$MINIO_ROOT_PASSWORD"

# 사이트 복제는 버킷이 없는 쪽에 맞춰 만든다 → m2에는 만들지 않는다
mc mb --ignore-existing --with-versioning "m1/$BUCKET"
mc admin replicate add m1 m2
mc admin replicate info m1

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
echo "앱 서비스 계정 (app.env의 S3_ACCESS_KEY_ID·S3_SECRET_ACCESS_KEY에 넣는다):"
mc admin user svcacct add --policy /tmp/booking-app-policy.json m1 "$MINIO_ROOT_USER"
rm -f /tmp/booking-app-policy.json
