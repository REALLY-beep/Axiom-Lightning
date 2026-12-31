# Источники

Названия и знаки DuckDuckGo, Google, Яндекса и Bing используются для выбора соответствующей поисковой системы. Права на товарные знаки принадлежат их владельцам.

Lightning Core основан на локальной ветке Axiom Personal 0.8.5, исходный проект [mylifeitsbest/axiom](https://github.com/mylifeitsbest/axiom). Авторство и условия MIT сохранены в [LICENSE](LICENSE). Из исходной реализации использованы подход к размещению WebView2 и обработке окон, правила изоляции локальной сети и логика работы браузера. Минимальная конфигурация собирается без опциональных подсистем. В поставку 0.3.0-beta.1 (Beta) включён собственный [AdBlock](ADBLOCK.md), без кода и списков сторонних блокировщиков.

Список зависимостей для Windows с версиями и лицензиями собирается по Cargo.lock. Команда из корня пакета даёт граф для x64.

```powershell
cargo tree --locked --target x86_64-pc-windows-msvc --edges normal,build --format "{p} {l}"
```

Для [webview2-com, webview2-com-macros и webview2-com-sys](https://github.com/wravery/webview2-rs/blob/main/LICENSE) действует лицензия MIT, Copyright (c) 2021 Bill Avery. Microsoft Edge WebView2 Evergreen Runtime устанавливается отдельно, в архив не включён. [Распространение WebView2 Runtime](https://learn.microsoft.com/en-us/microsoft-edge/webview2/concepts/distribution).

## AdBlock в 0.3.0-beta.4

- Опциональный движок [adblock 0.14.0 (Brave Software)](https://crates.io/crates/adblock/0.14.0) используется как неизменённая библиотека Cargo под MPL-2.0. Минимальная сборка с `--no-default-features` не включает этот движок. Действующий лицензированный исходник: https://crates.io/api/v1/crates/adblock/0.14.0/download ; текст лицензии: https://www.mozilla.org/MPL/2.0/ . Код браузера остаётся MIT, сторонние библиотеки сохраняют собственные лицензии.
- В release-поставке `licenses/DEPENDENCIES.txt` перечисляет полную сборку с AdBlock, `licenses/CORE-DEPENDENCIES.txt` — минимальный Core. `licenses/MPL-SOURCES.txt` содержит ссылки на **точные версии исходных архивов** всех MPL-компонентов, включая транзитивные зависимости, и их контрольные суммы из Cargo.lock. Тексты лицензий каждого компонента находятся в том же каталоге, а архив Notices повторяет их. Для трёх архивов реестра без отдельного LICENSE сохранены конкретные тексты и источники: `installer/notices/SOURCES.md` в исходниках, `licenses/CRATE-NOTICE-SOURCES.md` в поставке.
- Данные [EasyList и EasyPrivacy](https://easylist.to/) лицензируются также по CC BY-SA 3.0; Lightning выбирает этот вариант для отдельной адаптированной выборки. Авторы EasyList сохраняют авторство. Подготовленные файлы `resources/adblock/easylist-lightning.txt` и `easyprivacy-lightning.txt` не становятся MIT-кодом браузера и не встраиваются в EXE. Они не содержат исполняемых сценариев: это отдельные данные правил. [Условия источника](https://easylist.to/pages/licence.html), [лицензия](https://creativecommons.org/licenses/by-sa/3.0/).
- Атрибуция, список изменений, фиксированные версии/коммиты и SHA-256 оригиналов/производных находятся в `resources/adblock/NOTICE.md` и `sources.json`; полный текст лицензии — в `resources/adblock/CC-BY-SA-3.0.html`. Этими же данными комплектуются Portable ZIP, MSI, LPKG и архив исходников. Юридические документы также входят в Notices. Исходная выборка воспроизводится `qa/build-safe-adblock-lists.cjs` по инструкции `qa/adblock-data.md` без изменения upstream-байтов. Обновление списков происходит вместе с подписанным комплектом браузера, не с произвольного сайта.
