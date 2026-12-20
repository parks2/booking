# api·worker 운영 이미지. 빌드: docker build -t booking-server server/
# 실행: docker run booking-server            (api, 8080)
#       docker run booking-server worker     (배치·발송)
#       docker run booking-server api media migrate /data/storage --from-url /files   (로컬 → S3 옮기기)
# 마이그레이션·글꼴은 바이너리에 들어 있어 따로 복사하지 않는다. 환경 변수는 docs/03-development/deploy-checklist.md
FROM rust:1-bookworm AS build
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY crates crates
COPY migrations migrations
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target \
    cargo build --release --locked -p api -p worker \
 && mkdir -p /out && cp target/release/api target/release/worker /out/

FROM debian:bookworm-slim
RUN apt-get update \
 && apt-get install -y --no-install-recommends ca-certificates tzdata \
 && rm -rf /var/lib/apt/lists/* \
 && useradd --system --uid 10001 --no-create-home app
COPY --from=build /out/api /out/worker /usr/local/bin/
USER app
ENV APP_ENV=production PORT=8080 LOG_FORMAT=json
EXPOSE 8080
HEALTHCHECK --interval=30s --timeout=3s CMD ["bash", "-c", "exec 3<>/dev/tcp/127.0.0.1/8080"]
CMD ["api"]
