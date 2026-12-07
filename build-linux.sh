#!/usr/bin/env bash
# build-linux.sh — ЕДИНСТВЕННЫЙ вход сборки на Linux (хост).
#
# Полный цикл одной командой: детект среды → проверки инструментов →
# AutoFix → fmt → clippy → check → test → сборка (debug+release) →
# (опция --ios) кросс-сборка iOS через kxbuild → валидация артефактов →
# отчёт в logs/build-linux-report.md.
#
# Использование:
#   ./build-linux.sh              # полный цикл (debug+release, тесты)
#   ./build-linux.sh --fast       # без тестов и debug-сборки
#   ./build-linux.sh --ios        # дополнительно кросс-сборка iOS (нужен kxbuild+SDK)
#   ./build-linux.sh --no-tests   # без cargo test
#   ./build-linux.sh --clean      # почистить кеш перед сборкой
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
cd "$ROOT"
LOG_DIR="$ROOT/logs"
mkdir -p "$LOG_DIR"
REPORT="$LOG_DIR/build-linux-report.md"
exec > >(tee -a "$LOG_DIR/build-linux.sh.log") 2>&1

FAST=0; IOS=0; TESTS=1; CLEAN=0
for arg in "$@"; do
  case "$arg" in
    --fast) FAST=1 ;;
    --ios) IOS=1 ;;
    --no-tests) TESTS=0 ;;
    --clean) CLEAN=1 ;;
    *) echo "Неизвестный аргумент: $arg"; echo "Использование: ./build-linux.sh [--fast|--ios|--no-tests|--clean]"; exit 2 ;;
  esac
done

SECTION() { echo; echo "## $1"; }
OK() { echo "  [OK] $1"; }
FAIL() { echo "  [FAIL] $1"; FAILED=1; }
FAILED=0
STEPS_OK=0; STEPS_FAIL=0
mark() { if [ "$1" -eq 0 ]; then STEPS_OK=$((STEPS_OK+1)); OK "$2"; else STEPS_FAIL=$((STEPS_FAIL+1)); FAIL "$2"; fi }

echo "=== $(date '+%Y-%m-%d %H:%M:%S') build-linux.sh (Rustgram 1.3.0-b1) ==="

# --- 1. Детект среды -------------------------------------------------------
SECTION "Среда"
OS="$(uname -s)"; ARCH="$(uname -m)"
echo "  ОС: $OS · Архитектура: $ARCH"
if [ "$OS" != "Linux" ]; then
  echo "  Это не Linux. На macOS используйте scripts/build-macos.sh, на iPhone — ./build-ios.sh"
  exit 1
fi
mark $? "платформа Linux"

# --- 2. Инструменты ---------------------------------------------------------
SECTION "Инструменты"
if [ -f "$HOME/.cargo/env" ]; then . "$HOME/.cargo/env"; fi
export PATH="$HOME/.cargo/bin:$PATH"
for tool in cargo rustc; do
  if command -v "$tool" >/dev/null; then OK "$tool: $("$tool" --version | head -1)"; else FAIL "$tool не найден (установите rustup)"; fi
done
command -v cargo >/dev/null || exit 1
if command -v cc >/dev/null; then OK "линкер cc: $(cc --version | head -1)"; else FAIL "cc/clang не найден"; fi
[ -x ./build-linux.sh ] || chmod +x ./build-linux.sh ./build-ios.sh 2>/dev/null || true

# --- 3. AutoFix --------------------------------------------------------------
SECTION "AutoFix (план → бэкап → правка → проверка)"
if cargo run -q -p rustgram-autofix -- --root "$ROOT" --fix; then
  OK "AutoFix: критичных находок нет"
else
  # Код 1 = есть вопросы, требующие человека (например, api_id) — не валит сборку.
  echo "  [ВНИМАНИЕ] AutoFix нашёл пункты, требующие внимания (см. logs/autofix-report.md)"
fi

if [ "$CLEAN" -eq 1 ]; then
  SECTION "Очистка кеша"
  cargo clean
fi

# --- 4. Форматирование --------------------------------------------------------
SECTION "Форматирование"
if cargo fmt --check >/dev/null 2>&1; then
  mark 0 "cargo fmt --check"
else
  echo "  Форматирование отличается — применяю cargo fmt (безопасный ремонт)"
  cargo fmt
  if cargo fmt --check >/dev/null 2>&1; then mark 0 "cargo fmt применён и прошёл"; else mark 1 "cargo fmt не смог отформатировать"; fi
fi

# --- 5. Clippy ----------------------------------------------------------------
SECTION "Clippy"
if cargo clippy --workspace --all-targets --quiet -- -D warnings >/dev/null 2>&1; then
  mark 0 "clippy: 0 предупреждений (-D warnings)"
else
  mark 1 "clippy нашёл замечания — смотрите вывод выше"
  cargo clippy --workspace --all-targets -- -D warnings || true
fi

# --- 6. cargo check -------------------------------------------------------------
SECTION "cargo check"
if cargo check --workspace --quiet; then mark 0 "cargo check --workspace"; else mark 1 "cargo check"; fi

# --- 7. Тесты -------------------------------------------------------------------
if [ "$TESTS" -eq 1 ] && [ "$FAST" -eq 0 ]; then
  SECTION "Тесты (cargo test --workspace)"
  if cargo test --workspace --quiet; then mark 0 "все тесты прошли"; else mark 1 "тесты упали"; fi
else
  SECTION "Тесты пропущены ($( [ $FAST -eq 1 ] && echo --fast || echo --no-tests ))"
fi

# --- 8. Сборка --------------------------------------------------------------------
SECTION "Сборка"
if [ "$FAST" -eq 1 ]; then
  if cargo build --workspace --release --quiet; then mark 0 "release (fast)"; else mark 1 "release (fast)"; fi
else
  if cargo build --workspace --quiet; then mark 0 "debug"; else mark 1 "debug"; fi
  if cargo build --workspace --release --quiet; then mark 0 "release"; else mark 1 "release"; fi
fi

# --- 9. Валидация артефактов -------------------------------------------------------
SECTION "Артефакты"
for binary in tg-ws-proxy rustgram-autofix; do
  if [ -x "target/release/$binary" ]; then
    OK "target/release/$binary ($(du -h "target/release/$binary" | cut -f1))"
  else
    FAIL "target/release/$binary отсутствует"
  fi
done
[ -d target/release ] && [ -n "$(find target/release -maxdepth 1 -name 'librustgram_core.a' -o -maxdepth 1 -name 'librustgram_core.so' 2>/dev/null)" ] \
  && OK "librustgram_core собран" || echo "  [инфо] librustgram_core как артефакт release не требуется на этом шаге"
if [ -s ios/Rustgram/Generated/RustgramCore.swift ]; then OK "UniFFI-биндинги на месте"; else FAIL "биндинги отсутствуют (запустите --fix autofix)"; fi

# --- 10. Кросс-сборка iOS (опция) ---------------------------------------------------
if [ "$IOS" -eq 1 ]; then
  SECTION "Кросс-сборка iOS (kxbuild)"
  KXBUILD_HOME="${KXBUILD_HOME:-$HOME/kxbuild}"
  if command -v kxbuild >/dev/null && [ -d "$KXBUILD_HOME/Developer/Platforms/iPhoneOS.platform" ]; then
    if bash scripts/build-ios-linux.sh; then mark 0 "iOS-сборка"; else mark 1 "iOS-сборка"; fi
  else
    echo "  [НЕДОСТУПНО] Для кросс-сборки iOS нужны kxbuild и iOS SDK:"
    echo "    curl -fsSL https://www.kxbuild.net/install.sh | bash"
    echo "    скачайте iPhoneOS.platform.zip + toolchain.zip в ~/Downloads и один раз выполните kxbuild doctor"
    echo "  Все остальные шаги этого прогона выполнены."
  fi
fi

# --- 11. Отчёт -----------------------------------------------------------------------
SECTION "Итог"
{
  echo "# build-linux.sh — отчёт"
  echo
  echo "- Дата: $(date '+%Y-%m-%d %H:%M:%S')"
  echo "- ОС/архитектура: $OS / $ARCH"
  echo "- rustc: $(rustc --version | head -1)"
  echo "- Шагов успешно: $STEPS_OK · с ошибками: $STEPS_FAIL"
  echo "- Режим: $( [ $FAST -eq 1 ] && echo fast || echo полный )$( [ $IOS -eq 1 ] && echo ' + iOS' )"
  echo
  if [ "$FAILED" -eq 1 ]; then
    echo "**Результат: ЕСТЬ ОШИБКИ** — полный вывод в logs/build-linux.sh.log"
  else
    echo "**Результат: УСПЕХ** — все шаги прошли"
  fi
} > "$REPORT"
cat "$REPORT"

[ "$FAILED" -eq 0 ] || exit 1
