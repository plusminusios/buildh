#!/usr/bin/env bash
# Сборка iOS-приложения на Linux через kxbuild (без macOS/Xcode).
# Требуется iOS SDK от Apple: Xcode.xip или iPhoneOS.platform.zip + toolchain.zip.
set -euo pipefail

# Все выводы дублируются в logs/ — журнал сборки сохраняется.
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
LOG_DIR="$ROOT/logs"
mkdir -p "$LOG_DIR"
exec > >(tee -a "$LOG_DIR/build-ios-linux.sh.log") 2>&1
echo "=== $(date '+%Y-%m-%d %H:%M:%S') build-ios-linux.sh ==="

KXBUILD_HOME="${KXBUILD_HOME:-$HOME/kxbuild}"
export KXBUILD_HOME
export PATH="$KXBUILD_HOME/bin:$PATH"

# Arch Linux: Swift из kxbuild toolchain ищет libncurses.so.6, а в системе есть libncursesw.so.6.
LOCAL_LIB="$HOME/.local/lib"
mkdir -p "$LOCAL_LIB"
link_if_missing() { [[ -e "$2" || -L "$2" ]] || ln -s "$1" "$2"; }

TOOLCHAIN_LIB="$KXBUILD_HOME/Developer/Toolchains/6.4.0/usr/lib/swift/linux"
if [[ -d "$TOOLCHAIN_LIB" ]]; then
  link_if_missing /usr/lib/libncursesw.so.6 "$TOOLCHAIN_LIB/libncurses.so.6"
  link_if_missing /usr/lib/libncursesw.so.6 "$TOOLCHAIN_LIB/libtinfo.so.6"
  link_if_missing /usr/lib/libpanelw.so.6 "$TOOLCHAIN_LIB/libpanel.so.6"
  link_if_missing /usr/lib/libformw.so.6 "$TOOLCHAIN_LIB/libform.so.6"

  # C-модули Foundation в toolchain лежат в *_org, а SwiftPM ищет имена без суффикса.
  SWIFT_MODULES="$KXBUILD_HOME/Developer/Toolchains/6.4.0/usr/lib/swift"
  for module in os dispatch Block CoreFoundation _FoundationCShims _foundation_unicode shims; do
    link_if_missing "$SWIFT_MODULES/${module}_org" "$SWIFT_MODULES/$module"
  done

  # libxml2 с SONAME .2 нужен SwiftPM; в свежей Arch он называется .16.
  if [[ ! -e "$TOOLCHAIN_LIB/libxml2.so.2" && -e /usr/lib/libxml2.so.2 ]]; then
    link_if_missing /usr/lib/libxml2.so.2 "$TOOLCHAIN_LIB/libxml2.so.2"
  elif [[ ! -e "$TOOLCHAIN_LIB/libxml2.so.2" && -e /usr/lib/libxml2.so.16 ]]; then
    link_if_missing /usr/lib/libxml2.so.16 "$TOOLCHAIN_LIB/libxml2.so.2"
  fi
fi

link_if_missing /usr/lib/libncursesw.so.6 "$LOCAL_LIB/libncurses.so.6"
link_if_missing /usr/lib/libncursesw.so.6 "$LOCAL_LIB/libtinfo.so.6"
link_if_missing /usr/lib/libpanelw.so.6 "$LOCAL_LIB/libpanel.so.6"
link_if_missing /usr/lib/libformw.so.6 "$LOCAL_LIB/libform.so.6"
export LD_LIBRARY_PATH="$LOCAL_LIB${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"

if [[ -f "$KXBUILD_HOME/env.sh" ]]; then
  . "$KXBUILD_HOME/env.sh"
fi
if [[ -f "$KXBUILD_HOME/swiftly/env.sh" ]]; then
  . "$KXBUILD_HOME/swiftly/env.sh"
fi

command -v kxbuild >/dev/null || { echo "Нет kxbuild: curl -fsSL https://www.kxbuild.net/install.sh | bash" >&2; exit 1; }
command -v swift >/dev/null || { echo "Нет Swift 6.4.0 в $KXBUILD_HOME" >&2; exit 1; }

# kxbuild doctor НЕ запускаем автоматически: он может менять установленную
# SDK, а «|| true» прятал его диагностические ошибки. Пользователь запускает
# doctor вручную один раз; здесь только проверяем результат.
SDK="$KXBUILD_HOME/Developer/Platforms/iPhoneOS.platform"
if [[ ! -d "$SDK" ]]; then
  echo "iOS SDK не найден: $SDK" >&2
  echo "Скачайте Xcode_*.xip по Apple ID или iPhoneOS.platform.zip + toolchain.zip," >&2
  echo "положите архив в ~/Downloads и один раз выполните вручную: kxbuild doctor" >&2
  exit 1
fi


XCODEGEN_BIN=""
if command -v xcodegen >/dev/null 2>&1; then
  XCODEGEN_BIN="$(command -v xcodegen)"
elif [[ -x "$HOME/xcodegen/.build/release/xcodegen" ]]; then
  XCODEGEN_BIN="$HOME/xcodegen/.build/release/xcodegen"
fi

PROJECT="$ROOT/ios/Rustgram.xcodeproj"

if [[ -n "$XCODEGEN_BIN" ]]; then
  (cd "$ROOT/ios" && "$XCODEGEN_BIN" generate)
elif [[ -f "$PROJECT/project.pbxproj" ]]; then
  # Офлайн-путь: в архиве уже лежит сгенерированный .xcodeproj, полностью
  # соответствующий project.yml (включая PluginView.swift и версию 1.3.0-b1).
  echo "XcodeGen не найден — использую готовый ios/Rustgram.xcodeproj из архива (офлайн)."
  echo "Если измените ios/project.yml или список файлов — поставьте XcodeGen и перегенерируйте."
else
  echo "XcodeGen не найден — собираю из исходников через Swift toolchain kxbuild..."
  XCODEGEN_SRC="${XCODEGEN_SRC:-$HOME/xcodegen}"
  if [[ ! -d "$XCODEGEN_SRC/.git" ]]; then
    git clone --depth 1 https://github.com/yonaskolb/XcodeGen.git "$XCODEGEN_SRC"
  fi
  (cd "$XCODEGEN_SRC" && swift build -c release)
  XCODEGEN_BIN="$XCODEGEN_SRC/.build/release/xcodegen"
  (cd "$ROOT/ios" && "$XCODEGEN_BIN" generate)
fi

if [[ ! -d "$ROOT/ios/Rustgram/Libraries/libtdjson-static.xcframework" ]]; then
  echo "Нет libtdjson-static.xcframework — собираю TDLib кросс-компиляцией на Linux..."
  bash "$ROOT/scripts/build-tdlib-ios-linux.sh"
fi

bash "$ROOT/scripts/build-ios-dependencies.sh"

IPA="$ROOT/build/Rustgram-Debug.ipa"
mkdir -p "$ROOT/build"

kxbuild build "$PROJECT" --scheme Rustgram --config Debug \
  --setting CODE_SIGNING_ALLOWED=NO --ipa "$IPA"

echo "Готово: $IPA (unsigned, для TrollStore)."
echo "Для установки с подписью: kxbuild build \"$PROJECT\" --install (нужны сертификат и профиль в keychain/)."
