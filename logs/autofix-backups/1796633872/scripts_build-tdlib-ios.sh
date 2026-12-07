#!/usr/bin/env bash
# Собирает официальный TDLib под iOS (macOS + Xcode) и упаковывает
# СТАТИЧЕСКИЙ XCFramework libtdjson-static.xcframework.
#
# Почему не пример из vendor/td/example/ios: его build.sh собирает
# ДИНАМИЧЕСКИЙ libtdjson.dylib (xcodebuild-frameworks), а iOS не
# принимает приложения со своими dylib. Поэтому собираем статические
# библиотеки напрямую через CMake, как это делает Linux-скрипт.
# Требуется macOS + полный Xcode, Homebrew.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
TD_DIR="$ROOT/vendor/td"
OUT_DIR="$ROOT/ios/Rustgram/Libraries"
LOG_DIR="$ROOT/logs"
mkdir -p "$LOG_DIR"
LOG="$LOG_DIR/build-tdlib-ios.log"
exec > >(tee -a "$LOG") 2>&1
echo "=== $(date '+%Y-%m-%d %H:%M:%S') build-tdlib-ios.sh ==="

command -v brew >/dev/null || { echo "Нужен Homebrew: https://brew.sh" >&2; exit 1; }
xcode-select -p | grep -q "Xcode.app" || {
  echo "Включите полный Xcode: sudo xcode-select -s /Applications/Xcode.app/Contents/Developer" >&2
  exit 1
}

command -v cmake >/dev/null || brew install cmake >/dev/null

# gperf нужен только если TL-исходники ещё не сгенерированы
# (в поставляемом vendor/td они уже сгенерированы заранее).
if [[ ! -f "$TD_DIR/td/generate/auto/td/telegram/td_api_0.cpp" ]] && ! command -v gperf >/dev/null; then
  brew list gperf >/dev/null 2>&1 || brew install gperf >/dev/null
fi

if [[ ! -f "$TD_DIR/CMakeLists.txt" ]]; then
  mkdir -p "$ROOT/vendor"
  git clone --depth 1 https://github.com/tdlib/td.git "$TD_DIR"
fi

# Часть исходников TDLib генерируется нативной сборкой. В поставляемом
# vendor/td они уже сгенерированы — этот шаг пропускается.
if [[ ! -f "$TD_DIR/td/generate/auto/td/telegram/td_api_0.cpp" ]]; then
  mkdir -p "$TD_DIR/native-build"
  cmake -S "$TD_DIR" -B "$TD_DIR/native-build" -DTD_GENERATE_SOURCE_FILES=ON
  cmake --build "$TD_DIR/native-build" --target prepare_cross_compiling
fi

# Статическая сборка под arm64-устройство.
BUILD="$ROOT/target/tdlib-ios-device"
INSTALL="$ROOT/target/tdlib-ios-device-install"
rm -rf "$BUILD" "$INSTALL"
cmake -S "$TD_DIR" -B "$BUILD" \
  -DCMAKE_SYSTEM_NAME=Darwin \
  -DCMAKE_SYSTEM_PROCESSOR=arm64 \
  -DCMAKE_OSX_SYSROOT=iphoneos \
  -DCMAKE_OSX_ARCHITECTURES=arm64 \
  -DCMAKE_BUILD_TYPE=Release \
  -DBUILD_TESTING=OFF \
  -DTD_INSTALL_SHARED_LIBRARIES=OFF \
  -DTD_INSTALL_STATIC_LIBRARIES=ON \
  -DCMAKE_INSTALL_PREFIX="$INSTALL"
cmake --build "$BUILD" --target install -j"$(sysctl -n hw.ncpu)"

# Объединяем статические библиотеки в один archive.
COMBINED="$BUILD/libtdjson.a"
libs=(
  "$INSTALL/lib/libtdjson_static.a"
  "$INSTALL/lib/libtdjson_private.a"
  "$INSTALL/lib/libtdcore.a"
  "$INSTALL/lib/libtdapi.a"
  "$INSTALL/lib/libtdclient.a"
  "$INSTALL/lib/libtdmtproto.a"
  "$INSTALL/lib/libtdnet.a"
  "$INSTALL/lib/libtddb.a"
  "$INSTALL/lib/libtdactor.a"
  "$INSTALL/lib/libtde2e.a"
  "$INSTALL/lib/libtdutils.a"
  "$INSTALL/lib/libtdsqlite.a"
)
existing=()
for lib in "${libs[@]}"; do
  [[ -f "$lib" ]] && existing+=("$lib")
done
# libtool -static объединяет archives без перекомпиляции.
rm -f "$COMBINED"
libtool -static -o "$COMBINED" "${existing[@]}"

mkdir -p "$OUT_DIR"
rm -rf "$OUT_DIR/libtdjson-static.xcframework"
mkdir -p "$OUT_DIR/libtdjson-static.xcframework/ios-arm64/Headers"
cp "$COMBINED" "$OUT_DIR/libtdjson-static.xcframework/ios-arm64/libtdjson.a"
cp -R "$INSTALL/include/." "$OUT_DIR/libtdjson-static.xcframework/ios-arm64/Headers/"
python3 - "$OUT_DIR/libtdjson-static.xcframework" <<'PY'
from pathlib import Path
import plistlib
import sys

root = Path(sys.argv[1])
info = {
    "CFBundlePackageType": "XFWK",
    "XCFrameworkFormatVersion": "1.0",
    "AvailableLibraries": [{
        "LibraryIdentifier": "ios-arm64",
        "LibraryPath": "libtdjson.a",
        "BinaryPath": "libtdjson.a",
        "HeadersPath": "Headers",
        "SupportedPlatform": "ios",
        "SupportedArchitectures": ["arm64"],
    }],
}
with (root / "Info.plist").open("wb") as fh:
    plistlib.dump(info, fh)
PY

echo "TDLib статический XCFramework готов: $OUT_DIR/libtdjson-static.xcframework"
