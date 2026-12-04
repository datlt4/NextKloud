#!/bin/sh
# Jetson Nano (arm64, không có docker compose): worker phụ ~10% việc, 3 nhân.
set -e
cd "$(dirname "$0")"
docker build -t hienanh/vifasttts-cpu:latest .
docker rm -f vifasttts-cpu 2>/dev/null || true
docker run -d --name vifasttts-cpu --restart unless-stopped --cpus 3 -p 7862:7862 \
  -e NODE_NAME=nano -e VIFASTT_INTRA_THREADS=3 -e WORKERS=1 hienanh/vifasttts-cpu:latest
