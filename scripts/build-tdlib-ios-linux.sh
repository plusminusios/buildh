#!/usr/bin/env bash
# Кросс-сборка TDLib под iOS (устройство arm64) на Linux через kxbuild.
# Результат: ios/Rustgram/Libraries/libtdjson-static.xcframework.
set -euo pipefail

# Все выводы дублируются в logs/ — журнал сборки сохраняется.
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
LOG_DIR="$ROOT/logs"
mkdir -p "$LOG_DIR"
exec > >(tee -a "$LOG_DIR/build-tdlib-ios-linux.sh.log") 2>&1
echo "=== $(date '+%Y-%m-%d %H:%M:%S') build-tdlib-ios-linux.sh ==="

KXBUILD_HOME="${KXBUILD_HOME:-$HOME/kxbuild}"
export KXBUILD_HOME
export PATH="$KXBUILD_HOME/bin:$PATH"

TOOLCHAIN="$KXBUILD_HOME/Developer/Toolchains/6.4.0/usr"
SDK="$KXBUILD_HOME/Developer/Platforms/iPhoneOS.platform/Developer/SDKs/iPhoneOS.sdk"
if [[ ! -d "$SDK" || ! -x "$TOOLCHAIN/bin/clang" ]]; then
  echo "Нет iOS SDK/toolchain kxbuild. Сначала: kxbuild doctor" >&2
  exit 1
fi

CACHE="${RUSTGRAM_BUILD_CACHE:-$HOME/.cache/rustgram-ios}"
BUILD="$CACHE/tdlib"
IOS_MIN_VERSION="${IOS_MIN_VERSION:-16.0}"
OPENSSL_VERSION="${OPENSSL_VERSION:-3.5.7}"
JOBS="${JOBS:-$(nproc)}"
mkdir -p "$BUILD" "$CACHE/tools/bin" "$CACHE/openssl"

# CMake: системный или локальный venv (без sudo).
if command -v cmake >/dev/null 2>&1; then
  CMAKE_BIN="$(command -v cmake)"
else
  CMAKE_VENV="$CACHE/cmake-venv"
  if [[ ! -x "$CMAKE_VENV/bin/cmake" ]]; then
    python3 -m venv "$CMAKE_VENV"
    "$CMAKE_VENV/bin/pip" install -q cmake
  fi
  CMAKE_BIN="$CMAKE_VENV/bin/cmake"
fi

# gperf нужен только для генерации исходников TDLib.
if command -v gperf >/dev/null 2>&1; then
  GPERF_BIN="$(command -v gperf)"
else
  GPERF_BIN="$CACHE/tools/bin/gperf"
  if [[ ! -x "$GPERF_BIN" ]]; then
    SRC="$CACHE/tools/src"
    mkdir -p "$SRC"
    if [[ ! -d "$SRC/gperf-3.1" ]]; then
      # Офлайн: сначала локальный tarball из архива, сеть — только запасной путь.
      if [[ -f "$ROOT/vendor/tools/gperf-3.1.tar.gz" ]]; then
        cp "$ROOT/vendor/tools/gperf-3.1.tar.gz" "$SRC/gperf-3.1.tar.gz"
      else
        curl -fL -o "$SRC/gperf-3.1.tar.gz" https://ftp.gnu.org/pub/gnu/gperf/gperf-3.1.tar.gz
      fi
      tar -xzf "$SRC/gperf-3.1.tar.gz" -C "$SRC"
    fi
    (cd "$SRC/gperf-3.1" && ./configure --prefix="$CACHE/tools" && make -j2 && make install)
  fi
fi
export PATH="$(dirname "$GPERF_BIN"):$PATH"

# OpenSSL собираем из исходников с тем же минимальным iOS, что и TDLib,
# чтобы не зависеть от минимальной версии готовых архивов.
SSL_ROOT="$CACHE/openssl/ios${IOS_MIN_VERSION}"
if [[ ! -f "$SSL_ROOT/lib/libcrypto.a" || ! -f "$SSL_ROOT/lib/libssl.a" ]]; then
  SSL_SRC="$CACHE/openssl/src/openssl-$OPENSSL_VERSION"
  if [[ ! -d "$SSL_SRC" ]]; then
    mkdir -p "$CACHE/openssl/src"
    SSL_ARCHIVE="$CACHE/openssl/openssl-$OPENSSL_VERSION.tar.gz"
    if [[ ! -f "$SSL_ARCHIVE" ]]; then
      # Офлайн: сначала локальный tarball из архива, сеть — только запасной путь.
      if [[ -f "$ROOT/vendor/tools/openssl-$OPENSSL_VERSION.tar.gz" ]]; then
        cp "$ROOT/vendor/tools/openssl-$OPENSSL_VERSION.tar.gz" "$SSL_ARCHIVE"
      else
        curl -fL -o "$SSL_ARCHIVE" \
          "https://github.com/openssl/openssl/releases/download/openssl-$OPENSSL_VERSION/openssl-$OPENSSL_VERSION.tar.gz"
      fi
    fi
    tar -xzf "$SSL_ARCHIVE" -C "$CACHE/openssl/src"
  fi
  echo "Собираю OpenSSL $OPENSSL_VERSION для iOS $IOS_MIN_VERSION..."
  (
    cd "$SSL_SRC"
    make clean >/dev/null 2>&1 || true
    PATH="$TOOLCHAIN/bin:$PATH" \
    CROSS_TOP="$KXBUILD_HOME/Developer/Platforms/iPhoneOS.platform/Developer" \
    CROSS_SDK="iPhoneOS.sdk" \
      ./Configure ios64-cross no-shared no-tests no-apps no-docs \
        --prefix="$SSL_ROOT" --openssldir="$SSL_ROOT/ssl" \
        CFLAGS="-O3 -target arm64-apple-ios${IOS_MIN_VERSION} -isysroot $SDK -miphoneos-version-min=${IOS_MIN_VERSION}" \
        CC=clang CXX=clang++ AR=llvm-ar RANLIB=llvm-ranlib
    PATH="$TOOLCHAIN/bin:$PATH" make -j"$JOBS" build_libs
    PATH="$TOOLCHAIN/bin:$PATH" make install_sw
  )
fi

if [[ ! -f "$SSL_ROOT/lib/libcrypto.a" || ! -f "$SSL_ROOT/lib/libssl.a" ]]; then
  echo "Не удалось собрать OpenSSL для iOS $IOS_MIN_VERSION" >&2
  exit 1
fi

TD_DIR="$ROOT/vendor/td"
if [[ ! -f "$TD_DIR/CMakeLists.txt" ]]; then
  mkdir -p "$ROOT/vendor"
  git clone --depth 1 https://github.com/tdlib/td.git "$TD_DIR"
fi

# Если исходники TL уже сгенерированы (в поставляемом vendor/td они
# сгенерированы заранее), шаг пропускается: не нужны ни gperf, ни нативная
# cmake-конфигурация. Сгенерированные файлы лежат в td/generate/auto/…,
# а не в td/telegram (туда их кладёт генератор).
if [[ ! -f "$TD_DIR/td/generate/auto/td/telegram/td_api_0.cpp" ]]; then
  NATIVE_BUILD="$TD_DIR/native-build"
  # Кэш мог сохранить путь к gperf из прошлой сборки (например, /tmp/...).
  # Если такой файл пропал — пересоздаём каталог, иначе make упадёт.
  if [[ -f "$NATIVE_BUILD/CMakeCache.txt" ]]; then
    CACHED_GPERF="$(sed -n 's/^GPERF_EXECUTABLE:[^=]*=//p' "$NATIVE_BUILD/CMakeCache.txt")"
    if [[ -n "$CACHED_GPERF" && ! -x "$CACHED_GPERF" ]]; then
      rm -rf "$NATIVE_BUILD"
    fi
  fi
  "$CMAKE_BIN" -S "$TD_DIR" -B "$NATIVE_BUILD" \
    -DTD_GENERATE_SOURCE_FILES=ON -DCMAKE_BUILD_TYPE=Release \
    -DGPERF_EXECUTABLE="$GPERF_BIN"
  "$CMAKE_BIN" --build "$NATIVE_BUILD" --target prepare_cross_compiling -j"$JOBS"
fi

TOOLCHAIN_FILE="$BUILD/ios-device-toolchain.cmake"
cat > "$TOOLCHAIN_FILE" <<EOF
set(CMAKE_SYSTEM_NAME Darwin)
set(CMAKE_SYSTEM_VERSION 1)
set(CMAKE_SYSTEM_PROCESSOR arm64)
set(UNIX 1)
set(APPLE 1)
set(IOS 1)
set(CMAKE_TRY_COMPILE_TARGET_TYPE STATIC_LIBRARY)

set(CMAKE_C_COMPILER "$TOOLCHAIN/bin/clang")
set(CMAKE_CXX_COMPILER "$TOOLCHAIN/bin/clang++")
set(CMAKE_AR "$TOOLCHAIN/bin/llvm-ar")
set(CMAKE_RANLIB "$TOOLCHAIN/bin/llvm-ranlib")
set(CMAKE_STRIP "$TOOLCHAIN/bin/llvm-strip")
set(CMAKE_LIBTOOL "$TOOLCHAIN/bin/llvm-libtool-darwin")
set(CMAKE_INSTALL_NAME_TOOL "$TOOLCHAIN/bin/llvm-install-name-tool")

set(CMAKE_OSX_SYSROOT "$SDK")
set(CMAKE_OSX_ARCHITECTURES arm64)
set(CMAKE_C_FLAGS "-target arm64-apple-ios${IOS_MIN_VERSION} -isysroot $SDK -miphoneos-version-min=${IOS_MIN_VERSION}")
set(CMAKE_CXX_FLAGS "\${CMAKE_C_FLAGS} -stdlib=libc++")

set(CMAKE_FIND_ROOT_PATH "$SDK")
set(CMAKE_FIND_ROOT_PATH_MODE_PROGRAM NEVER)
set(CMAKE_FIND_ROOT_PATH_MODE_LIBRARY ONLY)
set(CMAKE_FIND_ROOT_PATH_MODE_INCLUDE ONLY)
set(CMAKE_FIND_ROOT_PATH_MODE_PACKAGE ONLY)
EOF

TD_BUILD="$BUILD/td-device-build"
TD_INSTALL="$BUILD/td-device-install"
rm -rf "$TD_BUILD" "$TD_INSTALL"
"$CMAKE_BIN" -S "$TD_DIR" -B "$TD_BUILD" \
  -DCMAKE_TOOLCHAIN_FILE="$TOOLCHAIN_FILE" \
  -DCMAKE_BUILD_TYPE=Release \
  -DBUILD_TESTING=OFF \
  -DTD_INSTALL_SHARED_LIBRARIES=OFF \
  -DTD_INSTALL_STATIC_LIBRARIES=ON \
  -DOPENSSL_FOUND=1 \
  -DOPENSSL_CRYPTO_LIBRARY="$SSL_ROOT/lib/libcrypto.a" \
  -DOPENSSL_SSL_LIBRARY="$SSL_ROOT/lib/libssl.a" \
  -DOPENSSL_INCLUDE_DIR="$SSL_ROOT/include" \
  "-DOPENSSL_LIBRARIES=$SSL_ROOT/lib/libcrypto.a;$SSL_ROOT/lib/libssl.a" \
  -DCMAKE_INSTALL_PREFIX="$TD_INSTALL"
"$CMAKE_BIN" --build "$TD_BUILD" --target install -j"$JOBS"

# Один archive со всеми статическими зависимостями TDLib и OpenSSL.
COMBINED="$BUILD/libtdjson.a"
python3 "$ROOT/scripts/merge-static-libs.py" \
  "$TOOLCHAIN/bin/llvm-ar" "$TOOLCHAIN/bin/llvm-ranlib" "$COMBINED" \
  "$TD_INSTALL/lib/libtdjson_static.a" \
  "$TD_INSTALL/lib/libtdjson_private.a" \
  "$TD_INSTALL/lib/libtdcore.a" \
  "$TD_INSTALL/lib/libtdapi.a" \
  "$TD_INSTALL/lib/libtdclient.a" \
  "$TD_INSTALL/lib/libtdmtproto.a" \
  "$TD_INSTALL/lib/libtdnet.a" \
  "$TD_INSTALL/lib/libtddb.a" \
  "$TD_INSTALL/lib/libtdactor.a" \
  "$TD_INSTALL/lib/libtde2e.a" \
  "$TD_INSTALL/lib/libtdutils.a" \
  "$TD_INSTALL/lib/libtdsqlite.a" \
  "$SSL_ROOT/lib/libssl.a" \
  "$SSL_ROOT/lib/libcrypto.a"

OUT="$ROOT/ios/Rustgram/Libraries/libtdjson-static.xcframework"
rm -rf "$OUT"
mkdir -p "$OUT/ios-arm64/Headers"
cp "$COMBINED" "$OUT/ios-arm64/libtdjson.a"
cp -R "$TD_INSTALL/include/." "$OUT/ios-arm64/Headers/"
python3 - "$OUT" <<'PY'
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

echo "TDLib XCFramework готов: $OUT"
