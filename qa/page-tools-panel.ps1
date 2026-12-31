#requires -Version 7.4
# Isolated native WebView2 Page Tools panel acceptance; no external service actions.
param([string]$Binary, [ValidatePattern('^[a-zA-Z0-9_-]+$')][string]$Run = 'page-tools-panel')
$ErrorActionPreference = 'Stop'
$lightning = Split-Path -Parent $PSScriptRoot
if (!$Binary) { $Binary = Join-Path $lightning 'target/release/axiom-lightning.exe' }
$exe = (Get-Item -LiteralPath $Binary).FullName
$testRoot = (New-Item -ItemType Directory -Path "$lightning/target/tools-panel-$([Guid]::NewGuid().ToString('N'))").FullName
$profile = (New-Item -ItemType Directory -Path "$testRoot/profile").FullName
$downloads = (New-Item -ItemType Directory -Path "$testRoot/downloads").FullName
$resultDirectory = (New-Item -ItemType Directory -Force -Path "$PSScriptRoot/$Run").FullName
$result = [ordered]@{binary_sha256=(Get-FileHash -LiteralPath $exe).Hash; profile=$profile; steps=[Collections.Generic.List[string]]::new(); status='failed'}
$script:browser = $null
$script:handle = [IntPtr]::Zero
$script:window = $null
$script:stage = 'Initialize isolated Page Tools fixture'
$fixture = $null
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes, System.Drawing.Common
Add-Type -Path "$PSScriptRoot/Window.cs"

# Reuse the existing loopback fixture class and selected UI helpers only.
# Do not execute either original script's main scenario.
$errors = $null
$ast = [System.Management.Automation.Language.Parser]::ParseFile("$PSScriptRoot/tools-v2.ps1",[ref]$null,[ref]$errors)
if ($errors) { throw 'Cannot parse Tools fixture' }
$definition = @($ast.EndBlock.Statements | Where-Object { $_.Extent.Text -match '^Add-Type -TypeDefinition' })
if ($definition.Count -ne 1) { throw 'Expected exactly one fixture definition' }
. ([scriptblock]::Create($definition[0].Extent.Text))
$smoke = [System.Management.Automation.Language.Parser]::ParseFile("$PSScriptRoot/smoke.ps1",[ref]$null,[ref]$errors)
if ($errors) { throw 'Cannot parse UI helpers' }
$names = 'Await','Find','Act','ReadText','Address','Snapshot','OpenSettingsTab','CloseSettingsTab'
$helpers = @($smoke.EndBlock.Statements | Where-Object {
    $_ -is [System.Management.Automation.Language.FunctionDefinitionAst] -and $_.Name -in $names
})
if ($helpers.Count -ne $names.Count) { throw 'Missing UI helper' }
. ([scriptblock]::Create(($helpers.Extent.Text -join [Environment]::NewLine)))
$scope = [System.Windows.Automation.TreeScope]::Descendants
$all = [System.Windows.Automation.Condition]::TrueCondition
$invoke = [System.Windows.Automation.InvokePattern]::Pattern
$expand = [System.Windows.Automation.ExpandCollapsePattern]::Pattern
$toggle = [System.Windows.Automation.TogglePattern]::Pattern
$value = [System.Windows.Automation.ValuePattern]::Pattern
$textPattern = [System.Windows.Automation.TextPattern]::Pattern
$pageTools = @('translate','read','dark','pip','gemini','lens','capture')
function Pass([string]$label) {
    $result.steps.Add($label)
    Write-Host "PASS $label"
}
function Toggle-State($box) {
    if ($box) { [string]$box.GetCurrentPattern($toggle).Current.ToggleState }
}
function Persisted([string]$id,[bool]$enabled) {
    $file = Join-Path $profile 'library.json'
    if (!(Test-Path -LiteralPath $file)) { return !$enabled }
    try { $data = Get-Content -Raw -LiteralPath $file | ConvertFrom-Json }
    catch { return $false }
    ($data.tools -contains $id) -eq $enabled
}
function Open-Tools {
    Act (Await 'Page Tools toolbar accessible' {Find -id toolsButton -kind Button})
    $null = Await 'Page Tools popup' {Find -id toolsPanel}
}
function Confirm-Menu([string]$on = '') {
    foreach ($id in $pageTools) {
        $box = Await "menu checkbox $id" {Find -id "toolMenuToggle-$id" -kind CheckBox}
        $action = Await "menu action $id" {Find -id "tool-$id" -kind Button}
        $enabled = $on -ceq $id
        $goal = if ($enabled) {'On'} else {'Off'}
        if ((Toggle-State $box) -ne $goal -or !$box.Current.IsEnabled -or $action.Current.IsEnabled -ne $enabled) {
            throw "Unexpected menu state for $id (expected $goal)"
        }
    }
    $panel = Find -id toolsPanel
    $ids = @($panel.FindAll($scope,$all) | ForEach-Object {$_.Current.AutomationId} | Where-Object {$_ -like 'toolMenuToggle-*'})
    if (($ids | Sort-Object -Unique).Count -ne $pageTools.Count -or (Find -id toolMenuToggle-dns)) {
        throw 'Expected exactly seven page tools and no DNS row'
    }
}
function Set-Menu([string]$id,[bool]$enabled) {
    $box = Await "enabled menu switch $id" {
        $item=Find -id "toolMenuToggle-$id" -kind CheckBox
        if ($item -and $item.Current.IsEnabled) { $item }
    }
    $goal=if($enabled){'On'}else{'Off'}
    if ((Toggle-State $box) -ne $goal) {Act $box}
    $null=Await "menu switch persisted ($id=$enabled) without closing popup" {
        $current=Find -id "toolMenuToggle-$id" -kind CheckBox
        $action=Find -id "tool-$id" -kind Button
        (Find -id toolsPanel) -and $current -and $current.Current.IsEnabled -and
        (Toggle-State $current) -eq $goal -and (Persisted $id $enabled) -and
        $action -and $action.Current.IsEnabled -eq $enabled
    }
}
try {
    $fixture = [ToolsFixture]::new()
    $pageUrl = "http://127.0.0.1:$($fixture.Port)/page"
    $launch = [Diagnostics.ProcessStartInfo]::new($exe)
    $launch.WorkingDirectory = $testRoot
    $launch.UseShellExecute = $false
    foreach ($key in @($launch.Environment.Keys)) {
        if ($key -match '^(WEBVIEW2|LIGHTNING|AXIOM)_') { $null=$launch.Environment.Remove($key) }
    }
    $launch.Environment['LIGHTNING_PROFILE'] = $profile
    $launch.Environment['LIGHTNING_TEST_DOWNLOADS'] = $downloads
    $launch.Environment['LIGHTNING_TEST_DESKTOP'] = '1'
    $launch.Environment['LIGHTNING_NO_UPDATES'] = '1'
    $launch.ArgumentList.Add($pageUrl)
    $script:browser = [Diagnostics.Process]::Start($launch)
    $script:handle = Await 'owned window and fresh profile metadata' {
        $browser.Refresh()
        if ($browser.HasExited) {throw "Test browser exited with $($browser.ExitCode)"}
        if ($browser.MainWindowHandle -ne [IntPtr]::Zero -and (Test-Path -LiteralPath "$profile/instance.json")) {
            $meta = Get-Content -Raw -LiteralPath "$profile/instance.json" | ConvertFrom-Json
            if ($meta.ready -and $meta.pid -eq $browser.Id) {$browser.MainWindowHandle}
        }
    }
    $script:window = [System.Windows.Automation.AutomationElement]::FromHandle($handle)
    $null = Await 'local synthetic document' {(Address) -ceq $pageUrl -and (Find -name 'Lightning tools fixture' -kind Document)}
    Open-Tools
    Confirm-Menu
    Snapshot '01-all-off'
    Pass 'All seven switches visible and OFF in a clean profile; all actions unavailable; toolbar still reachable'

    Set-Menu 'dark' $true
    Confirm-Menu 'dark'
    Snapshot '02-dark-enabled'
    Pass 'Enabling dark directly in menu persists state, synchronizes action, and keeps menu open'

    Act (Await 'open plugin settings from menu' {Find -id manageTools -kind Button})
    $null = Await 'plugin settings' {Find -id toolToggle-dark -kind CheckBox}
    $box = Find -id toolToggle-dark -kind CheckBox
    if ((Toggle-State $box) -ne 'On') {throw 'Settings did not mirror the menu'}
    Act $box
    $null = Await 'settings disable persists' {
        (Toggle-State (Find -id toolToggle-dark -kind CheckBox)) -eq 'Off' -and (Persisted 'dark' $false)
    }
    CloseSettingsTab
    $null = Await 'dark effect removed and fixture unchanged' {
        (Address) -ceq $pageUrl -and (Find -name 'Normal bright page' -kind Text)
    }
    Open-Tools
    Confirm-Menu
    Pass 'Settings mirror menu ON; disabling there clears the menu state and restores the local page'

    # Read is local, and we only flip availability, never invoke any tool or
    # enter a network service. Verify the direct OFF path still works.
    Set-Menu 'read' $true
    Confirm-Menu 'read'
    Set-Menu 'read' $false
    Confirm-Menu
    Act (Find -id closeTools -kind Button)
    $null = Await 'original local page remains active' {(Address) -ceq $pageUrl -and (Find -name 'Lightning tools fixture' -kind Document)}
    Open-Tools
    Confirm-Menu
    Snapshot '03-all-off-restored'
    Pass 'Direct ON/OFF does not navigate or invoke page actions; all-off menu remains accessible'
    $result.status='passed'
} catch {
    $result.failure="$script:stage : $_"
    if ($browser -and !$browser.HasExited -and $handle -ne [IntPtr]::Zero) {try {Snapshot 'failure'} catch {}}
    throw
} finally {
    if ($browser -and !$browser.HasExited) {
        try {
            $null=$browser.CloseMainWindow()
            if (!$browser.WaitForExit(3500)) {$browser.Kill($true)}
        } catch {}
    }
    if ($fixture) {$fixture.Dispose()}
    $result | ConvertTo-Json -Depth 8 | Set-Content -LiteralPath "$resultDirectory/result.json" -Encoding utf8NoBOM
}
