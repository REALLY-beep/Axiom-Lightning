# Проверка Lightning

[Матрица, ограничения и команды для запуска](../QA.md). Скрипты Windows UI Automation создают собственные профили. Запускайте по одному в PowerShell 7.4+, пока рабочий стол доступен. Скриншоты и JSON записываются в отдельные папки внутри qa и исключены из Git.

Чтобы проверить пример из [руководства для агента](../sdk/PLUGIN_AGENT_GUIDE.md), запустите из корня проекта после сборки браузера следующую команду.

~~~powershell
pwsh -NoProfile -STA -File ./qa/plugin-sdk.ps1 -Example rhythm -Run sdk-rhythm
~~~

Сценарий выбирает JSON в штатном диалоге, проверяет отмену и выдачу разрешений, команды в двух окнах и сохранение состояния. Откройте badge-1.png и badge-2.png в каталоге результата, чтобы сверить визуальную метку.

## Проверки 0.2.2

~~~powershell
pwsh -NoProfile -STA -File ./qa/profiles-ui.ps1 -Run profiles
pwsh -NoProfile -STA -File ./qa/security-ui.ps1 -Run full -Width 1250
pwsh -NoProfile -STA -File ./qa/security-ui.ps1 -Run compact -Width 680
pwsh -NoProfile -STA -File ./qa/favicon.ps1
pwsh -NoProfile -STA -File ./qa/agent-modes.ps1 -Run permissions
pwsh -NoProfile -STA -File ./qa/smoke.ps1 -Run blocking -AdBlockOnly
pwsh -NoProfile -STA -File ./qa/public-pages.ps1 -Run sites
pwsh -NoProfile -STA -File ./qa/video.ps1 -Run video-off -Seconds 24
pwsh -NoProfile -STA -File ./qa/video.ps1 -Run video-on -Seconds 24 -Enabled
~~~

Последние три сценария обращаются к внешним страницам. Проверка режимов тоже требует сети. Отчёт video.ps1 содержит наблюдения, его успешный выход не доказывает блокировку рекламы. Проверьте один и тот же идентификатор ролика, ход времени воспроизведения, предупреждения и появление рекламного блока в контрольном профиле. [Порядок замеров](../bench/README.md).

## Папка установки

В отдельном процессе откройте диалог из собранного MSI. Установка программы и регистрация в Windows при этом не выполняются. Оба сценария вызывают штатное действие `AppSearch` до проверки диалога или распаковки. Для поиска предыдущей папки через реестр нужна пустая таблица `Signature`. Без неё Windows Installer возвращает ошибку 2228 ещё до диалога. Административное извлечение само по себе пропускает этот шаг. После проверки поиска сценарий `installer.ps1` сверяет содержимое MSI и ZIP.

~~~powershell
$dest = Join-Path $PWD 'dist/0.2.2'
pwsh -NoProfile -STA -File ./qa/installer-ui.ps1 -Destination $dest
pwsh -NoProfile -STA -File ./qa/installer.ps1 -Destination $dest
~~~

## Проверка обновления

Запускайте из корня проекта по очереди после сборки release EXE. Для тестового перехода используется отдельная копия исходников, временный ключ и чистый профиль. Вариант с MSI регистрирует тестовые продукты Windows Installer с отдельными идентификаторами, проверяет обновление и удаляет тестовую установку.

~~~powershell
pwsh -NoProfile -STA -File ./qa/smoke.ps1 -UpgradeFixture -Run update-portable
pwsh -NoProfile -STA -File ./qa/smoke.ps1 -UpgradeFixture -MsiFixture -Run update-msi
pwsh -NoProfile -STA -File ./qa/smoke.ps1 -UpdatesOnly -Run update-settings
~~~

Пока 0.2.2 является последним стабильным релизом, переход через публичный GitHub можно проверить с подлинным файлом dist/0.2.1/axiom-lightning.exe. Сценарий работает с копией в тестовом каталоге.

~~~powershell
pwsh -NoProfile -STA -File ./qa/smoke.ps1 -UpgradeFixture -PreviousRelease -Run update-public
~~~
