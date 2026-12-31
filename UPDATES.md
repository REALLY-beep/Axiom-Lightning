# Выпуск обновлений Axiom Lightning для Windows x64

Браузер ищет [последний публичный релиз GitHub](https://docs.github.com/en/rest/releases/releases#get-the-latest-release) в `REALLY-beep/Axiom-Lightning`. Канал зафиксирован в src/updates.rs. Черновики и предварительные выпуски не подходят. Тег должен иметь вид `v0.1.3` или `0.1.3`. Версия из трёх целых чисел должна быть строго больше установленной.

## Ключ издателя

Начиная с выпуска 0.1.2 ключ хранится локально в `%LOCALAPPDATA%\AxiomLightning\Publisher\update-p256.dpapi`. Это файл Windows DPAPI текущего пользователя. Не добавляйте его в репозиторий, архив, профиль браузера или вложения. Используйте ту же учётную запись Windows на этом компьютере. Защищайте и резервируйте её данные с учётом [правил восстановления DPAPI](https://learn.microsoft.com/en-us/windows/win32/api/dpapi/nf-dpapi-cryptprotectdata). Новый ключ не подойдёт для уже выпущенных сборок. Только для независимого канала первая инициализация выполняется однократно через `./sign-release.ps1 -Initialize`.

## Следующий релиз

В каталоге с Cargo.toml обновите версию приложения в Cargo.toml, соответствующую запись в Cargo.lock и номер выпуска в package.ps1, installer/build.ps1 и сценариях qa/installer*.ps1 и qa/upgrade*.ps1. Задайте новый ProductCode MSI, сохранив UpgradeCode. Для сборки нужен доступ к зависимостям в кэше Cargo. В PowerShell 7.2+ выполните команды ниже. Выберите новую, пустую папку назначения для каждого выпуска.

```powershell
$ErrorActionPreference = 'Stop'
$env:LIGHTNING_UPDATE_PUBLIC_KEY = ./sign-release.ps1 -PublicKey
$root = (Get-Item .).FullName
if (!$env:CARGO_HOME) { $env:CARGO_HOME = Join-Path $HOME ".cargo" }
$env:CARGO_ENCODED_RUSTFLAGS = @("-C","target-feature=+crt-static","--remap-path-prefix=$HOME=/home/build","--remap-path-prefix=$env:CARGO_HOME=/cargo","--remap-path-prefix=$root=/build") -join [char]31
cargo test --locked --release --features adblock
if ($LASTEXITCODE) { throw 'Tests failed' }
cargo build --release --locked --features adblock
if ($LASTEXITCODE) { throw 'Build failed' }
New-Item -ItemType Directory -Force -Path ./target/release/plugins
Copy-Item ./plugins/lightning-adblock.json ./target/release/plugins -Force
$version = (Get-Item ./target/release/axiom-lightning.exe).VersionInfo.ProductVersion
$out = Join-Path $PWD "dist/$version"
./package.ps1 -Destination $out
./installer/build.ps1 -Destination $out
./qa/installer.ps1 -Destination $out
./sign-release.ps1 -Exe "$out/axiom-lightning.exe" -Version $version
./sign-release.ps1 -Msi "$out/Axiom-Lightning-Setup-$version-x64.msi" -Version $version
./installer/assets.ps1 -Destination $out
```

## Публикация

После проверок приложите к стабильному релизу все файлы из SHA256SUMS.txt и сам список. Для обновления обязательны четыре файла. Для переносных и старых сборок это `axiom-lightning.exe` и `axiom-lightning.exe.sig`. Для Windows Installer с версии 0.2.2 — `Axiom-Lightning-Setup-<версия>-x64.msi` и его подпись с суффиксом `.msi.sig`. Замените <версия> на номер без v. Сверьте хеши загруженных файлов до публикации. Сценарии сборки ничего не публикуют. Браузер не исполняет команды из описания релиза и не распаковывает ZIP.

Подпись ECDSA P-256 создаётся для SHA-256 от префикса `Axiom Lightning/windows-x64/update-v1` для EXE либо `Axiom Lightning/windows-x64/msi-v1` для MSI, нулевого байта, номера версии без v, нулевого байта и байтов пакета. Подпись состоит из 64 байт IEEE P1363. Приложение проверяет её через Windows CNG. Сертификата Authenticode у приложения нет.

## Установка

При включённой проверке браузер раз в сутки ищет новую версию и загружает подходящий пакет в фоне. До подтверждения перезапуска работа продолжается в текущей версии. Файл `pending-update.bin` в профиле позволяет повторно использовать загруженный пакет после выхода, его подпись проверяется заново. В приватном режиме механизм отключён.

После подтверждения отдельный процесс получает пакет по закрытому каналу, повторяет проверку подписи и ждёт завершения основного процесса. Остальные профили из той же папки нужно закрыть самостоятельно. Для зарегистрированной установки MSI сохраняется путь установки. Переносной браузер сохраняет EXE с суффиксом `.previous-<версия>.exe` и пытается вернуть его, если Windows не удаётся запустить новую программу. Сбой после успешного старта процесса автоматического отката не вызывает.

Клиент 0.2.1 получает подписанный EXE через встроенную кнопку «Скачать». После перехода на 0.2.2 программа синхронизирует официальные правила AdBlock и файлы SDK. Номер в списке установленных программ Windows может отставать до следующего обновления через MSI. При ошибке записи проверьте права на каталог приложения.
