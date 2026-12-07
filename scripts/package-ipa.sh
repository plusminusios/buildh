#!/usr/bin/env bash
# Упаковка собранного .app в unsigned IPA (для TrollStore, AltStore и т.п.).
# Использование: scripts/package-ipa.sh [путь к .app] [путь к .ipa]
set -euo pipefail

# Все выводы дублируются в logs/ — журнал сборки сохраняется.
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
LOG_DIR="$ROOT/logs"
mkdir -p "$LOG_DIR"
exec > >(tee -a "$LOG_DIR/package-ipa.sh.log") 2>&1
echo "=== $(date '+%Y-%m-%d %H:%M:%S') package-ipa.sh ==="

APP="${1:-}"
OUT="${2:-$ROOT/build/Rustgram-unsigned.ipa}"

if [[ -z "$APP" ]]; then
  APP="$(find "$HOME/DerivedData" -type d -path '*/Build/Products/*-iphoneos/Rustgram.app' -print -quit)"
fi
if [[ -z "$APP" || ! -d "$APP" ]]; then
  echo "Не найден собранный Rustgram.app. Сначала: bash scripts/build-ios-linux.sh" >&2
  exit 1
fi

mkdir -p "$(dirname "$OUT")"
python3 - "$APP" "$OUT" <<'PY'
import os
import sys
import zipfile

app, out = sys.argv[1], sys.argv[2]
app_name = os.path.basename(app)
prefix = os.path.join("Payload", app_name)

with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED, compresslevel=6) as archive:
    for root, dirs, files in os.walk(app):
        for name in dirs:
            path = os.path.join(root, name)
            arcname = os.path.join(prefix, os.path.relpath(path, app)) + "/"
            info = zipfile.ZipInfo(arcname)
            info.external_attr = (0o40755 << 16) | 0x10
            archive.writestr(info, b"")
        for name in files:
            path = os.path.join(root, name)
            arcname = os.path.join(prefix, os.path.relpath(path, app))
            archive.write(path, arcname)

print(f"{out}: {os.path.getsize(out)} bytes")
PY
