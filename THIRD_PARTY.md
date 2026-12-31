# Источники

Названия и знаки DuckDuckGo, Google, Яндекса и Bing используются для выбора соответствующей поисковой системы. Права на товарные знаки принадлежат их владельцам.

Lightning Core основан на локальной ветке Axiom Personal 0.8.5, исходный проект [mylifeitsbest/axiom](https://github.com/mylifeitsbest/axiom). Авторство и условия MIT сохранены в [LICENSE](LICENSE). Из исходной реализации использованы подход к размещению WebView2 и обработке окон, правила изоляции локальной сети и логика работы браузера. Минимальная конфигурация собирается без опциональных подсистем. В поставку 0.3.0-beta.1 (Beta) включён собственный [AdBlock](ADBLOCK.md), без кода и списков сторонних блокировщиков.

Список зависимостей для Windows с версиями и лицензиями собирается по Cargo.lock. Команда из корня пакета даёт граф для x64.

```powershell
cargo tree --locked --target x86_64-pc-windows-msvc --edges normal,build --format "{p} {l}"
```

Для [webview2-com, webview2-com-macros и webview2-com-sys](https://github.com/wravery/webview2-rs/blob/main/LICENSE) действует лицензия MIT, Copyright (c) 2021 Bill Avery. Microsoft Edge WebView2 Evergreen Runtime устанавливается отдельно, в архив не включён. [Распространение WebView2 Runtime](https://learn.microsoft.com/en-us/microsoft-edge/webview2/concepts/distribution).
