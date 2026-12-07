require 'fastlane_lane'

# Lane для сборки IPA
lane :build_ipa do
  puts "🔨 Начало сборки IPA для Rustgram..."
  
  # Проверка наличия Xcode
  unless `xcodebuild -version`.success?
    raise "❌ Xcode не найден. Пожалуйста, установите Xcode на macOS."
  end
  
  # Проверка наличия библиотеки
  lib_path = File.join(File.dirname(__FILE__), '..', '..', 'Rustgram', 'Libraries', 'librustgram_core.a')
  unless File.exist?(lib_path)
    raise "❌ Файл librustgram_core.a не найден в: #{lib_path}"
  end
  
  # Проверка наличия Xcode проекта
  project_path = File.join(File.dirname(__FILE__), '..', '..', 'Rustgram.xcodeproj')
  unless File.directory?(project_path)
    raise "❌ Xcode проект не найден в: #{project_path}"
  end
  
  puts "✅ Проверки пройдены"
  puts "📦 Библиотека: #{lib_path}"
  puts "📦 Проект: #{project_path}"
  puts ""
  
  # Сборка через xcodebuild
  puts "🔨 Сборка проекта..."
  xcodebuild \
    -scheme Rustgram \
    -workspace Rustgram.xcworkspace \
    -configuration Release \
    -archivePath "build/ipa/Rustgram.xcarchive" \
    CODE_SIGN_IDENTITY="" \
    CODE_SIGNING_REQUIRED="NO" \
    CODE_SIGNING_ALLOWED="NO" \
    archive
  
  puts "✅ Сборка завершена!"
  puts "📦 Архив создан: build/ipa/Rustgram.xcarchive"
  
  # Создание IPA из архива (опционально)
  # Для создания IPA нужен дистрибутивный профиль подписи
  # Это требует Apple Developer Account
  
  puts ""
  puts "💡 Для создания IPA из архива:"
  puts "   fastlane create_distributable"
  puts ""
  puts "💡 Чтобы создать IPA из xcarchive:"
  puts "   1. Запустите: fastlane create_distributable"
  puts "   2. Это создаст IPA файл в build/ipa/"
end

# Lane для создания IPA из архива
lane :create_distributable do
  puts "🔨 Создание IPA из xcarchive..."
  
  archive_path = File.join(File.dirname(__FILE__), '..', '..', 'Rustgram', 'build', 'ipa', 'Rustgram.xcarchive')
  
  unless File.exist?(archive_path)
    raise "❌ Архив не найден: #{archive_path}"
  end
  
  puts "📦 Архив: #{archive_path}"
  puts ""
  
  # Создание IPA через xcodebuild
  xcodebuild \
    -archivePath archive_path \
    -exportPath "build/ipa" \
    -exportOptionsPlist "build/export.plist" \
    export
  
  puts "✅ IPA создан!"
  puts "📦 IPA находится в: build/ipa/*.ipa"
end
