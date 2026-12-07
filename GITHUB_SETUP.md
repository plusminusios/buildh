# 🚀 Настройка GitHub для Rustgram iOS

## 📋 Что нужно сделать

### 1. Создать репозиторий на GitHub

1. Зайдите на https://github.com
2. Создайте новый репозиторий (например: `rustgram-ios`)
3. Выберите "This is not a fork"

### 2. Инициализировать Git репозиторий

```bash
cd /home/Plus_Minus/Projects/rustgram-ios
git init
git add .
git commit -m "Initial commit: Rustgram iOS project"
```

### 3. Подключить удалённый репозиторий

```bash
# Замените USERNAME и REPO_NAME на свои значения
git remote add origin https://github.com/USERNAME/REPO_NAME.git
git branch -M main
git push -u origin main
```

### 4. Настроить GitHub Actions

После пуша на GitHub:

1. Workflow `.github/workflows/build-ipa.yml` будет автоматически запущен
2. IPA файл будет собран и загружен как артефакт
3. Вы сможете скачать IPA в разделе "Actions" → "Artifacts"

## 🔐 Настройка подписи приложения

### Apple Developer Account

Для подписи приложения нужен Apple Developer Account:

1. Зарегистрируйтесь: https://developer.apple.com/account/
2. Оплатите $99/год
3. Создайте App в App Store Connect

### Создание Provisioning Profile

1. Зайдите в Apple Developer Console
2. Certificates, Identifiers & Profiles → Profiles
3. Создать новый provisioning profile:
   - App ID: `com.yourname.rustgram`
   - Type: Development
   - Add App to your development team

### Настройка в Xcode

1. Откройте проект в Xcode
2. Project Settings → Signing & Capabilities
3. Выберите ваш Team
4. Automatic signing включена

## 📦 Сборка IPA

### Ручная сборка:

```bash
cd /home/Plus_Minus/Projects/rustgram-ios
cargo build --release -p rustgram-core
cp target/release/librustgram_core.a ios/Rustgram/Libraries/

cd ios
xcodebuild \
  -scheme Rustgram \
  -workspace Rustgram.xcworkspace \
  -configuration Release \
  -archivePath "build/ipa/Rustgram.xcarchive" \
  CODE_SIGNING_ALLOWED="NO" \
  CODE_SIGNING_REQUIRED="NO" \
  archive
```

### Автоматическая сборка через GitHub Actions:

1. Push изменений на GitHub
2. GitHub автоматически запускает workflow
3. Скачать IPA из Actions → Artifacts

## 🎯 Проверка сборки

```bash
# Проверка Rust ядра
cargo check -p rustgram-core

# Проверка сборки
cd ios
xcodebuild -scheme Rustgram clean build

# Проверка библиотеки
ls -lh ios/Rustgram/Libraries/librustgram_core.a
```

## 📝 Следующие шаги

1. ✅ Создать GitHub репозиторий
2. ✅ Инициализировать Git
3. ✅ Настроить workflow
4. ⏳ Настроить Apple Developer Account
5. ⏳ Настроить подписи
6. ⏳ Первая автоматическая сборка

## 🔗 Полезные ссылки

- [GitHub Actions Docs](https://docs.github.com/en/actions)
- [Apple Developer Account](https://developer.apple.com/account/)
- [App Store Connect](https://appstoreconnect.apple.com/)
- [Fastlane](https://fastlane.tools/)

## 🐛 Решение проблем

### "Signing is required"

Добавьте Apple Developer Account в настройках Xcode:

```bash
xcodebuild \
  -scheme Rustgram \
  -configuration Release \
  -archivePath build/Rustgram.xcarchive \
  CODE_SIGNING_ALLOWED="NO" \
  CODE_SIGNING_REQUIRED="NO"
```

### "Library not found"

Соберите Rust ядро:

```bash
cargo build --release -p rustgram-core
cp target/release/librustgram_core.a ios/Rustgram/Libraries/
```

### Workflow не запускается

Проверьте:

1. Путь к файлу workflow: `.github/workflows/build-ipa.yml`
2. Путь к Xcode проекту: `ios/Rustgram.xcodeproj`
3. Путь к библиотеке: `ios/Rustgram/Libraries/librustgram_core.a`

## ✅ Готово!

Теперь вы можете:

- Автоматически собирать IPA через GitHub Actions
- Скачивать IPA из артефактов
- Тестировать приложение на устройстве
