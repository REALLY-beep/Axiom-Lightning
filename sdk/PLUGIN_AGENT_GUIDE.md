# Плагин для Axiom Lightning за один запрос

Передайте этот файл своему ИИ вместе с идеей. Например, «Сделай плагин с кнопкой “Фокус”. При нажатии покажи напоминание закрыть лишнее, на кнопке показывай число вкладок. Верни готовый JSON и способ проверки» или «Сделай плагин, который скрывает рекламный блок на example.org».

Для Axiom Lightning Beta на Windows x64. Публичный API плагинов — версии **0.1** и **0.2**. В этом документе есть всё для создания файла, даже без репозитория и интернета. Дополнительные команды зависят от конкретной сборки. Сначала проверь их наличие через `capabilities`.

## Задание агенту

1. Сначала сопоставь идею с возможностями ниже. Если она требует недоступного действия, объясни ограничение и предложи достижимый вариант. Не маскируй отсутствующее поведение кнопкой с сообщением об успехе.
2. Выбери версию API. **0.1** — только кнопки, уведомления и счётчик вкладок. **0.2** — то же самое плюс декларативный CSS для оформления выбранных сайтов и путей; можно сделать плагин только с CSS, без кнопок. API 0.2 появился в Lightning 0.3.0-beta.1; более старые сборки его не примут.
3. Подготовь **один файл** `<id>.json` в UTF-8 без BOM: до 16 384 байт включительно для API 0.1 или до 65 536 байт включительно для API 0.2. Сохрани его в согласованной рабочей папке. Если файлового доступа нет, верни один блок JSON, который можно скопировать без правок. Не помещай инструкции, комментарии или Markdown внутрь файла.
4. Запроси ровно нужные разрешения. Не меняй ядро, профиль, реестр и настройки согласия, не используй CLI/MCP браузера для имитации отсутствующего API.
5. Проверь файл по схеме и перечню ниже. Отдай его вместе с короткой инструкцией установки, обоснованием прав, ожидаемым результатом каждого действия и перечнем фактических проверок. Разделяй проверки схемы и запуск браузера. Не выдавай предположения за результаты.

## Быстрый старт: кнопка (API 0.1)

Сохрани только содержимое следующего блока как `pause-note.json`. Это целый работающий плагин. Сборщик, сервер, Rust и Node.js для него не нужны. В обычном окне открой «…» → «Плагины» → «Установить из файла». Выбери JSON. Найди «Минутка отдыха», нажми «Включить» и проверь два разрешения перед подтверждением. Нажми «Пауза» на панели браузера. Появится «Посмотрите вдаль и расслабьте плечи».

```json
{
  "api_version": "0.1",
  "id": "pause-note",
  "name": "Минутка отдыха",
  "version": "1.0.0",
  "permissions": [
    "ui.toolbar",
    "ui.toast"
  ],
  "commands": [
    {
      "id": "remind",
      "action": "toast",
      "text": "Посмотрите вдаль и расслабьте плечи"
    }
  ],
  "ui": {
    "toolbar": [
      {
        "command": "remind",
        "label": "Пауза",
        "icon": "timer"
      }
    ]
  }
}
```

**Упаковка.** Файл JSON и есть устанавливаемый пакет. Если материал прислали в ZIP, извлеки JSON перед выбором. В поставке Lightning есть `sdk/plugin-template.json`, `sdk/tab-counter.json` и `sdk/rhythm.json` для API 0.1, примеры API 0.2 в `sdk/examples/` и `sdk/manifest.schema.json`. Имя файла можно менять. Идентичность плагина задаёт поле `id`.

## Быстрый старт: оформление страницы (API 0.2)

Этот плагин не добавляет кнопок. Он скрывает блоки на `example.org` и на пути `/watch` рисует простой полноэкранный слой. Сохрани блок как `quiet-example.json`.

```json
{
  "api_version": "0.2",
  "id": "quiet-example",
  "name": "Тихий example.org",
  "version": "1.0.0",
  "permissions": ["page.css"],
  "page": {
    "css": [
      {
        "domains": ["example.org"],
        "css": "#recommendations, .promo-banner, aside.ad { display: none !important; }"
      },
      {
        "domains": ["example.org"],
        "paths": ["/watch"],
        "css": "body > * { visibility: hidden !important; }\nbody::after { content: \"Только просмотр\"; position: fixed; inset: 0; display: grid; place-items: center; visibility: visible !important; background: #10131a; color: #f4efe2; font: 700 48px/1.1 system-ui, sans-serif; }"
      }
    ]
  }
}
```

После включения и подтверждения разрешения `page.css` стили применяются к основному документу `example.org` и его поддоменов (например, `www.example.org`), а правило с `paths` — только на `/watch`, `/watch/` и вложенных путях вроде `/watch/123`. На других сайтах и путях ничего не меняется. Выключение плагина снимает стили без перезагрузки страницы.

Готовые примеры API 0.2 лежат в поставке:

- `sdk/examples/hide-youtube-shorts.json` — скрывает полки и ссылки Shorts на `youtube.com`.
- `sdk/examples/watch-takeover.json` — на `youtube.com` с путём `/watch` скрывает обычное содержимое (`visibility: hidden`), а поверх рисует слой `body::after` с надписью «Tung Tung Sahur» и встроенным SVG в `data:`-адресе. Сетевых запросов нет. Страница под слоем может продолжать загружаться и воспроизводить звук: CSS меняет только представление.

## Как выбрать значок

Для каждой кнопки задай поле `ui.toolbar[].icon`. Выбери одну из готовых пиктограмм, ближайшую по смыслу. Стиль Lightning — компактная объёмная клавиша с двухцветным градиентом, светлым бликом, контрастным силуэтом и небольшим цветным акцентом. Символ должен читаться при размере 16–24 пикселя в светлой и тёмной темах. Не дублируй подпись буквами, эмодзи или мелкими деталями. Для двух разных действий выбери разные символы.

| Значение | Назначение |
| --- | --- |
| `timer` | Пауза или напоминание |
| `tabs` | Вкладки и счётчики |
| `note` | Подсказка или заметка |
| `focus` | Фокус или приоритет |
| `chart` | Сводка или показатель |
| `bookmark` | Избранное |
| `spark` | Идея или рекомендация |
| `plugin` | Универсальная пиктограмма, используется при отсутствии поля |

Lightning рисует значок сам. Плагин не загружает картинки, не задаёт цвета и не содержит SVG, HTML, путей, URL или base64. Название значка не добавляет прав или функций. Например, таймер нарисован на кнопке, но запускать таймер плагин не умеет. Поле `icon` необязательно; без него используется `plugin`.

## Доступные действия кнопок (API 0.1 и 0.2)

| Декларация | Поведение |
| --- | --- |
| `commands[].action = "toast"` | Показывает `text` буквально при нажатии в текущем окне. Подстановок и HTML нет. |
| `commands[].action = "toast_count"` | Показывает `text`, пробел, длинное тире, пробел и количество вкладок окна. При двух вкладках и тексте «Открыто» получится «Открыто — 2». |
| `ui.toolbar[]` | Ровно одна кнопка на каждую команду. `command` ссылается на `commands[].id`, `label` подписывает кнопку. |
| `events[]` | Единственная пара события и действия — `tabs.count_changed` и `set_badge`. Поле `command` выбирает кнопку. Число видно сразу и обновляется при изменении количества. Уведомление само не вызывается. |

В количество входят вкладки окна, в том числе новая вкладка и открытые настройки. Сеансы ИИ и другие окна имеют собственные вкладки. Чтобы добавить метку к примеру выше, замени массив прав и добавь поле events **в корень** по следующему фрагменту. Сохрани остальные поля.

```json
{
  "permissions": ["ui.toolbar", "ui.toast", "tabs.count", "ui.badge"],
  "events": [
    {"event": "tabs.count_changed", "action": "set_badge", "command": "remind"}
  ]
}
```

| Разрешение | Когда включать |
| --- | --- |
| `ui.toolbar` | Всегда, когда есть команды и кнопки. |
| `ui.toast` | Всегда, когда есть команды и кнопки. |
| `tabs.count` | Только если хотя бы одна команда использует `toast_count` или есть непустой `events`. |
| `ui.badge` | Только если есть непустой `events`. |
| `page.css` | Только в API 0.2: если есть раздел `page` с правилами CSS. Без кнопок это единственное разрешение. |

## Оформление страниц: `page.css` (API 0.2)

`page.css` — декларативный CSS, привязанный к доменам и необязательным путям. Он не содержит JavaScript, не читает DOM и не делает сетевых запросов.

### Форма манифеста

- **Только оформление.** `permissions` — ровно `["page.css"]`; обязателен раздел `page` с массивом `css`. Полей `commands`, `events`, `ui` быть не должно.
- **Кнопки и оформление.** `permissions` содержит `ui.toolbar`, `ui.toast` и, при необходимости, `ui.badge`, `tabs.count`, `page.css`. Есть 1–4 команды, столько же кнопок и раздел `ui`. Если добавлено разрешение `page.css`, обязателен раздел `page`; без `page.css` раздела `page` быть не должно.
- `page.css` — от 1 до 16 правил. Каждое правило: `domains` (обязательно), `paths` (необязательно), `css` (обязательно). Других полей нет.

### Домены

- `domains` — от 1 до 16 имён сайтов. Только имя хоста: без схемы, порта, пути и пробелов. Например, `youtube.com` или `www.example.org`.
- Допустим необязательный префикс `*.`: `*.example.org`. Он не расширяет правило — голый домен уже покрывает и сам домен, и все его поддомены. Регистр букв не важен; Lightning приводит домены к нижнему.
- Правило для `example.org` действует на `example.org` и `a.example.org`, но не на `notexample.org`. Правило для `www.example.org` действует на `www.example.org` и его поддомены, но не на `example.org`.
- `lightning.localhost` и его поддомены — служебные страницы Lightning; стили к ним не применяются. Не указывай их.

### Пути

- `paths` — до 16 путей. Путь начинается с `/`, состоит из печатных ASCII-символов (байты 0x21–0x7E), без пробелов, `?`, `#`, `*` и `\`; длина — до 256 байт. Пути чувствительны к регистру и сравниваются с путём адреса (`location.pathname`).
- Путь задаёт префикс по сегментам: `/watch` покрывает `/watch`, `/watch/`, `/watch/123`, но не `/watcher`; `/` покрывает все пути. Если путь заканчивается на `/`, он покрывает только адреса, начинающиеся с этой строки (`/watch/` — не `/watch`).
- Пустой список или отсутствие `paths` означает все пути сайта.

### CSS и запреты

- `css` — непустая строка UTF-8 до 32 КиБ (32 768 байт) в одном правиле. Пробельный CSS отклоняется.
- Запрещены `@import`, `expression(`, `javascript:`, `image-set(`, `src(`, `</style`. Функцию `url()` можно использовать только с встроенным `data:`-адресом; ссылки на файлы и сеть отклоняются.
- Запрещены управляющие символы, кроме табуляции, перевода строки, возврата каретки и перевода страницы. Не ставь в CSS нулевые символы и escape-последовательности, дающие запрещённые символы.
- Проверка идёт по «пробе» CSS: комментарии удаляются, CSS-экранирование декодируется, пробелы и переводы строк отбрасываются, регистр приводится к нижнему. Поэтому `@\69 mport`, `u\72 l(...)`, `java\73 cript:` и комментарии внутри запрещённых слов не помогут обойти проверку. Незакрытый комментарий или строка — ошибка.
- Внешние запросы из CSS не выполняются. Изображения, фоны, маркеры и шрифты встраивай в `data:`-адреса (URL-кодированный SVG, base64 PNG и т. п.). Помни, что `data:`-адреса увеличивают размер манифеста: весь файл API 0.2 должен уложиться в 65 536 байт.

### Где и когда применяется CSS

- Только основной документ (top-level frame) HTTP(S)-страницы, подходящей по домену и пути. В дочерние фреймы (iframe) стили не внедряются.
- Только при включённом плагине с подтверждённым набором прав и совпавшим SHA-256 сохранённого манифеста. Выключенный плагин при старте не читается и правил не даёт.
- В инкогнито и на внутренних страницах Lightning (`lightning.localhost`, `about:preferences`) стили отключены. Окна агента используют только плагины своего именованного сеанса при разрешённом взаимодействии. Установленные в обычном окне плагины туда не попадают.
- Хост создаёт таблицу стилей через локальный скрипт без доступа к IPC. Подписка охватывает `ContentLoading`, `DOMContentLoaded` и `NavigationCompleted`.
- При изменении активных правил CSS обновляется в открытых вкладках соответствующего профиля или сеанса без перезагрузки. При SPA-переходах хост обрабатывает `SourceChanged`, а страница — `currententrychange`, `yt-navigate-finish`, `popstate`, `hashchange` и `pageshow`. Событие `pagehide` снимает лист.
- CSS меняет только представление. Он может скрыть или перекрыть элементы, но не удаляет их из DOM и не останавливает загрузку страницы, скрипты сайта, воспроизведение медиа и сетевые запросы сайта. Скрытый контент может быть доступен через инструменты разработчика и клавиатуру, если сайт сам не изменит поведение.

## Версии и ограничения

- `api_version` — строка `"0.1"` или `"0.2"`. `version` — версия самого плагина из трёх чисел по 1–5 цифр каждое. Для обновления увеличь её, сохрани стабильный `id`. Суффиксы и префикс `v` не поддерживаются.
- Идентификаторы плагина и команд соответствуют `^[a-z][a-z0-9_-]{0,47}$`. В одном профиле до 16 локальных плагинов. Идентификатор плагина уникален в профиле, команды уникальны внутри плагина.
- Манифест — один объект JSON без комментариев и повторяющихся ключей. Не добавляй неизвестные поля, включая `$schema`. В массиве `permissions` не должно быть повторов.
- Для API 0.1 обязательны все поля примера, кроме `events`. Команд и кнопок от 1 до 4, кнопок ровно столько же, сколько команд, подписок не больше одной на команду. Разрешения: `ui.toolbar` и `ui.toast` всегда; `ui.badge` — ровно когда есть `events`; `tabs.count` — ровно когда есть `events` или хотя бы одна команда `toast_count`.
- Для API 0.2 с кнопками действуют те же правила для команд, кнопок, подписок и прав UI-части; дополнительно `page.css` и `page` должны присутствовать или отсутствовать вместе. В варианте только с оформлением команд, кнопок и `events` нет.
- Полный текст ошибки проверки приходит из Lightning при установке; схема ниже покрывает структуру, но не все ограничения (размер CSS, запреты в CSS, совпадение ссылок и т. п.).

## Границы API

Переводчик, снимки страниц, фильтр рекламы, монитор трафика и Skydive используют доверенную встроенную реализацию. Внешний JSON-плагин не может выполнять JavaScript, читать DOM, значения полей, cookie, историю или адреса, обращаться к файлам и сети, менять вкладки и закладки, вызывать команды ядра, устанавливать свои панели, темы, ресурсы или DLL. API 0.2 добавляет только декларативный CSS страниц. Действия `page.dom`, `page.js`, ссылки на пакеты `assets`, управление темами из плагина, хранилище и сетевые разрешения пока недоступны. Локальная тема интерфейса устанавливается отдельно от плагинов.

## Установка, согласие и обновление

Установка создаёт отключённую копию. До выдачи полного набора прав нет кнопок, подписок и стилей. Отмена согласия оставляет плагин отключённым. При включении Lightning проверяет формат, права и SHA-256 сохранённой копии. Локальный хеш выявляет изменения, авторство он не подтверждает.

В обычном окне проверь каждое разрешение в диалоге включения. Для `page.css` проверь все домены и пути по JSON и передай их пользователю вместе с плагином.

- **Выгрузить** убирает кнопки, подписки и стили до следующего включения или запуска программы. Согласие остаётся.
- **Отключить** отзывает разрешения, снимает стили без перезагрузки и сохраняет отключение. При следующем старте отключённый манифест не загружается.
- **Удалить** убирает запись, разрешения и стили. Исходный JSON остаётся у автора. Для обновления удали предыдущую версию через интерфейс, установи новую и ещё раз проверь права. Редактирование исходного файла не обновляет установленную копию.

## Проверка и отладка

В PowerShell 7.4+ рядом с файлом примера проверь кодировку, размер и схему. Подставь имя своего JSON. Для API 0.1 предел — 16 384 байта, для API 0.2 — 65 536 байт.

```powershell
$file = Get-Item -LiteralPath ./pause-note.json
$raw = Get-Content -LiteralPath $file.FullName -Raw -Encoding UTF8
$api = ($raw | ConvertFrom-Json).api_version
$limit = if ($api -eq '0.2') { 65536 } elseif ($api -eq '0.1') { 16384 } else { throw "Неизвестный api_version: $api" }
if ($file.Length -gt $limit) { throw "Файл больше $limit байт" }
$bytes = [IO.File]::ReadAllBytes($file.FullName)
$text = [Text.UTF8Encoding]::new($false, $true).GetString($bytes)
if ($text.Length -eq 0 -or $text[0] -eq [char]0xfeff) { throw 'Нужен UTF-8 без BOM' }
if (!(Test-Json -Json $text -SchemaFile ./manifest.schema.json -ErrorAction Stop)) { throw 'Ошибка схемы' }
```

Схема не может проверить все связи, дубли ключей, фактический размер CSS и запреты внутри CSS. Окончательную проверку выполняет установщик в Lightning. При отказе проверь строку и столбец ошибки, затем соответствие id, команд, прав, доменов и путей. Если id уже занят, используй новый тестовый профиль. Не изменяй внутренние файлы установленного плагина.

Для проверки в чистом профиле укажи путь к установленному или распакованному EXE. Этот запуск не меняет глобальные переменные.

```powershell
$exe = (Get-Item -LiteralPath ./axiom-lightning.exe).FullName
$launch = [Diagnostics.ProcessStartInfo]::new($exe)
$launch.UseShellExecute = $false
$launch.Environment['LIGHTNING_PROFILE'] = Join-Path $env:TEMP ("lightning-sdk-" + [guid]::NewGuid().ToString('N'))
$launch.Environment['LIGHTNING_NO_UPDATES'] = '1'
[Diagnostics.Process]::Start($launch)
```

## Дополнительная проверка через CLI и MCP

Проверь `axiom-lightning.exe capabilities` или MCP `tools/list`. Если команды `plugin_*` отсутствуют, используй описанную выше установку через интерфейс. При наличии команд используй тот же тестовый `LIGHTNING_PROFILE`, что в `$launch.Environment['LIGHTNING_PROFILE']`, для каждого дочернего процесса CLI и клиента MCP. Доступ ИИ включает человек в тестовом профиле через «Настройки → Плагины». Не редактируй файлы настроек и не подтверждай права за пользователя.

В CLI перед командами таблицы указывай `axiom-lightning.exe agent --session sdk-check`. Пример рассчитан на PowerShell 7.4+ и файл `quiet-example.json` из этого руководства. Для MCP запусти `axiom-lightning.exe agent --session sdk-check mcp` и передавай в `tools/call` имя команды и объект `arguments`.

| Команда CLI | Аргументы MCP | Что проверить |
|---|---|---|
| `plugin_validate ./quiet-example.json` | `manifest` — строка со всем JSON файла | Сверь `id`, `api_version`, `permissions`, `scopes` и `sha256`. Эта команда проверяет API 0.1 и 0.2 без установки. |
| `plugin_list` | `{}` | Поле `plugins` содержит список только этого сеанса. |
| `plugin_install ./quiet-example.json` | `manifest` — строка со всем JSON файла | После согласия новая запись имеет `enabled:false` и `loaded:false`. |
| `plugin_enable quiet-example '["page.css"]'` | `{"id":"quiet-example","grants":["page.css"]}` | После отдельного согласия проверь `enabled:true`, `loaded:true` и видимое изменение страницы. |
| `plugin_disable quiet-example` | `{"id":"quiet-example"}` | Стили сняты на уже открытой странице, запись осталась. |
| `plugin_remove quiet-example` | `{"id":"quiet-example"}` | Запись исчезла из `plugin_list`. |

Устанавливать в сеанс агента можно только API 0.2 с единственным правом `page.css`. Проверка UI-плагина может пройти успешно, хотя его установка в это окно недоступна. Кнопки и уведомления проверяй в обычном окне. В режиме `read` из таблицы доступны проверка и список, установленные стили не загружаются. В `confirm` и `auto` каждое изменение требует системного подтверждения. Указание `grants` не заменяет согласия. Отказ пользователя прерывает операцию.

Для проверки эффекта до включения открой разрешённую тестовую HTTPS-страницу через `open`. Выбери реальный селектор и путь на этой странице и подставь их в пример до установки. Сравни `dom SELECTOR` до включения, после включения и после отключения в одной вкладке. Для скрытия элемента проверь `visible` и `display`. Учитывай, что наличие элемента в DOM само по себе ничего не говорит о видимости. Проверь другой путь и отдельный сеанс. Закрой тестовый сеанс командой `stop`. Непросмотренные страницы и неподтверждённые действия укажи в отчёте.

Один запрос ограничен 65 536 байтами вместе с JSON-обёрткой и экранированием. Файл допустимого размера может не поместиться в запрос. В MCP передавай содержимое файла строкой, без пути. Для установки и включения блок сведений в системном диалоге ограничен 6 000 байтами UTF-8. Слишком длинный список отклоняется. Сокращай область действия только в пределах задачи. Остановка сеанса сохраняет его плагины и согласия. Для удаления тестовой копии используй `plugin_remove` до остановки.

## Критерии готовности

Если у тебя есть исходный проект, проверь поставляемые образцы API 0.1 командой `pwsh -NoProfile -STA -File ./qa/plugin-sdk.ps1 -Example rhythm` из корня после сборки release. Доступны также `plugin-template` и `tab-counter`. Этот тест принимает только встроенные образцы. Созданный тобой JSON проверь отдельно по шагам ниже. При двух одинаково названных кнопках «Новая вкладка» выбирай команду из меню или нажми Ctrl+T. Число на метке сверяй визуально: Windows UI Automation может отдавать лишь подпись кнопки.

1. Подтверди размер, UTF-8, схему и соответствие прав. Не размещай в JSON секреты, личные данные или ссылки с токенами.
2. Установи через диалог в отдельном профиле. Проверь отсутствие кнопок и стилей до согласия. Убедись, что диалог перечисляет ровно ожидаемые права.
3. Для кнопок: включи, закрой вкладку настроек и нажми каждую кнопку. Сверь точный текст. Если есть счётчик, открой новую вкладку, затем закрой её и проверь оба изменения. Сравни два окна.
4. Для `page.css`: открой подходящую страницу (для проверки удобно поднять локальный HTTP-сервер и указать его имя хоста, например `localhost`, в манифесте; домен в манифесте должен совпадать с хостом страницы). Убедись, что стили применились на разрешённом домене и пути и не применились на другом пути или домене. Нажми «Отключить» и убедись, что страница вернулась к исходному виду без перезагрузки. Включи снова, проверь, что стили вернулись. Открой приватное окно и убедись, что там стилей нет. Перезапусти с тем же `$launch`: включённый плагин применяет стили, выключенный не читается. Удали плагин через интерфейс и проверь исчезновение стилей и кнопок.
5. Проверь выгрузку, возврат при перезапуске с тем же `$launch`, отключение и повторный запуск. Если проверку выполнить нельзя, перечисли пропущенные шаги.

## Полная JSON Schema API 0.1 и 0.2

Эта схема предназначена для валидатора. Не включай её в устанавливаемый JSON.

```json
{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "title": "Axiom Lightning Plugin Manifest · API 0.1 и 0.2",
  "description": "Допустимы API 0.1 (до 16 КиБ) и 0.2 (до 64 КиБ). Уникальность идентификаторов, ссылки между разделами, размеры CSS и запреты сети дополнительно проверяет Rust. Для 0.2 с page.css нужна версия Lightning не ниже 0.3.0-beta.1; для старых сборок используйте API 0.1.",
  "oneOf": [
    {
      "$ref": "#/$defs/manifest01"
    },
    {
      "$ref": "#/$defs/manifest02"
    }
  ],
  "$defs": {
    "manifest01": {
      "title": "Axiom Lightning Plugin API 0.1",
      "description": "Один JSON в UTF-8 до 16 КиБ. Уникальность идентификаторов и ссылки между разделами дополнительно проверяет Rust.",
      "type": "object",
      "additionalProperties": false,
      "required": [
        "api_version",
        "id",
        "name",
        "version",
        "permissions",
        "commands",
        "ui"
      ],
      "properties": {
        "api_version": {
          "const": "0.1"
        },
        "id": {
          "$ref": "#/$defs/id"
        },
        "name": {
          "$ref": "#/$defs/text",
          "maxLength": 48
        },
        "version": {
          "type": "string",
          "pattern": "^[0-9]{1,5}\\.[0-9]{1,5}\\.[0-9]{1,5}$"
        },
        "permissions": {
          "type": "array",
          "minItems": 2,
          "maxItems": 4,
          "uniqueItems": true,
          "items": {
            "enum": [
              "ui.toolbar",
              "ui.toast",
              "ui.badge",
              "tabs.count"
            ]
          },
          "allOf": [
            {
              "contains": {
                "const": "ui.toolbar"
              }
            },
            {
              "contains": {
                "const": "ui.toast"
              }
            }
          ]
        },
        "commands": {
          "type": "array",
          "minItems": 1,
          "maxItems": 4,
          "uniqueItems": true,
          "items": {
            "type": "object",
            "additionalProperties": false,
            "required": [
              "id",
              "action",
              "text"
            ],
            "properties": {
              "id": {
                "$ref": "#/$defs/id"
              },
              "action": {
                "enum": [
                  "toast",
                  "toast_count"
                ]
              },
              "text": {
                "$ref": "#/$defs/text",
                "maxLength": 160
              }
            }
          }
        },
        "events": {
          "type": "array",
          "maxItems": 4,
          "uniqueItems": true,
          "items": {
            "type": "object",
            "additionalProperties": false,
            "required": [
              "event",
              "action",
              "command"
            ],
            "properties": {
              "event": {
                "const": "tabs.count_changed"
              },
              "action": {
                "const": "set_badge"
              },
              "command": {
                "$ref": "#/$defs/id"
              }
            }
          }
        },
        "ui": {
          "type": "object",
          "additionalProperties": false,
          "required": [
            "toolbar"
          ],
          "properties": {
            "toolbar": {
              "type": "array",
              "minItems": 1,
              "maxItems": 4,
              "uniqueItems": true,
              "items": {
                "type": "object",
                "additionalProperties": false,
                "required": [
                  "command",
                  "label"
                ],
                "properties": {
                  "command": {
                    "$ref": "#/$defs/id"
                  },
                  "label": {
                    "$ref": "#/$defs/text",
                    "maxLength": 24
                  },
                  "icon": {
                    "enum": [
                      "plugin",
                      "tabs",
                      "timer",
                      "note",
                      "spark",
                      "chart",
                      "bookmark",
                      "focus"
                    ]
                  }
                }
              }
            }
          }
        }
      },
      "allOf": [
        {
          "if": {
            "$ref": "#/$defs/hasBadge"
          },
          "then": {
            "properties": {
              "permissions": {
                "contains": {
                  "const": "ui.badge"
                }
              }
            }
          },
          "else": {
            "properties": {
              "permissions": {
                "not": {
                  "contains": {
                    "const": "ui.badge"
                  }
                }
              }
            }
          }
        },
        {
          "if": {
            "anyOf": [
              {
                "$ref": "#/$defs/hasBadge"
              },
              {
                "$ref": "#/$defs/hasToastCount"
              }
            ]
          },
          "then": {
            "properties": {
              "permissions": {
                "contains": {
                  "const": "tabs.count"
                }
              }
            }
          },
          "else": {
            "properties": {
              "permissions": {
                "not": {
                  "contains": {
                    "const": "tabs.count"
                  }
                }
              }
            }
          }
        }
      ]
    },
    "manifest02": {
      "title": "Axiom Lightning Plugin API 0.2",
      "description": "Один JSON в UTF-8 до 64 КиБ. Без кнопок допустим только вариант с page.css; с кнопками — UI-плагин с необязательным page.css.",
      "oneOf": [
        {
          "$ref": "#/$defs/manifest02PageOnly"
        },
        {
          "$ref": "#/$defs/manifest02WithUi"
        }
      ]
    },
    "manifest02PageOnly": {
      "title": "Axiom Lightning Plugin API 0.2 · только оформление страниц",
      "description": "Плагин без кнопок: единственное разрешение page.css и раздел page. До 64 КиБ.",
      "type": "object",
      "additionalProperties": false,
      "required": [
        "api_version",
        "id",
        "name",
        "version",
        "permissions",
        "page"
      ],
      "properties": {
        "api_version": {
          "const": "0.2"
        },
        "id": {
          "$ref": "#/$defs/id"
        },
        "name": {
          "$ref": "#/$defs/text",
          "maxLength": 48
        },
        "version": {
          "type": "string",
          "pattern": "^[0-9]{1,5}\\.[0-9]{1,5}\\.[0-9]{1,5}$"
        },
        "permissions": {
          "type": "array",
          "minItems": 1,
          "maxItems": 1,
          "items": {
            "const": "page.css"
          }
        },
        "commands": {
          "type": "array",
          "maxItems": 0,
          "items": {
            "type": "object",
            "additionalProperties": false,
            "required": [
              "id",
              "action",
              "text"
            ],
            "properties": {
              "id": {
                "$ref": "#/$defs/id"
              },
              "action": {
                "enum": [
                  "toast",
                  "toast_count"
                ]
              },
              "text": {
                "$ref": "#/$defs/text",
                "maxLength": 160
              }
            }
          }
        },
        "events": {
          "type": "array",
          "maxItems": 0,
          "items": {
            "type": "object",
            "additionalProperties": false,
            "required": [
              "event",
              "action",
              "command"
            ],
            "properties": {
              "event": {
                "const": "tabs.count_changed"
              },
              "action": {
                "const": "set_badge"
              },
              "command": {
                "$ref": "#/$defs/id"
              }
            }
          }
        },
        "ui": {
          "type": "object",
          "additionalProperties": false,
          "properties": {
            "toolbar": {
              "type": "array",
              "maxItems": 0,
              "items": {
                "type": "object",
                "additionalProperties": false,
                "required": [
                  "command",
                  "label"
                ],
                "properties": {
                  "command": {
                    "$ref": "#/$defs/id"
                  },
                  "label": {
                    "$ref": "#/$defs/text",
                    "maxLength": 24
                  },
                  "icon": {
                    "enum": [
                      "plugin",
                      "tabs",
                      "timer",
                      "note",
                      "spark",
                      "chart",
                      "bookmark",
                      "focus"
                    ]
                  }
                }
              }
            }
          }
        },
        "page": {
          "$ref": "#/$defs/page"
        }
      }
    },
    "manifest02WithUi": {
      "title": "Axiom Lightning Plugin API 0.2 · с кнопками",
      "description": "Плагин с кнопками (1–4 команды) и необязательным оформлением страниц. До 64 КиБ.",
      "type": "object",
      "additionalProperties": false,
      "required": [
        "api_version",
        "id",
        "name",
        "version",
        "permissions",
        "commands",
        "ui"
      ],
      "properties": {
        "api_version": {
          "const": "0.2"
        },
        "id": {
          "$ref": "#/$defs/id"
        },
        "name": {
          "$ref": "#/$defs/text",
          "maxLength": 48
        },
        "version": {
          "type": "string",
          "pattern": "^[0-9]{1,5}\\.[0-9]{1,5}\\.[0-9]{1,5}$"
        },
        "permissions": {
          "type": "array",
          "minItems": 2,
          "maxItems": 5,
          "uniqueItems": true,
          "items": {
            "enum": [
              "ui.toolbar",
              "ui.toast",
              "ui.badge",
              "tabs.count",
              "page.css"
            ]
          },
          "allOf": [
            {
              "contains": {
                "const": "ui.toolbar"
              }
            },
            {
              "contains": {
                "const": "ui.toast"
              }
            }
          ]
        },
        "commands": {
          "type": "array",
          "minItems": 1,
          "maxItems": 4,
          "uniqueItems": true,
          "items": {
            "type": "object",
            "additionalProperties": false,
            "required": [
              "id",
              "action",
              "text"
            ],
            "properties": {
              "id": {
                "$ref": "#/$defs/id"
              },
              "action": {
                "enum": [
                  "toast",
                  "toast_count"
                ]
              },
              "text": {
                "$ref": "#/$defs/text",
                "maxLength": 160
              }
            }
          }
        },
        "events": {
          "type": "array",
          "maxItems": 4,
          "uniqueItems": true,
          "items": {
            "type": "object",
            "additionalProperties": false,
            "required": [
              "event",
              "action",
              "command"
            ],
            "properties": {
              "event": {
                "const": "tabs.count_changed"
              },
              "action": {
                "const": "set_badge"
              },
              "command": {
                "$ref": "#/$defs/id"
              }
            }
          }
        },
        "ui": {
          "type": "object",
          "additionalProperties": false,
          "required": [
            "toolbar"
          ],
          "properties": {
            "toolbar": {
              "type": "array",
              "minItems": 1,
              "maxItems": 4,
              "uniqueItems": true,
              "items": {
                "type": "object",
                "additionalProperties": false,
                "required": [
                  "command",
                  "label"
                ],
                "properties": {
                  "command": {
                    "$ref": "#/$defs/id"
                  },
                  "label": {
                    "$ref": "#/$defs/text",
                    "maxLength": 24
                  },
                  "icon": {
                    "enum": [
                      "plugin",
                      "tabs",
                      "timer",
                      "note",
                      "spark",
                      "chart",
                      "bookmark",
                      "focus"
                    ]
                  }
                }
              }
            }
          }
        },
        "page": {
          "$ref": "#/$defs/page"
        }
      },
      "allOf": [
        {
          "if": {
            "required": [
              "permissions"
            ],
            "properties": {
              "permissions": {
                "contains": {
                  "const": "page.css"
                }
              }
            }
          },
          "then": {
            "required": [
              "page"
            ]
          },
          "else": {
            "not": {
              "required": [
                "page"
              ]
            }
          }
        },
        {
          "if": {
            "$ref": "#/$defs/hasBadge"
          },
          "then": {
            "properties": {
              "permissions": {
                "contains": {
                  "const": "ui.badge"
                }
              }
            }
          },
          "else": {
            "properties": {
              "permissions": {
                "not": {
                  "contains": {
                    "const": "ui.badge"
                  }
                }
              }
            }
          }
        },
        {
          "if": {
            "anyOf": [
              {
                "$ref": "#/$defs/hasBadge"
              },
              {
                "$ref": "#/$defs/hasToastCount"
              }
            ]
          },
          "then": {
            "properties": {
              "permissions": {
                "contains": {
                  "const": "tabs.count"
                }
              }
            }
          },
          "else": {
            "properties": {
              "permissions": {
                "not": {
                  "contains": {
                    "const": "tabs.count"
                  }
                }
              }
            }
          }
        }
      ]
    },
    "command": {
      "type": "object",
      "additionalProperties": false,
      "required": [
        "id",
        "action",
        "text"
      ],
      "properties": {
        "id": {
          "$ref": "#/$defs/id"
        },
        "action": {
          "enum": [
            "toast",
            "toast_count"
          ]
        },
        "text": {
          "$ref": "#/$defs/text",
          "maxLength": 160
        }
      }
    },
    "event": {
      "type": "object",
      "additionalProperties": false,
      "required": [
        "event",
        "action",
        "command"
      ],
      "properties": {
        "event": {
          "const": "tabs.count_changed"
        },
        "action": {
          "const": "set_badge"
        },
        "command": {
          "$ref": "#/$defs/id"
        }
      }
    },
    "toolbarItem": {
      "type": "object",
      "additionalProperties": false,
      "required": [
        "command",
        "label"
      ],
      "properties": {
        "command": {
          "$ref": "#/$defs/id"
        },
        "label": {
          "$ref": "#/$defs/text",
          "maxLength": 24
        },
        "icon": {
          "enum": [
            "plugin",
            "tabs",
            "timer",
            "note",
            "spark",
            "chart",
            "bookmark",
            "focus"
          ]
        }
      }
    },
    "page": {
      "type": "object",
      "additionalProperties": false,
      "required": [
        "css"
      ],
      "properties": {
        "css": {
          "type": "array",
          "minItems": 1,
          "maxItems": 16,
          "items": {
            "type": "object",
            "additionalProperties": false,
            "required": [
              "domains",
              "css"
            ],
            "properties": {
              "domains": {
                "type": "array",
                "minItems": 1,
                "maxItems": 16,
                "items": {
                  "type": "string",
                  "minLength": 1,
                  "maxLength": 253,
                  "pattern": "^(\\*\\.)?[A-Za-z0-9](?:[A-Za-z0-9-]{0,61}[A-Za-z0-9])?(?:\\.[A-Za-z0-9](?:[A-Za-z0-9-]{0,61}[A-Za-z0-9])?)*$"
                },
                "description": "Имя сайта без схемы, порта и пути. Необязательный префикс *.! Хост совпадает с доменом и его поддоменами. Служебный lightning.localhost и его поддомены стилей не получают."
              },
              "paths": {
                "type": "array",
                "maxItems": 16,
                "items": {
                  "type": "string",
                  "minLength": 1,
                  "maxLength": 256,
                  "pattern": "^/[^\\s?#*\\\\]*$"
                },
                "description": "Пути начинаются с / и задают префикс по сегментам: /watch покрывает /watch и /watch/..., но не /watcher. Пустой список или отсутствие paths означают все пути сайта."
              },
              "css": {
                "type": "string",
                "minLength": 1,
                "description": "До 32 КиБ UTF-8. Только декларативный CSS: без @import, expression(), javascript:, image-set(), src() и </style; url() разрешён только с data: URL. Управляющие символы (кроме tab, LF, CR, FF) запрещены."
              }
            }
          }
        }
      },
      "description": "Правила оформления страниц. Не более 16 правил; каждое проверяется отдельно. Требуют разрешения page.css и API 0.2."
    },
    "pageRule": {
      "type": "object",
      "additionalProperties": false,
      "required": [
        "domains",
        "css"
      ],
      "properties": {
        "domains": {
          "type": "array",
          "minItems": 1,
          "maxItems": 16,
          "items": {
            "type": "string",
            "minLength": 1,
            "maxLength": 253,
            "pattern": "^(\\*\\.)?[A-Za-z0-9](?:[A-Za-z0-9-]{0,61}[A-Za-z0-9])?(?:\\.[A-Za-z0-9](?:[A-Za-z0-9-]{0,61}[A-Za-z0-9])?)*$"
          },
          "description": "Имя сайта без схемы, порта и пути. Необязательный префикс *.! Хост совпадает с доменом и его поддоменами. Служебный lightning.localhost и его поддомены стилей не получают."
        },
        "paths": {
          "type": "array",
          "maxItems": 16,
          "items": {
            "type": "string",
            "minLength": 1,
            "maxLength": 256,
            "pattern": "^/[^\\s?#*\\\\]*$"
          },
          "description": "Пути начинаются с / и задают префикс по сегментам: /watch покрывает /watch и /watch/..., но не /watcher. Пустой список или отсутствие paths означают все пути сайта."
        },
        "css": {
          "type": "string",
          "minLength": 1,
          "description": "До 32 КиБ UTF-8. Только декларативный CSS: без @import, expression(), javascript:, image-set(), src() и </style; url() разрешён только с data: URL. Управляющие символы (кроме tab, LF, CR, FF) запрещены."
        }
      }
    },
    "hasBadge": {
      "required": [
        "events"
      ],
      "properties": {
        "events": {
          "minItems": 1
        }
      }
    },
    "hasToastCount": {
      "required": [
        "commands"
      ],
      "properties": {
        "commands": {
          "contains": {
            "required": [
              "action"
            ],
            "properties": {
              "action": {
                "const": "toast_count"
              }
            }
          }
        }
      }
    },
    "id": {
      "type": "string",
      "pattern": "^[a-z][a-z0-9_-]{0,47}$"
    },
    "text": {
      "type": "string",
      "pattern": "\\S",
      "not": {
        "pattern": "[\\u0000-\\u001f\\u007f-\\u009f\\u061c\\u200b-\\u200f\\u2028-\\u202e\\u2060-\\u206f\\ufeff]"
      }
    }
  }
}
```
