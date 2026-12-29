#requires -Version 7.4
param([ValidateSet('rhythm','plugin-template','tab-counter')][string]$Example='rhythm',
      [ValidatePattern('^[a-zA-Z0-9_-]+$')][string]$Run='sdk-trial',[string]$Binary)
$ErrorActionPreference='Stop'
$lightning=Split-Path -Parent $PSScriptRoot
if (!$Binary) { $Binary="$lightning/target/release/axiom-lightning.exe" }
$exe=(Get-Item -LiteralPath $Binary).FullName
$manifest=(Get-Item -LiteralPath "$lightning/sdk/$Example.json").FullName
$raw=Get-Content -LiteralPath $manifest -Raw
if (!(Test-Json -Json $raw -SchemaFile "$lightning/sdk/manifest.schema.json")) {throw 'Schema error'}
$plugin=$raw | ConvertFrom-Json
$testRoot=(New-Item -ItemType Directory -Path "$lightning/target/test-sdk-$([guid]::NewGuid().ToString('N'))").FullName
$profile=Join-Path $testRoot 'profile'
$resultDirectory=(New-Item -ItemType Directory -Force -Path "$PSScriptRoot/$Run").FullName
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes, System.Drawing.Common
Add-Type -Path "$PSScriptRoot/Window.cs","$PSScriptRoot/UiHarness.cs"
$parseErrors=$null
$ast=[System.Management.Automation.Language.Parser]::ParseFile("$PSScriptRoot/smoke.ps1",[ref]$null,[ref]$parseErrors)
if ($parseErrors) { throw $parseErrors }
$helpers=$ast.EndBlock.Statements | Where-Object { $_ -is [System.Management.Automation.Language.FunctionDefinitionAst] }
. ([scriptblock]::Create(($helpers.Extent.Text -join [Environment]::NewLine)))
$scope=[System.Windows.Automation.TreeScope]::Descendants
$all=[System.Windows.Automation.Condition]::TrueCondition
$invoke=[System.Windows.Automation.InvokePattern]::Pattern
$expand=[System.Windows.Automation.ExpandCollapsePattern]::Pattern
$toggle=[System.Windows.Automation.TogglePattern]::Pattern
$value=[System.Windows.Automation.ValuePattern]::Pattern
$textPattern=[System.Windows.Automation.TextPattern]::Pattern
$result=[ordered]@{ binary_sha256=(Get-FileHash $exe).Hash; manifest_sha256=(Get-FileHash $manifest).Hash; steps=[Collections.Generic.List[string]]::new();status='failed' }
$rights=@{ 'ui.toolbar'='Добавлять кнопки на панель браузера'; 'ui.toast'='Показывать уведомления в браузере'; 'ui.badge'='Отображать метку на кнопке'; 'tabs.count'='Получать число вкладок в текущем окне' }

function Check-Buttons([int]$count) {
    foreach ($b in $plugin.ui.toolbar) {
        $cmd=$plugin.commands | Where-Object id -CEQ $b.command
        $button=Await "toolbar $($b.label)" { Find -name $b.label -kind Button }
        $text=$cmd.text
        if ($cmd.action -ceq 'toast_count') { $text+=" — $count" }
        # WebView2 exposes the button's accessible label without its visual badge.
        # Keep captures for visual comparison of the badge across counts.
        if ($plugin.events.command -ccontains $b.command) {
            Snapshot "badge-$count" $script:window.Current.NativeWindowHandle
        }
        Act $button
        $null=Await "toast $text" {
            (ReadText (Find -id message)) -cmatch [regex]::Escape($text) -or
                (ReadText (Find -name 'Axiom Lightning' -kind Document)) -cmatch [regex]::Escape($text)
        }
    }
}
function Check-Absent {
    foreach ($b in $plugin.ui.toolbar) {
        if (Find -name $b.label -kind Button) { throw "Unexpected toolbar button $($b.label)" }
    }
}
try {
    OpenBrowser
    OpenPlugins
    SelectManifest
    $null=Await 'new disabled plugin' { (Find -name $plugin.name) -and (Find -name 'Отключён' -kind Text) }
    Check-Absent
    Pass 'Native picker installed the manifest disabled'
    Act (Find -name 'Включить' -kind Button)
    $null=Await 'permission dialog' { Find -id accept -kind Button }
    $details=ReadText (Find -name 'Axiom Lightning' -kind Document)
    foreach ($p in $rights.Keys) {
        if ($details.Contains($rights[$p]) -ne ($plugin.permissions -ccontains $p)) {throw "Wrong permission $p"}
    }
    Act (Find -name 'Отмена' -kind Button -within (Find -id confirm))
    $null=Await 'cancel leaves the plugin disabled' { Find -name 'Отключён' -kind Text }
    Check-Absent
    Act (Find -name 'Включить' -kind Button)
    Act (Await 'confirm grant' { Find -id accept -kind Button })
    $null=Await 'active state' { Find -name 'Активен' -kind Text }
    CloseSettingsTab
    Pass 'Consent matches the manifest and cancellation keeps it disabled'
    Check-Buttons 1
    Act (Find -id menuButton -kind Button)
    $menu=Await 'new tab menu' { Find -id menu }
    Act (Find -name 'Новая вкладка Ctrl + T' -kind Button -within $menu)
    $null=Await 'two tabs' {
        $condition=[System.Windows.Automation.PropertyCondition]::new(
            [System.Windows.Automation.AutomationElement]::NameProperty,'Закрыть вкладку «Новая вкладка»')
        $script:window.FindAll($scope,$condition).Count -eq 2
    }
    Check-Buttons 2
    Snapshot 'active'
    Act (Find -id menuButton -kind Button)
    $menu=Await 'menu' { Find -id menu }
    Act (Find -name 'Новое окно Ctrl + N' -kind Button -within $menu)
    $first=$script:window
    $second=Await 'new isolated window' {
        foreach ($candidate in [LightningQaInput]::ProcessWindows($script:browser.Id)) {
            if ($candidate -eq $script:handle) { continue }
            $node=[System.Windows.Automation.AutomationElement]::FromHandle($candidate)
            if (Find -id query -kind Edit -within $node) { return $node }
        }
    }
    $script:window=$second
    Check-Buttons 1
    Act (Find -name 'Закрыть окно' -kind Button)
    $script:window=$first
    Check-Buttons 2
    Act (Find -name 'Закрыть вкладку «Новая вкладка»' -kind Button)
    $null=Await 'one remaining tab' {
        $condition=[System.Windows.Automation.PropertyCondition]::new(
            [System.Windows.Automation.AutomationElement]::NameProperty,'Закрыть вкладку «Новая вкладка»')
        $script:window.FindAll($scope,$condition).Count -eq 1
    }
    Check-Buttons 1
    Pass 'Verified actions across tab changes and two windows, captured requested badges for review'
    OpenPlugins
    Act (Find -name 'Выгрузить' -kind Button)
    $null=Await 'temporary unload' { Find -name 'Выгружен до перезапуска' -kind Text }
    CloseSettingsTab
    Check-Absent
    CloseBrowser
    OpenBrowser
    Check-Buttons 1
    Pass 'Unload removes buttons until restart'
    OpenPlugins
    Act (Find -name 'Отключить' -kind Button)
    $null=Await 'disabled' { Find -name 'Отключён' -kind Text }
    CloseSettingsTab
    CloseBrowser
    OpenBrowser
    Check-Absent
    OpenPlugins
    $null=Await 'still disabled' { Find -name 'Отключён' -kind Text }
    Act (Find -name 'Удалить' -kind Button)
    Act (Await 'remove confirmation' { Find -id accept -name 'Подтвердить удаление' -kind Button })
    $null=Await 'removed' { Find -name 'Локальные плагины не установлены' -kind Text }
    CloseSettingsTab
    Check-Absent
    CloseBrowser
    Pass 'Disable persists across restart and removal clears the registry'
    $result.status='passed'
} catch {
    $result.failure="$script:stage $_"
    if ($browser -and !$browser.HasExited) {try { Snapshot 'failure' } catch {}}
    throw
} finally {
    if ($browser -and !$browser.HasExited) {
        $null=$browser.CloseMainWindow()
        if (!$browser.WaitForExit(3500)) { $browser.Kill($true) }
    }
    $result | ConvertTo-Json | Set-Content -LiteralPath "$resultDirectory/result.json" -Encoding utf8NoBOM
}
