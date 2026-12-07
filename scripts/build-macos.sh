#!/usr/bin/env bash
# Одна команда для подготовки iOS-проекта на macOS.
# Закрывает Xcode, собирает TDLib и Rust-ядро, генерирует .xcodeproj.
set -euo pipefail

# Все выводы дублируются в logs/ — журнал сборки сохраняется.
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
LOG_DIR="$ROOT/logs"
mkdir -p "$LOG_DIR"
exec > >(tee -a "$LOG_DIR/build-macos.sh.log") 2>&1
echo "=== $(date '+%Y-%m-%d %H:%M:%S') build-macos.sh ==="


if [[ "$(uname -s)" != "Darwin" ]]; then
  echo "Этот сценарий рассчитан на macOS (Xcode и iOS SDK)." >&2
  echo "На Linux используйте: bash scripts/build-ios-linux.sh" >&2
  exit 1
fi

DEVELOPER_DIR="$(xcode-select -p 2>/dev/null || true)"
if [[ "$DEVELOPER_DIR" != *"Xcode.app/Contents/Developer"* ]]; then
  echo "Нужен полный Xcode, а не только Command Line Tools." >&2
  echo "Выполните: sudo xcode-select -s /Applications/Xcode.app/Contents/Developer" >&2
  exit 1
fi

command -v brew >/dev/null || { echo "Нужен Homebrew: https://brew.sh" >&2; exit 1; }
command -v xcodegen >/dev/null || brew install xcodegen

if [[ ! -d "$ROOT/ios/Rustgram/Libraries/libtdjson-static.xcframework" ]]; then
  bash "$ROOT/scripts/build-tdlib-ios.sh"
fi

bash "$ROOT/scripts/build-ios-dependencies.sh"

(
  cd "$ROOT/ios"
  xcodegen generate
)

echo "Готово: $ROOT/ios/Rustgram.xcodeproj"
echo "Откройте проект, выберите свой Development Team в Signing и запустите на симуляторе или устройстве."

if [[ "${1:-}" == "--open" ]]; then
  open "$ROOT/ios/Rustgram.xcodeproj"
fi
