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
# Build-logic plugins also live on Maven Central; the plugin portal alone misses them on a fresh cache.
S=src-tauri/gen/android/settings.gradle
grep -q pluginManagement $S ||
  { printf 'pluginManagement {\n    repositories {\n        gradlePluginPortal()\n        google()\n        mavenCentral()\n    }\n}\n\n'; cat $S; } > $S.tmp && mv $S.tmp $S
