#requires -Version 7.2
param(
    [ValidatePattern('^[a-zA-Z0-9_-]+$')][string]$Run = 'smoke',
    [switch]$Appearance,
    [switch]$AppearanceOnly,
    [switch]$SearchOnly,
    [switch]$MenuOnly,
    [switch]$MenuOutsideClick,
    [switch]$MonitorOnly,
    [switch]$AdBlockOnly,
    [switch]$UpdatesOnly,
    [switch]$UpgradeFixture,
    [switch]$MsiFixture,
    [switch]$LiveDownload,
    [switch]$PreviousRelease
)

$ErrorActionPreference = 'Stop'
if ($MsiFixture -and (!$UpgradeFixture -or $LiveDownload -or $PreviousRelease)) { throw 'MSI fixtures only support local upgrade tests' }
if ($LiveDownload -and !$UpgradeFixture) { throw 'Use -LiveDownload only with -UpgradeFixture' }
if ($PreviousRelease -and (!$UpgradeFixture -or $LiveDownload)) { throw 'Use -PreviousRelease only with -UpgradeFixture' }
if ($MenuOutsideClick -and !$MenuOnly) { throw 'Use -MenuOutsideClick only with -MenuOnly' }
if ($MenuOnly -and ($Appearance -or $AppearanceOnly -or $SearchOnly -or $MonitorOnly -or $UpdatesOnly -or $UpgradeFixture)) {
    throw 'Use -MenuOnly as a standalone scenario'
}
if ($MonitorOnly -and ($Appearance -or $AppearanceOnly -or $SearchOnly -or $UpdatesOnly -or $UpgradeFixture)) {
    throw 'Use -MonitorOnly as a standalone scenario'
}
if ($AdBlockOnly -and ($Appearance -or $AppearanceOnly -or $SearchOnly -or $MenuOnly -or $MonitorOnly -or $UpdatesOnly -or $UpgradeFixture)) {
    throw 'Use -AdBlockOnly as a standalone scenario'
}
if ($SearchOnly -and !$PSBoundParameters.ContainsKey('Run')) { $Run = 'search-qa' }
if ($MenuOnly -and !$PSBoundParameters.ContainsKey('Run')) { $Run = 'menu-qa' }
if ($MonitorOnly -and !$PSBoundParameters.ContainsKey('Run')) { $Run = 'monitor-qa' }
if ($AdBlockOnly -and !$PSBoundParameters.ContainsKey('Run')) { $Run = 'adblock-qa' }
if ($UpdatesOnly -and !$PSBoundParameters.ContainsKey('Run')) { $Run = 'updates-qa' }
$lightning = Split-Path -Parent $PSScriptRoot
$exe = (Get-Item -LiteralPath "$lightning\target\release\axiom-lightning.exe").FullName
$manifest = (Get-Item -LiteralPath "$lightning\sdk\tab-counter.json").FullName
$testRoot = (New-Item -ItemType Directory -Path "$lightning\target\qa-$([Guid]::NewGuid().ToString('N'))").FullName
$profile = Join-Path $testRoot 'profile'
$resultDirectory = (New-Item -ItemType Directory -Force -Path "$PSScriptRoot\$Run").FullName
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes, System.Windows.Forms, System.Drawing.Common
Add-Type -Path "$PSScriptRoot\Window.cs", "$PSScriptRoot\UiHarness.cs"
$fixture = $null
if (!$SearchOnly -and !$MonitorOnly -and !$AdBlockOnly -and !$UpdatesOnly -and !$UpgradeFixture) {
    Add-Type -Path "$lightning\bench\Fixture.cs"
    $fixture = [LightningTestSite]::new()
    $baseUrl = "http://127.0.0.1:$($fixture.Port)/page/"
}
$script:browser = $null
$script:window = $null
$script:handle = [IntPtr]::Zero
$script:stage = 'Initialization'
$result = [ordered]@{ binary_sha256 = (Get-FileHash -LiteralPath $exe).Hash; automation = 'UI Automation'; steps = [Collections.Generic.List[string]]::new() }
$scope = [System.Windows.Automation.TreeScope]::Descendants
$all = [System.Windows.Automation.Condition]::TrueCondition
$invoke = [System.Windows.Automation.InvokePattern]::Pattern
$expand = [System.Windows.Automation.ExpandCollapsePattern]::Pattern
$toggle = [System.Windows.Automation.TogglePattern]::Pattern
$value = [System.Windows.Automation.ValuePattern]::Pattern
$textPattern = [System.Windows.Automation.TextPattern]::Pattern

function Await([string]$description, [scriptblock]$test, [int]$TimeoutSeconds = 12) {
    $script:stage = $description
    $timer = [Diagnostics.Stopwatch]::StartNew()
    do {
        $found = try { & $test } catch [System.Windows.Automation.ElementNotAvailableException] { $null }
        if ($found) { return $found }
        Start-Sleep -Milliseconds 120
    } while ($timer.Elapsed.TotalSeconds -lt $TimeoutSeconds)
    throw "Timed out waiting for $description"
}

function Find([string]$name, [string]$id, [string]$kind, $within = $script:window) {
    $type = [System.Windows.Automation.AutomationElement]
    $properties = @(
        if ($name) { [System.Windows.Automation.PropertyCondition]::new($type::NameProperty, $name) }
        if ($id) { [System.Windows.Automation.PropertyCondition]::new($type::AutomationIdProperty, $id) }
        if ($kind) {
            [System.Windows.Automation.PropertyCondition]::new(
                $type::ControlTypeProperty, [System.Windows.Automation.ControlType]::$kind)
        }
    )
    $condition = if ($properties.Count -gt 1) {
        [System.Windows.Automation.AndCondition]::new([System.Windows.Automation.Condition[]]$properties)
    } else { $properties[0] }
    $within.FindFirst($scope, $condition)
}

function Act($node) {
    if ($null -eq $node) { throw "Missing UI control during $($script:stage)" }
    $pattern = $null
    if ($node.TryGetCurrentPattern($invoke, [ref]$pattern)) { $pattern.Invoke(); return }
    if ($node.TryGetCurrentPattern($expand, [ref]$pattern)) { $pattern.Expand(); return }
    if ($node.TryGetCurrentPattern($toggle, [ref]$pattern)) { $pattern.Toggle(); return }
    throw "Cannot activate $($node.Current.Name)"
}

function ReadText($node) {
    if (!$node) { return }
    $pattern = $null
    if ($node.TryGetCurrentPattern($textPattern, [ref]$pattern)) {
        return $pattern.DocumentRange.GetText(-1)
    }
    @($node.Current.Name; foreach ($child in $node.FindAll($scope, $all)) {
        $child.Current.Name
    }) -join " "
}

function Address {
    $field = Find -id address -kind Edit
    if ($field) { $field.GetCurrentPattern($value).Current.Value }
}

function Navigate([int]$id) {
    $script:stage = "Submit address for fixture page $id"
    $address = Find -id address -kind Edit
    [LightningQaInput]::Focus($script:handle, $script:browser.Id)
    # UIA SetFocus alone may leave the keyboard with the page's native HWND.
    if (!(Get-Command MenuClientBounds -ErrorAction SilentlyContinue)) { . "$PSScriptRoot/menu.ps1" }
    $null = Await 'address in the foreground fixture window' {
        if (![LightningQaInput]::IsForeground($script:handle)) {
            [LightningQaInput]::Focus($script:handle, $script:browser.Id)
            return
        }
        $bounds = MenuClientBounds $address
        try {
            [LightningQaMenuBounds]::ClickClientPoint($script:handle, ($bounds.Left + $bounds.Width / 2), ($bounds.Top + $bounds.Height / 2))
            return $true
        } catch [System.Management.Automation.MethodInvocationException] {
            if ($_.Exception.InnerException.Message -notmatch 'outside the foreground test window') { throw }
        }
    }
    $hasFocus = {
        [LightningQaInput]::IsForeground($script:handle) -and
        [System.Windows.Automation.AutomationElement]::FocusedElement.Current.AutomationId -eq 'address'
    }
    for ($attempt = 0; $attempt -lt 3; $attempt++) {
        $address.SetFocus()
        $null = Await 'test window keyboard focus' $hasFocus
        $address.GetCurrentPattern($value).SetValue($baseUrl + $id)
        Start-Sleep -Milliseconds 250
        if ((Address) -eq ($baseUrl + $id)) { break }
    }
    $null = Await 'the fixture URL in the address bar' { (Address) -eq ($baseUrl + $id) }
    if (!(& $hasFocus)) { throw 'Address field lost focus before submission' }
    [System.Windows.Forms.SendKeys]::SendWait('{ENTER}')
}

function FindTab([int]$id) {
    $tab = Find -name "Lightning test $id" -kind Button
    if ($tab) { return $tab }
    Find -name ($baseUrl + $id) -kind Button
}

function Visit([int]$id, [int]$loads) {
    $null = Await "fixture document $id and $loads completed page loads" {
        (Address) -eq ($baseUrl + $id) -and $fixture.Loaded -ge $loads -and
        (Find -name "Lightning test $id" -kind Document)
    }
}

function OpenBrowser([switch]$First) {
    $launch = [Diagnostics.ProcessStartInfo]::new($exe)
    $launch.WorkingDirectory = $testRoot
    $launch.UseShellExecute = $false
    foreach ($key in @($launch.Environment.Keys)) {
        if ($key -match '^(WEBVIEW2|LIGHTNING|AXIOM)_') { $null = $launch.Environment.Remove($key) }
    }
    $launch.Environment['LIGHTNING_PROFILE'] = $profile
    if (!$UpdatesOnly -and !$UpgradeFixture) { $launch.Environment['LIGHTNING_NO_UPDATES'] = '1' }
    if ($First) { $launch.ArgumentList.Add($baseUrl + '1') }
    $script:browser = [Diagnostics.Process]::Start($launch)
    $script:handle = Await 'the isolated profile and its browser window' {
        $script:browser.Refresh()
        if ($script:browser.HasExited) { throw "Browser exited with code $($script:browser.ExitCode)" }
        $instance = Join-Path $profile 'instance.json'
        if ($script:browser.MainWindowHandle -ne [IntPtr]::Zero -and (Test-Path -LiteralPath $instance)) {
            $ready = Get-Content -Raw -LiteralPath $instance | ConvertFrom-Json
            if ($ready.ready -and $ready.pid -eq $script:browser.Id) { $script:browser.MainWindowHandle }
        }
    }
    $script:window = [System.Windows.Automation.AutomationElement]::FromHandle($script:handle)
    $null = Await 'the toolbar' { Find -id address -kind Edit }
}

function CloseBrowser {
    $script:stage = 'Gracefully close the browser'
    Act (Find -name 'Закрыть окно' -kind Button)
    if (!$script:browser.WaitForExit(10000) -or $script:browser.ExitCode -ne 0) {
        throw 'The test browser did not exit successfully'
    }
}

function Snapshot([string]$name, [IntPtr]$handle = $script:handle) {
    # The accessibility tree is ready before WebView2 presents its first frame.
    Start-Sleep -Milliseconds 250
    $oldDpi = [LightningWindow]::SetThreadDpiAwarenessContext([IntPtr](-4))
    try {
        $bounds = [LightningWindow]::Bounds($handle, $script:browser.Id)
        $bitmap = [Drawing.Bitmap]::new($bounds.Right, $bounds.Bottom)
        try {
            $graphics = [Drawing.Graphics]::FromImage($bitmap)
            try {
                $dc = $graphics.GetHdc()
                try { [LightningWindow]::Capture($handle, $script:browser.Id, $dc) }
                finally { $graphics.ReleaseHdc($dc) }
            } finally { $graphics.Dispose() }
            $bitmap.Save((Join-Path $resultDirectory "$name.png"), [Drawing.Imaging.ImageFormat]::Png)
        } finally { $bitmap.Dispose() }
    } finally {
        if ($oldDpi -ne [IntPtr]::Zero) { $null = [LightningWindow]::SetThreadDpiAwarenessContext($oldDpi) }
    }
}

function OpenSettingsTab([string]$entry = 'Настройки') {
    Act (Find -id menuButton -kind Button)
    $menu = Await 'the browser menu' { Find -id menu }
    Act (Await "the $entry menu entry" { Find -name $entry -kind Button -within $menu })
    $null = Await 'the active about:preferences tab' {
        (Address) -ceq 'about:preferences' -and (Find -name 'Закрыть вкладку «Настройки»' -kind Button)
    }
}

function CloseSettingsTab {
    Act (Find -name 'Закрыть вкладку «Настройки»' -kind Button)
    $null = Await 'the previous tab returns after settings close' {
        (Find -id address -kind Edit) -and (Address) -cne 'about:preferences' -and
        !(Find -name 'Закрыть вкладку «Настройки»' -kind Button)
    }
}

function OpenPlugins {
    OpenSettingsTab 'Плагины'
    $null = Await 'the plugin management panel' { Find -id install -kind Button }
}

function SelectManifest {
    Act (Find -id install -kind Button)
    $null = Await 'submit the manifest in the owned file picker' {
        $field = Find -id '1148'
        if ($field -and $field.Current.NativeWindowHandle -ne 0) {
            [LightningQaInput]::CompletePicker($script:handle, [IntPtr]$field.Current.NativeWindowHandle,
                $script:browser.Id, $manifest)
        }
    }
}

function PluginButton { Find -name 'Вкладки' -kind Button }

function ConfirmCount([int]$number, [string]$image) {
    Act (Await 'the enabled plugin toolbar button' { PluginButton })
    $null = Await "plugin toolbar notification for $number tabs" {
        ((ReadText (Find -id message)) -match "Вкладок в этом окне.*$number") -or
        ((ReadText (Find -name 'Axiom Lightning' -kind Document)) -match "Вкладок в этом окне.*$number")
    }
    Snapshot $image
}

function Pass([string]$message) {
    $result.steps.Add($message)
    Write-Host "PASS $message"
}

function CheckAppearance {
    OpenSettingsTab
    Act (Await 'the Appearance settings section' { Find -name 'Оформление' -kind Button })
    Act (Await 'Rail layout option' { Find -name 'Rail' -kind Button })
    Act (Find -name 'Светлая' -kind Button)
    CloseSettingsTab
    Act (Find -id menuButton -kind Button)
    $menu = Await 'the browser menu' { Find -id menu }
    Act (Await 'the new window menu entry' {
        Find -name 'Новое окно Ctrl + N' -kind Button -within $menu
    })
    $secondHandle = Await 'a new window of this test process' {
        foreach ($candidate in [LightningQaInput]::ProcessWindows($script:browser.Id)) {
            if ($candidate -eq $script:handle) { continue }
            $element = [System.Windows.Automation.AutomationElement]::FromHandle($candidate)
            if (Find -id query -kind Edit -within $element) { return $candidate }
        }
    }
    $second = [System.Windows.Automation.AutomationElement]::FromHandle($secondHandle)
    Snapshot '08-rail-light-new-window' $secondHandle
    Act (Find -name 'Закрыть окно' -kind Button -within $second)
    $null = Await 'the second window closes and the first stays open' {
        $remaining = [LightningQaInput]::ProcessWindows($script:browser.Id)
        $remaining -contains $script:handle -and $remaining -notcontains $secondHandle
    }
    Pass 'Open and close a second window with the selected Rail layout and light theme'
}

function OpenSearchSettings {
    OpenSettingsTab
    Act (Await 'the Search settings section' { Find -name 'Поиск' -kind Button })
}

function SwitchBrowserTab([string]$name, [string]$url) {
    $strip = Await 'the tab strip' { Find -id strip }
    Act (Await "the $name tab" { Find -name $name -kind Button -within $strip })
    $null = Await "the $name tab becomes active" { (Address) -ceq $url }
}

function ConfirmSingleSettingsTab {
    $script:stage = 'Reopening Settings keeps a single tab'
    $closeButtonName = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::NameProperty, 'Закрыть вкладку «Настройки»')
    $tabs = $script:window.FindAll($scope, $closeButtonName)
    if ($tabs.Count -ne 1) { throw "Found $($tabs.Count) settings tabs" }
}

function ConfirmSearchSelection([string]$engine, [string]$style) {
    $options = @('DuckDuckGo', 'Google', 'Яндекс', 'Bing', 'Классическая', 'Скруглённая', 'Минимальная')
    $null = Await "selected search engine $engine and style $style" {
        foreach ($name in $options) {
            $button = Find -name $name -kind Button
            $pattern = $null
            if (!$button -or !$button.TryGetCurrentPattern($toggle, [ref]$pattern)) { return $false }
            $expected = if ($name -in @($engine, $style)) { 'On' } else { 'Off' }
            if ($pattern.Current.ToggleState -ne $expected) { return $false }
        }
        return $true
    }
}

function ConfirmSavedSearch([string]$engine, [string]$style) {
    $script:stage = "Saved search engine $engine and style $style"
    $saved = Get-Content -Raw -LiteralPath (Join-Path $profile 'session.json') | ConvertFrom-Json
    if ($saved.search.engine -cne $engine -or $saved.search.style -cne $style) {
        throw "Unexpected session.json search settings: $($saved.search | ConvertTo-Json -Compress)"
    }
}

function ConfirmSearchEngineButtons([string]$engine) {
    $label = "Поисковая система — $engine"
    $null = Await "$engine shown in both search fields" {
        (Find -id addressEngine -name $label -kind Button) -and
        (Find -id queryEngine -name $label -kind Button)
    }
}

function SearchFieldValue([string]$inputId) {
    $field = Find -id $inputId -kind Edit
    if ($field) { $field.GetCurrentPattern($value).Current.Value }
}

function WriteSearchDraft([string]$inputId, [string]$draft) {
    $field = Await "the $inputId input" { Find -id $inputId -kind Edit }
    $field.SetFocus()
    $field.GetCurrentPattern($value).SetValue($draft)
    Start-Sleep -Milliseconds 250
    $null = Await "updated draft in the $inputId input" { (SearchFieldValue $inputId) -ceq $draft }
}

function SelectSearchEngine([string]$inputId, [string]$engine, [string]$image) {
    $buttonId = $inputId + 'Engine'
    $draft = 'Lightning QA draft'
    WriteSearchDraft $inputId $draft
    Act (Await "the $buttonId search engine button" { Find -id $buttonId -kind Button })
    $list = Await "the $buttonId search engine list" { Find -id engines }
    $option = Await "$engine in the $buttonId search engine list" {
        Find -name $engine -kind Button -within $list
    }
    Snapshot $image
    Act $option
    $null = Await "the $buttonId search engine list closes" { !(Find -id engines) }
    ConfirmSearchEngineButtons $engine
    $script:stage = "The $inputId draft survives engine selection"
    if ((SearchFieldValue $inputId) -cne $draft) { throw "Engine selection changed the $inputId draft" }
    WriteSearchDraft $inputId ''
}

function CheckSearch {
    OpenBrowser
    $null = Await 'the clean start page' { Find -id query -kind Edit }
    ConfirmSearchEngineButtons 'DuckDuckGo'
    SelectSearchEngine 'address' 'Google' '00-address-engine-list'
    SelectSearchEngine 'query' 'DuckDuckGo' '01-start-engine-list'
    Pass 'Choose an engine from either search field, update both buttons and preserve both unsent drafts'
    OpenSearchSettings
    ConfirmSearchSelection 'DuckDuckGo' 'Классическая'
    Snapshot '02-search-defaults'
    Pass 'Search settings show DuckDuckGo and the classic search style'
    SwitchBrowserTab 'Новая вкладка' ''
    $null = Await 'the original start page' { Find -id query -kind Edit }
    SwitchBrowserTab 'Настройки' 'about:preferences'
    ConfirmSearchSelection 'DuckDuckGo' 'Классическая'
    SwitchBrowserTab 'Новая вкладка' ''
    OpenSettingsTab
    ConfirmSingleSettingsTab
    ConfirmSearchSelection 'DuckDuckGo' 'Классическая'
    Pass 'Settings uses a single about:preferences tab and keeps the Search section when switching tabs'
    Act (Find -name 'Яндекс' -kind Button)
    Act (Find -name 'Скруглённая' -kind Button)
    ConfirmSearchSelection 'Яндекс' 'Скруглённая'
    Snapshot '03-search-yandex-rounded'
    CloseSettingsTab
    ConfirmSearchEngineButtons 'Яндекс'
    $null = Await 'the start page with the rounded search style' { Find -id query -kind Edit }
    Snapshot '04-start-rounded'
    CloseBrowser
    ConfirmSavedSearch 'yandex' 'rounded'
    OpenBrowser
    ConfirmSearchEngineButtons 'Яндекс'
    OpenSearchSettings
    ConfirmSearchSelection 'Яндекс' 'Скруглённая'
    Pass 'Yandex and the rounded search style survive a full restart in session.json and the UI'
    Act (Find -name 'Google' -kind Button)
    Act (Find -name 'Минимальная' -kind Button)
    ConfirmSearchSelection 'Google' 'Минимальная'
    Snapshot '05-search-google-minimal'
    CloseSettingsTab
    ConfirmSearchEngineButtons 'Google'
    $null = Await 'the start page with the minimal search style' { Find -id query -kind Edit }
    Snapshot '06-start-minimal'
    CloseBrowser
    ConfirmSavedSearch 'google' 'minimal'
    OpenBrowser
    ConfirmSearchEngineButtons 'Google'
    OpenSearchSettings
    ConfirmSearchSelection 'Google' 'Минимальная'
    Pass 'Google and the minimal search style replace the previous settings and survive a full restart'
    CloseBrowser
    OpenBrowser
    $null = Await 'restored local settings tab' { (Address) -ceq 'about:preferences' }
    ConfirmSingleSettingsTab
    ConfirmSearchSelection 'Google' 'Минимальная'
    Pass 'Restore the active settings tab and its Search section after closing the window'
    CloseSettingsTab
    CloseBrowser
}

function OpenUpdatesSettings {
    OpenSettingsTab
    Act (Await 'the Updates settings section' { Find -name 'Обновления' -kind Button })
    $null = Await 'the Updates settings checkbox' { Find -id autoUpdates -kind CheckBox }
}

function ConfirmAutomaticUpdates([bool]$enabled) {
    $expected = if ($enabled) { 'On' } else { 'Off' }
    $null = Await "automatic update checkbox is $expected" {
        $checkbox = Find -id autoUpdates -kind CheckBox
        $checkbox -and $checkbox.GetCurrentPattern($toggle).Current.ToggleState -eq $expected
    }
}

function ConfirmSavedAutomaticUpdates([bool]$enabled) {
    $script:stage = "Saved auto_updates is $enabled"
    $saved = Get-Content -Raw -LiteralPath (Join-Path $profile 'session.json') | ConvertFrom-Json
    if ($saved.auto_updates -isnot [bool] -or $saved.auto_updates -ne $enabled) {
        throw "Unexpected session.json auto_updates setting: $($saved.auto_updates)"
    }
}

function CheckUpdates {
    OpenBrowser
    OpenUpdatesSettings
    ConfirmAutomaticUpdates $true
    Pass 'The Updates section enables automatic checks by default'
    Act (Find -id autoUpdates -kind CheckBox)
    ConfirmAutomaticUpdates $false
    CloseSettingsTab
    CloseBrowser
    ConfirmSavedAutomaticUpdates $false
    OpenBrowser
    OpenUpdatesSettings
    ConfirmAutomaticUpdates $false
    Pass 'Disabling automatic checks survives a full restart in session.json and the UI'
    Act (Await 'the enabled Check for updates button' {
        $button = Find -id checkUpdates -kind Button
        if ($button -and $button.Current.IsEnabled) { $button }
    })
    $null = Await 'the current GitHub release status' {
        (ReadText (Find -id updateStatus)) -match 'Публичных релизов пока нет\.|Установлена актуальная версия\.'
    }
    Snapshot '00-updates-status'
    Pass 'A manual check with automatic checks disabled reports the current GitHub release status'
    Act (Find -id autoUpdates -kind CheckBox)
    ConfirmAutomaticUpdates $true
    CloseSettingsTab
    CloseBrowser
    ConfirmSavedAutomaticUpdates $true
    OpenBrowser
    OpenUpdatesSettings
    ConfirmAutomaticUpdates $true
    Pass 'Re-enabling automatic checks survives a full restart in session.json and the UI'
    CloseSettingsTab
    CloseBrowser
}

try {
    if ($UpgradeFixture) {
        if ($MsiFixture) {
            . "$PSScriptRoot/upgrade-msi.ps1"
            New-SetupFixture
        }
        . "$PSScriptRoot/upgrade.ps1"
        Test-LightningUpgrade
        $result.status = 'passed'
        return
    }
    if ($UpdatesOnly) {
        CheckUpdates
        $result.status = 'passed'
        return
    }
    if ($SearchOnly) {
        CheckSearch
        $result.status = 'passed'
        return
    }
    if ($MenuOnly) {
        . "$PSScriptRoot/menu.ps1"
        CheckMenus
        $result.status = 'passed'
        return
    }
    if ($MonitorOnly) {
        . "$PSScriptRoot/monitor.ps1"
        CheckMonitor
        $result.status = 'passed'
        return
    }
    if ($AdBlockOnly) {
        . "$PSScriptRoot/adblock.ps1"
        CheckAdBlock
        $result.status = 'passed'
        return
    }
    if ($AppearanceOnly) {
        OpenBrowser
        $null = Await 'the clean start page' { Find -id query -kind Edit }
        Snapshot '00-clean-start'
        CheckAppearance
        CloseBrowser
        $result.status = 'passed'
        return
    }
    OpenBrowser -First
    Visit 1 1
    if (!(Find -name 'Lightning test 1' -kind Button)) {
        $result.title_observation = 'The startup tab displays its URL while the WebView exposes the correct document title.'
    }
    $fixture.Reset()
    Navigate 2
    Visit 2 1
    Act (Find -name 'Назад' -kind Button)
    $null = Await 'back to fixture page 1' { (Address) -eq ($baseUrl + '1') }
    Act (Find -name 'Вперёд' -kind Button)
    $null = Await 'forward to fixture page 2' { (Address) -eq ($baseUrl + '2') }
    $fixture.Reset()
    Act (Find -id reload -kind Button)
    Visit 2 1
    Pass 'CLI URL, address bar, back, forward and reload'
    Act (Find -name 'Новая вкладка' -kind Button)
    $null = Await 'second tab' { Find -name 'Закрыть вкладку «Новая вкладка»' -kind Button }
    Snapshot '00-start'
    Navigate 3
    Visit 3 2
    Act (FindTab 2)
    $null = Await 'first tab activated' { (Address) -eq ($baseUrl + '2') }
    Act (FindTab 3)
    Visit 3 2
    Snapshot '01-navigation'
    Pass 'Open and switch between two loaded tabs'
    OpenPlugins
    SelectManifest
    $null = Await 'the installed disabled tab-counter' { Find -name 'Отключён' -kind Text }
    if (!(Find -name 'Счётчик вкладок') -or (PluginButton)) { throw 'Installation state is incorrect' }
    Pass 'Install local JSON and keep the plugin disabled'
    Act (Find -name 'Включить' -kind Button)
    $null = Await 'the permission confirmation button' { Find -id accept -kind Button }
    $permissions = ReadText (Find -name 'Axiom Lightning' -kind Document)
    foreach ($permission in @('Добавлять кнопки на панель браузера', 'Показывать уведомления в браузере',
        'Отображать метку на кнопке', 'Получать число вкладок в текущем окне')) {
        if ($permissions -notlike "*$permission*") { throw "Permission is missing: $permission" }
    }
    Snapshot '02-plugin-permissions'
    Act (Find -id accept -kind Button)
    $null = Await 'the active tab-counter' { Find -name 'Активен' -kind Text }
    CloseSettingsTab
    ConfirmCount 2 '03-plugin-badge'
    Pass 'Grant all four permissions and confirm the toolbar reports two tabs'
    Act (Find -name 'Новая вкладка' -kind Button)
    $null = Await 'third tab' { Find -name 'Закрыть вкладку «Новая вкладка»' -kind Button }
    ConfirmCount 3 '04-badge-after-new-tab'
    Act (Find -name 'Закрыть вкладку «Новая вкладка»' -kind Button)
    $null = Await 'third tab closed' { !(Find -name 'Закрыть вкладку «Новая вкладка»' -kind Button) }
    ConfirmCount 2 '05-badge-after-close'
    Act (FindTab 3)
    Visit 3 2
    Pass 'Tab count follows tab creation and close'
    CloseBrowser
    $saved = Get-Content -Raw -LiteralPath (Join-Path $profile 'session.json') | ConvertFrom-Json
    if ($saved.tabs.Count -ne 2 -or $saved.windows[0].active -ne 1 -or
        $saved.tabs[0].url -ne ($baseUrl + '2') -or $saved.tabs[1].url -ne ($baseUrl + '3')) {
        throw 'Saved session did not contain the two expected tabs and active selection'
    }
    $fixture.Reset()
    OpenBrowser
    Visit 3 1
    $null = Await 'two restored tabs and the enabled plugin toolbar button' {
        (FindTab 2) -and (PluginButton)
    }
    ConfirmCount 2 '06-restored-session'
    Act (FindTab 2)
    Visit 2 2
    Pass 'Restore both tabs, active selection and enabled plugin after a full restart'
    OpenPlugins
    Act (Find -name 'Отключить' -kind Button)
    $null = Await 'disabled plugin' { Find -name 'Отключён' -kind Text }
    CloseSettingsTab
    if (PluginButton) { throw 'Plugin button remains after disabling' }
    OpenPlugins
    Act (Find -name 'Удалить' -kind Button)
    $null = Await 'the removal confirmation' { Find -name 'Подтвердить удаление' -id accept -kind Button }
    Act (Find -id accept -kind Button)
    $null = Await 'empty plugin list' { Find -name 'Локальные плагины не установлены' -kind Text }
    Snapshot '07-plugin-removed'
    CloseSettingsTab
    CloseBrowser
    OpenBrowser
    OpenPlugins
    $null = Await 'empty plugin list after restart' { Find -name 'Локальные плагины не установлены' -kind Text }
    CloseSettingsTab
    if (PluginButton) { throw 'Plugin button reappeared after restarting' }
    Pass 'Disable and remove the plugin, then verify removal after a full restart'
    if ($Appearance) { CheckAppearance }
    CloseBrowser
    $result.status = 'passed'
} catch {
    $result.status = 'failed'
    $result.failure = "$($script:stage): $_"
    if ($script:browser -and !$script:browser.HasExited -and $script:handle -ne [IntPtr]::Zero -and
        ![LightningQaInput]::OwnedWindows($script:handle).Count) {
        try { Snapshot 'failure' } catch { Write-Warning "Screenshot failed: $_" }
        try {
            foreach ($node in $script:window.FindAll($scope, $all)) {
                $p = $node.Current
                if ($p.ControlType.ProgrammaticName -in @('ControlType.Button','ControlType.Document','ControlType.Edit') -or $p.AutomationId) {
                    "$($p.ControlType.ProgrammaticName) | $($p.AutomationId) | $($p.Name)"
                }
            }
        } catch { Write-Warning "UI diagnostics failed: $_" }
    }
    throw
} finally {
    if ($script:browser -and !$script:browser.HasExited) {
        $null = $script:browser.CloseMainWindow()
        if (!$script:browser.WaitForExit(3000)) { $script:browser.Kill($true) }
    }
    if ($MsiFixture) { Remove-FixtureProducts }
    if ($fixture) { $fixture.Dispose() }
    $result | ConvertTo-Json -Depth 6 | Set-Content -Encoding utf8NoBOM -LiteralPath (Join-Path $resultDirectory 'result.json')
}
