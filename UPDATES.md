# Выпуск обновлений Axiom Lightning для Windows x64

Браузер ищет [последний публичный релиз GitHub](https://docs.github.com/en/rest/releases/releases#get-the-latest-release) в `REALLY-beep/Axiom-Lightning`. Канал зафиксирован в src/updates.rs. Черновики и предварительные выпуски не подходят. Тег должен иметь вид `v0.1.3` или `0.1.3`. Версия из трёх целых чисел должна быть строго больше установленной.

## Ключ издателя

Начиная с выпуска 0.1.2 ключ хранится локально в `%LOCALAPPDATA%\AxiomLightning\Publisher\update-p256.dpapi`. Это файл Windows DPAPI текущего пользователя. Не добавляйте его в репозиторий, архив, профиль браузера или вложения. Используйте ту же учётную запись Windows на этом компьютере. Защищайте и резервируйте её данные с учётом [правил восстановления DPAPI](https://learn.microsoft.com/en-us/windows/win32/api/dpapi/nf-dpapi-cryptprotectdata). Новый ключ не подойдёт для уже выпущенных сборок. Только для независимого канала первая инициализация выполняется однократно через `./sign-release.ps1 -Initialize`.

## Следующий релиз

В каталоге с Cargo.toml обновите версию приложения в Cargo.toml, соответствующую запись в Cargo.lock и номер выпуска в package.ps1. Для сборки нужен доступ к зависимостям в кэше Cargo. В PowerShell 7.2+ выполните команды ниже. Выберите новую, пустую папку назначения для каждого выпуска.

```powershell
$ErrorActionPreference = 'Stop'
$env:LIGHTNING_UPDATE_PUBLIC_KEY = ./sign-release.ps1 -PublicKey
$root = (Get-Item .).FullName
if (!$env:CARGO_HOME) { $env:CARGO_HOME = Join-Path $HOME ".cargo" }
$env:CARGO_ENCODED_RUSTFLAGS = @("-C","target-feature=+crt-static","--remap-path-prefix=$HOME=/home/build","--remap-path-prefix=$env:CARGO_HOME=/cargo","--remap-path-prefix=$root=/build") -join [char]31
cargo test --locked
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
./installer/assets.ps1 -Destination $out
```

После проверки владелец проекта может отдельно опубликовать выпуск на GitHub. К нему нужно приложить именно два файла с фиксированными именами **axiom-lightning.exe** и **axiom-lightning.exe.sig**. ZIP для ручной установки можно приложить дополнительно. Сценарии сборки ничего не публикуют. Браузер не извлекает исполняемые файлы из ZIP и не запускает команды из метаданных релиза.

Подпись ECDSA P-256 создаётся для SHA-256 от префикса `Axiom Lightning/windows-x64/update-v1`, нулевого байта, номера версии без v, нулевого байта и байтов EXE. Подпись состоит из 64 байт IEEE P1363. Приложение проверяет её через Windows CNG. Это не подпись Authenticode. Проверка обновления, скачивание, подтверждение пользователем и установка разделены. Закрытие приложения до установки удаляет загруженный пакет из памяти.

При подтверждении резервная копия текущего EXE получает данные по закрытому каналу, повторно проверяет подпись и ждёт завершения родителя. Затем заменяет файл и запускает новое приложение с тем же профилем. Если Windows не смогла создать новый процесс, выполняется попытка возврата прежней версии. Сбой после успешного запуска процесса не вызывает автоматического отката. Резервная копия хранится рядом с EXE под именем с суффиксом `.previous-<версия>.exe`.
