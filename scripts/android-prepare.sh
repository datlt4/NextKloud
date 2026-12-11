#!/usr/bin/env bash
# Tạo project Android (src-tauri/gen/android, gitignored) rồi áp các chỉnh sửa của NextKloud.
set -euo pipefail
cd "$(dirname "$0")/../apps/desktop"
[ -d src-tauri/gen/android ] || npx tauri android init --ci
G=src-tauri/gen/android/app/src/main
cp -r src-tauri/icons/android/. $G/res/
cp src-tauri/android/MainActivity.kt $G/java/com/nextkloud/app/MainActivity.kt
# Server thường là http trong LAN/VPN
sed -i 's/\${usesCleartextTraffic}/true/' $G/AndroidManifest.xml
