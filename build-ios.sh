#!/usr/bin/env bash
# build-ios.sh — ЕДИНСТВЕННЫЙ вход сборки НА IPHONE (RootHide).
#
# Запускается прямо на устройстве: детект устройства/архитектуры/iOS/RootHide,
# проверка инструментов, RAM/диска, авто-выбор параллелизма, OOM-защита,
# AutoFix, cargo check/test/build всего, что реально возможно в этой среде,
# валидация артефактов и отчёт в logs/build-ios-report.md.
#
# Использование (в терминале на iPhone, например NewTerm 2 / ssh):
#   ./build-ios.sh                 # полный доступный цикл
#   ./build-ios.sh --profile check # только cargo check
#   ./build-ios.sh --profile test  # check + тесты (осторожно на 4 ГБ)
#   ./build-ios.sh --profile release
#   ./build-ios.sh --jobs 1        # принудительный параллелизм
#
# Честно о пределах: если на устройстве нет Rust-тулчейна — скрипт выполнит
# все проверки окружения и точно скажет, чего не хватает. Если тулчейн есть,
# сборка идёт нативно (хост устройства = aarch64-apple-ios).
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
cd "$ROOT"
LOG_DIR="$ROOT/logs"
mkdir -p "$LOG_DIR"
REPORT="$LOG_DIR/build-ios-report.md"
exec > >(tee -a "$LOG_DIR/build-ios.sh.log") 2>&1

PROFILE="debug"; JOBS=""
while [ $# -gt 0 ]; do
  case "$1" in
    --profile) PROFILE="$2"; shift 2 ;;
    --jobs) JOBS="$2"; shift 2 ;;
    *) echo "Неизвестный аргумент: $1"; echo "Использование: ./build-ios.sh [--profile debug|release|check|test] [--jobs N]"; exit 2 ;;
  esac
done

SECTION() { echo; echo "## $1"; }
OK() { echo "  [OK] $1"; }
WARN() { echo "  [ВНИМАНИЕ] $1"; NOTES+=("$1"); }
FAIL() { echo "  [FAIL] $1"; FAILED=1; }
NOTES=(); FAILED=0

echo "=== $(date '+%Y-%m-%d %H:%M:%S') build-ios.sh на устройстве (Rustgram 1.3.0-b1) ==="

# --- 1. Детект устройства ------------------------------------------------------
SECTION "Устройство"
ARCH="$(uname -m)"
KERNEL="$(uname -r)"
echo "  Архитектура: $ARCH · Ядро: $KERNEL"
ON_IPHONE=0
if [ -d /var/mobile ] || [ -d /var/containers/Bundle/Application ]; then
  ON_IPHONE=1; OK "запущено на iPhone"
else
  WARN "похоже, это не iPhone; скрипт рассчитан на on-device запуск"
fi
IOS_VERSION="неизвестна"
if [ -x /usr/bin/plutil ]; then
  IOS_VERSION="$(plutil -extract ProductVersion raw /System/Library/CoreServices/SystemVersion.plist 2>/dev/null || echo неизвестна)"
elif [ -f /System/Library/CoreServices/SystemVersion.plist ]; then
  IOS_VERSION="$(grep -A1 ProductVersion /System/Library/CoreServices/SystemVersion.plist | tail -1 | sed 's/[^0-9.]//g')"
fi
echo "  iOS: $IOS_VERSION · arm64: $([ "$ARCH" = "arm64" ] && echo да || echo нет)"
[ "$ARCH" = "arm64" ] && OK "arm64" || WARN "неожиданная архитектура $ARCH (arm64e-устройство работает в arm64-режиме; отдельной arm64e-сборки нет)"
# arm64e: честно фиксируем статус — компиляция под arm64e не настроена.
echo "  arm64e: UNSUPPORTED (сборка не настроена и не проверялась)"

# --- 2. RootHide ------------------------------------------------------------------
SECTION "RootHide"
ROOTHIDE=0
if [ -e /var/jb ]; then
  ROOTHIDE=1
  echo "  /var/jb: есть (bootstrap смонтирован)"
  ls /var/jb/usr/bin >/dev/null 2>&1 && OK "bootstrap-биндиры доступны (/var/jb/usr/bin)" || WARN "/var/jb есть, но /var/jb/usr/bin не читается"
  [ -e /var/jb/usr/bin/apt ] || [ -e /var/jb/usr/bin/apt-get ] && OK "пакетный менеджер bootstrap найден" || echo "  [инфо] apt не найден — пакеты могли ставиться иначе"
else
  WARN "RootHide не обнаружен (/var/jb отсутствует); скрипт продолжит, но среда не bootstrap-среда"
fi
if [ "$ROOTHIDE" -eq 1 ]; then
  export PATH="/var/jb/usr/bin:/var/jb/usr/sbin:$PATH"
fi

# --- 3. Инструменты ------------------------------------------------------------------
SECTION "Инструменты"
for tool in cc clang ld; do
  if command -v "$tool" >/dev/null; then OK "$tool: $(command -v $tool)"; else WARN "$tool не найден (для линковки бинарников нужен; для cargo check — нет)"; fi
done
if [ -f "$HOME/.cargo/env" ]; then . "$HOME/.cargo/env"; fi
export PATH="$HOME/.cargo/bin:$PATH"
RUST_AVAILABLE=1
if command -v cargo >/dev/null && command -v rustc >/dev/null; then
  OK "rustc: $(rustc --version | head -1)"
else
  RUST_AVAILABLE=0
  WARN "Rust-тулчейн на устройстве не найден"
  echo "  Установка (через bootstrap RootHide, если там есть порт rust):"
  echo "    проверьте наличие пакета: apt search rust / ldid / и т.п."
  echo "  Без тулчейна доступны только проверки окружения (см. итог)."
fi

# --- 4. RAM и диск ---------------------------------------------------------------------
SECTION "Ресурсы"
RAM_BYTES=0
if [ -x /usr/sbin/sysctl ]; then RAM_BYTES="$(sysctl -n hw.memsize 2>/dev/null || echo 0)"; fi
RAM_MB=$((RAM_BYTES / 1024 / 1024))
DISK_FREE_MB="$(df -Pk . | tail -1 | awk '{print int($4/1024)}')"
echo "  RAM: ${RAM_MB} МБ · Свободно на диске: ${DISK_FREE_MB} МБ"
if [ "$RAM_MB" -lt 2048 ]; then
  WARN "меньше 2 ГБ RAM: только --profile check"
  [ "$PROFILE" != "check" ] && PROFILE="check"
elif [ "$RAM_MB" -lt 4096 ]; then
  WARN "меньше 4 ГБ RAM: параллелизм = 1, инкрементальная сборка, без debug-инфо"
  JOBS="${JOBS:-1}"
  export CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_DEV_SPLIT_DEBUGINFO=none
fi
if [ "$DISK_FREE_MB" -lt 1500 ]; then
  WARN "меньше 1.5 ГБ на диске: cargo может не хватить места под target/"
fi

# --- 5. Параллелизм и OOM-защита ------------------------------------------------------
SECTION "Режим сборки"
NPROC=1
command -v sysctl >/dev/null && NPROC="$(sysctl -n hw.ncpu 2>/dev/null || echo 1)"
if [ -z "$JOBS" ]; then
  if [ "$RAM_MB" -ge 8192 ]; then JOBS=2; elif [ "$RAM_MB" -ge 4096 ]; then JOBS=2; else JOBS=1; fi
  [ "$NPROC" -le 2 ] && JOBS=1
fi
export CARGO_BUILD_JOBS="$JOBS"
echo "  Профиль: $PROFILE · jobs: $JOBS · CPU: $NPROC · RAM: ${RAM_MB} МБ"
# Мягкий предохранитель: сборка умирает от OOM-killer iOS? Прерываем с подсказкой.
trap 'echo; echo "!! Сборка прервана (код $?). Если это был OOM (код 137): ./build-ios.sh --jobs 1 --profile check"; exit 130' INT TERM
OK "режим выбран автоматически"

# --- 6. AutoFix ----------------------------------------------------------------------------
SECTION "AutoFix"
if [ "$RUST_AVAILABLE" -eq 1 ]; then
  if cargo run -q -p rustgram-autofix -- --root "$ROOT" --fix; then
    OK "AutoFix: критичных находок нет"
  else
    WARN "AutoFix: есть пункты для человека (logs/autofix-report.md)"
  fi
else
  echo "  [пропуск] нет cargo — AutoFix недоступен на этом устройстве"
fi

# --- 7. Cargo check -------------------------------------------------------------------------
SECTION "cargo check"
if [ "$RUST_AVAILABLE" -eq 1 ]; then
  if cargo check --workspace --jobs "$JOBS"; then OK "cargo check --workspace"; else FAIL "cargo check (см. лог выше)"; fi
else
  echo "  [пропуск] без Rust-тулчейна проверка кода невозможна"
fi

# --- 8. Тесты ----------------------------------------------------------------------------------
if { [ "$PROFILE" = "test" ] || [ "$PROFILE" = "debug" ]; } && [ "$RUST_AVAILABLE" -eq 1 ]; then
  if [ "$RAM_MB" -ge 3500 ]; then
    SECTION "Тесты"
    if cargo test --workspace --jobs "$JOBS" -- --test-threads "$JOBS"; then
      OK "тесты прошли"
    else
      WARN "тесты упали — детали выше; повторите с --profile check и пришлите logs/build-ios.sh.log"
    fi
  else
    WARN "тесты пропущены: мало RAM (${RAM_MB} МБ < 3500)"
  fi
fi

# --- 9. Сборка -----------------------------------------------------------------------------------
if [ "$RUST_AVAILABLE" -eq 1 ] && [ "$PROFILE" != "check" ] && [ "$PROFILE" != "test" ]; then
  SECTION "Сборка ($PROFILE)"
  case "$PROFILE" in
    release)
      if cargo build --workspace --release --jobs "$JOBS"; then OK "release-сборка"; else FAIL "release-сборка"; fi ;;
    *)
      if cargo build --workspace --jobs "$JOBS"; then OK "debug-сборка"; else FAIL "debug-сборка"; fi ;;
  esac
  # Проверка, что хост действительно apple-ios (нативная сборка на устройстве).
  HOST_TRIPLE="$(rustc -vV | awk '/^host/ {print $2}')"
  echo "  Хост rustc: $HOST_TRIPLE"
  if [ "${HOST_TRIPLE#*aarch64-apple-ios}" != "$HOST_TRIPLE" ]; then
    OK "нативная сборка для iOS-устройства"
    [ -x target/release/tg-ws-proxy ] && OK "tg-ws-proxy можно запускать прямо на устройстве"
    [ -x target/debug/tg-ws-proxy ] && OK "tg-ws-proxy (debug) можно запускать прямо на устройстве"
  else
    echo "  [инфо] тулчейн не iOS-нативный ($HOST_TRIPLE): собраны хостовые артефакты."
    echo "         Для встраивания в приложение используйте build-linux.sh --ios или macOS-путь."
  fi
fi

# --- 10. Отчёт -------------------------------------------------------------------------------------
SECTION "Итог"
{
  echo "# build-ios.sh (на устройстве) — отчёт"
  echo
  echo "- Дата: $(date '+%Y-%m-%d %H:%M:%S')"
  echo "- Устройство: $ARCH · iOS $IOS_VERSION · ядро $KERNEL"
  echo "- RootHide: $( [ $ROOTHIDE -eq 1 ] && echo обнаружен || echo не обнаружен )"
  echo "- RAM: ${RAM_MB} МБ · диск свободно: ${DISK_FREE_MB} МБ · jobs: ${JOBS:-n/a}"
  echo "- Профиль: $PROFILE · Rust: $( [ $RUST_AVAILABLE -eq 1 ] && echo доступен || echo отсутствует )"
  echo
  if [ ${#NOTES[@]} -gt 0 ]; then
    echo "## Замечания"
    for note in "${NOTES[@]}"; do echo "- $note"; done
    echo
  fi
  if [ "$FAILED" -eq 1 ]; then
    echo "**Результат: ЕСТЬ ОШИБКИ** — полный вывод в logs/build-ios.sh.log"
  elif [ "$RUST_AVAILABLE" -eq 0 ]; then
    echo "**Результат: окружение проверено; сборка невозможна без Rust-тулчейна**"
  else
    echo "**Результат: доступный цикл выполнен**"
  fi
} > "$REPORT"
cat "$REPORT"
[ "$FAILED" -eq 0 ] || exit 1
