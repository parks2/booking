# 웹 정적 파일 이미지 (shop · admin · partner). 저장소 루트의 client/ 에서:
#   docker build -t booking-admin --build-arg APP=admin \
#     --build-arg VITE_API_URL=https://api.example.com \
#     --build-arg VITE_ASSET_ORIGINS=https://img.example.com client/
# TLS는 앞단(로드밸런서·CDN)에서 끝내고 컨테이너는 8080으로 받는다.
FROM node:22-bookworm-slim AS build
ARG APP=shop
ARG VITE_API_URL=
ARG VITE_ASSET_ORIGINS=
ARG VITE_PAYMENT_PROVIDER=
ARG VITE_TOSS_CLIENT_KEY=
ENV VITE_API_URL=$VITE_API_URL VITE_ASSET_ORIGINS=$VITE_ASSET_ORIGINS \
    VITE_PAYMENT_PROVIDER=$VITE_PAYMENT_PROVIDER VITE_TOSS_CLIENT_KEY=$VITE_TOSS_CLIENT_KEY
RUN corepack enable
WORKDIR /src
COPY . .
RUN pnpm install --frozen-lockfile --filter "@yeogi/${APP}..." \
 && pnpm --filter "@yeogi/${APP}" build \
 && mkdir -p /out && cp -r "apps/${APP}/dist/." /out/

FROM nginx:1.27-alpine
ARG APP=shop
COPY deploy/spa.conf /etc/nginx/conf.d/default.conf
COPY --from=build /out /usr/share/nginx/html
EXPOSE 8080
