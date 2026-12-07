#!/usr/bin/env bash
# Вызывается Xcode перед сборкой: собирает Rust-статик-library для устройства
# и симулятора, генерирует Swift-биндинги UniFFI.
set -euo pipefail

# Все выводы дублируются в logs/ — журнал сборки сохраняется.
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
LOG_DIR="$ROOT/logs"
mkdir -p "$LOG_DIR"
exec > >(tee -a "$LOG_DIR/build-ios-dependencies.sh.log") 2>&1
echo "=== $(date '+%Y-%m-%d %H:%M:%S') build-ios-dependencies.sh ==="

cd "$ROOT"

if [[ -f "$HOME/.cargo/env" ]]; then
  . "$HOME/.cargo/env"
else
  export PATH="$HOME/.cargo/bin:$PATH"
fi

OUT="$ROOT/ios/Rustgram/Libraries"
GEN="$ROOT/ios/Rustgram/Generated"
mkdir -p "$OUT" "$GEN"

# Linux-сборка опирается на реальный iPhone (arm64). Симуляторных SDK/target здесь нет,
# поэтому собираем только устройство; XCFramework TDLib тоже device-only.
rustup target add aarch64-apple-ios >/dev/null

# cdylib в манифесте нужен только для host-биндингов. Для iOS он линкуется
# с неразрешёнными td_json_client_* — их подключит XCFramework в Xcode.
KXBUILD_HOME="${KXBUILD_HOME:-$HOME/kxbuild}"
export PATH="$KXBUILD_HOME/bin:$PATH"
export SDKROOT="${SDKROOT:-$KXBUILD_HOME/Developer/Platforms/iPhoneOS.platform/Developer/SDKs/iPhoneOS.sdk}"
RUSTFLAGS="${RUSTFLAGS:+$RUSTFLAGS }-C link-arg=-Wl,-undefined,dynamic_lookup" \
  cargo build --release -p rustgram-core --lib \
    --features tdlib-ffi --target aarch64-apple-ios

TARGET="$ROOT/target"
cp "$TARGET/aarch64-apple-ios/release/librustgram_core.a" "$OUT/librustgram_core.a"

# UniFFI-биндинги платформо-независимы — генерируем их хост-сборкой.
cargo build -p rustgram-core --lib --features bindgen
case "$(uname -s)" in
  Darwin) HOST_LIB="$TARGET/debug/librustgram_core.dylib" ;;
  *) HOST_LIB="$TARGET/debug/librustgram_core.so" ;;
esac
cargo run -p rustgram-core --features bindgen --bin uniffi-bindgen -- \
  generate --library "$HOST_LIB" \
  --language swift --out-dir "$GEN"

if [[ ! -d "$OUT/libtdjson-static.xcframework" ]]; then
  echo "TDLib ещё не собран. Выполните: bash scripts/build-tdlib-ios.sh" >&2
  exit 1
fi

echo "Rust core and bindings готовы."
