#!/usr/bin/env bash
# Gắn file build mobile (APK/IPA) vào release vX.Y.Z của phiên bản hiện tại, tạo mới nếu chưa có.
# IPA Resign Dashboard / nextkloud-ios-resign.sh lấy bản mới từ release `latest` và so số version theo tên tag.
# Dùng: attach-mobile.sh <file> [tag]. Cần: gh + GH_TOKEN, chạy trong checkout.
set -euo pipefail
F="$(cd "$(dirname "$1")" && pwd)/$(basename "$1")"
cd "$(dirname "$0")/.."
# Có tag truyền vào (gọi từ release.yml): release đó đã có sẵn (draft), chỉ cần đẩy file lên.
if [ -n "${2:-}" ]; then gh release upload "$2" "$F" --clobber; exit; fi
TAG="v$(node -p "require('./apps/desktop/package.json').version")"
if ! gh release view "$TAG" >/dev/null 2>&1; then
  PREV=$(gh release view --json tagName -q .tagName 2>/dev/null || true)
  # Chạy song song với job kia: bên thua cuộc chỉ cần release đã tồn tại.
  gh release create "$TAG" --target "$GITHUB_SHA" --latest --title "NextKloud $TAG (mobile)" \
    --notes "Android APK / iOS IPA build tự động; bản desktop xem release trước." || gh release view "$TAG" >/dev/null
  # Updater desktop đọc latest.json của release mới nhất: chép từ release trước để khỏi 404.
  if [ -n "$PREV" ] && [ "$PREV" != "$TAG" ]; then
    mkdir -p /tmp/lj && gh release download "$PREV" -p latest.json -D /tmp/lj --clobber 2>/dev/null &&
      gh release upload "$TAG" /tmp/lj/latest.json --clobber || true
  fi
  # Giữ 3 release mobile gần nhất (chỉ những release có tiêu đề "(mobile)").
  gh release list --limit 100 --json tagName,name -q '.[] | select(.name | endswith("(mobile)")) | .tagName' |
    sort -V -r | tail -n +4 | while read -r t; do gh release delete "$t" --yes --cleanup-tag || true; done
fi
gh release upload "$TAG" "$F" --clobber
