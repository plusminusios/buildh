# 📱 Инструкция по сборке и деплою Rustgram iOS

## 🎯 Цель
Подготовить IPA файл для установки на устройство iPhone

## 🔧 Требования

- macOS 12+ с установленным Xcode
- Ruby 3.2+
- Apple Developer Account (для подписи)

## 📦 Подготовка

### 1. Сборка Rust-ядра

```bash
cd /home/Plus_Minus/Projects/rustgram-ios
cargo build --release -p rustgram-core
```

### 2. Проверка результата

```bash
ls -lh target/release/librustgram_core.a
# Должно быть ~26MB
```

### 3. Копирование библиотеки

```bash
cp target/release/librustgram_core.a ios/Rustgram/Libraries/
```

## 🏗️ Сборка IPA

### Вариант А: Ручная сборка через Xcode

1. Открыть проект:
   ```bash
   open ios/Rustgram.xcodeproj
   ```

2. В Xcode:
   - Select scheme: `Rustgram`
   - Select destination: iPhone Simulator или Device
   - Build → Archive

3. В Product menu → Archive
4. Finder → Open " Organizer " → Click "Distribute App"

### Вариант Б: Через fastlane

```bash
cd ios
bundle install
fastlane build_ipa
cd ..
```

### Вариант В: Через скрипт

```bash
./scripts/build-ios.sh
```

## 📤 Публикация

### В App Store:
1. Apple Developer Account
2. Create App in App Store Connect
3. Upload .ipa через Xcode
4. Submit для review

### Для тестирования (TestFlight):
1. Add to App Store Connect
2. Upload build
3. Enable "Internal Testing"
4. Invite testers
5. Share link

### Для sideload (TestFlight без review):
1. Create Enterprise Account
2. Upload .ipa
3. Share с employees

## 🔐 Подпись приложения

Для подписи IPA нужен:
- Apple Developer Account ($99/год)
- Профиль подписи в Xcode
- Provisioning Profile

### Настройка подписи в Xcode:

1. Project Settings → Signing & Capabilities
2. Select team
3. Automatic signing

### Без подписи (для разработки):

```bash
xcodebuild \
  -scheme Rustgram \
  -configuration Release \
  -archivePath build/Rustgram.xcarchive \
  CODE_SIGNING_ALLOWED="NO" \
  CODE_SIGNING_REQUIRED="NO"
```

## 📱 Установка IPA

### Через TestFlight:
1. Upload IPA в App Store Connect
2. Invite testers
3. Install через TestFlight app

### Через AltStore (sideload):
1. Download AltServer
2. Upload IPA
3. Install на устройство

### Через iTunes/Finder:
1. Connect iPhone
2. Drag & drop IPA
3. Install

## 🚀 Автоматическая сборка через GitHub Actions

1. Push код на GitHub
2. Настроить GitHub Actions workflow
3. GitHub автоматически собирает IPA
4. Download из artifacts

### Настройка GitHub Actions:

1. Подключить GitHub аккаунт
2. Создать репозиторий
3. Push проекта
4. Настроить `.github/workflows/build-ipa.yml`

## 📋 Проверка перед сборкой

```bash
# Проверка Rust-ядра
cargo check -p rustgram-core

# Проверка Swift-кода
cd ios
xcodebuild -scheme Rustgram clean

# Сборка
xcodebuild \
  -scheme Rustgram \
  -configuration Release \
  -archivePath build/Rustgram.xcarchive \
  archive
```

## 🐛 Решение проблем

### "librustgram_core.a не найден":
```bash
cargo build --release -p rustgram-core
cp target/release/librustgram_core.a ios/Rustgram/Libraries/
```

### "Signing is required":
```bash
xcodebuild \
  ... \
  CODE_SIGNING_ALLOWED="NO" \
  CODE_SIGNING_REQUIRED="NO"
```

### "Library not found":
Проверить путь к библиотеке в Xcode:
1. Project Settings → Build Phases
2. Link Binary With Libraries
3. Add `librustgram_core.a`

## 📞 Поддержка

Если возникли проблемы:
1. Проверить требования
2. Проверить наличие библиотеки
3. Проверить настройки подписи
4. Посмотреть логи сборки

## ✅ Чеклист перед релизом

- [ ] Rust-ядро собрано
- [ ] Библиотека скопирована
- [ ] API_ID и API_HASH настроены
- [ ] Подпись приложения настроена
- [ ] Сборка прошла успешно
- [ ] IPA создан
- [ ] Тестирование на устройстве

## 🎉 Готово!

Приложение готово к установке на iPhone!
