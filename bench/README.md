# Сравнение Lightning на Windows x64

Запускайте из корня репозитория в PowerShell 7.4 с активным рабочим столом. Сценарии используют изолированные профили и локальные страницы. Не трогайте тестовые окна. Проверьте, что у каждого EXE лежит своя папка plugins. Первая серия измеряет запуск, восстановление, CPU и память процессов Lightning и WebView2. Отдельно снимаются счётчики движков GPU, когда они доступны. Вторая серия проверяет фильтр на 72 запросах. Третья использует команды реального окна через интерфейс доступности Windows.

В таблицу попадают три прогона каждой конфигурации и одиночные контрольные прогоны выключенного фильтра и исключения. Используйте дерево без старых результатов с этими же именами в target/measure. Для сравнения необходимы обе версии, одинаковые разрешение, DPI и среда WebView2. Между запусками не меняйте состояние мониторов.

~~~powershell
$old = (Resolve-Path 'dist/0.2.0/axiom-lightning.exe').Path
$new = (Resolve-Path 'target/release/axiom-lightning.exe').Path
function Invoke-LightningTrial([string]$scriptPath, [string[]]$options) {
    pwsh -NoProfile -STA -File $scriptPath @options
    if ($LASTEXITCODE) { throw "Сбой проверки $scriptPath $options" }
}
foreach ($exe in $old,$new) {
    $main = if ($exe -eq $old) {'before21-'} else {'final21-'}
    $filter = if ($exe -eq $old) {'oldblock-'} else {'finalblock-'}
    foreach ($case in 'off0','on1','on2','on3','except0') {
        Invoke-LightningTrial ./bench/measure.ps1 @('-Binary',$exe,'-Quick','-FilterCase',($case -replace '[0-9]',''),'-Run',($filter + $case))
    }
    foreach ($n in 1..3) {
        Invoke-LightningTrial ./bench/measure.ps1 @('-Binary',$exe,'-Quick','-Run',($main + $n))
    }
}
foreach ($n in 1..3) {
    Invoke-LightningTrial ./qa/tab-latency.ps1 @('-Binary',$old,'-Run',("tabs-old-$n"))
    Invoke-LightningTrial ./qa/tab-latency.ps1 @('-Binary',$new,'-Run',("tabs-final-$n"))
}
node ./bench/compare.js
~~~

Для формирования отчёта достаточно Node.js без дополнительных пакетов. Команда проверяет SHA-256, условия запусков, число загруженных страниц и итоги по журналу запросов. Файлы появятся в target/comparison. Отчёт RESULTS.md относится к более ранней версии браузера.
