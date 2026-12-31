#requires -Version 7.2
param(
    [ValidatePattern('^[a-zA-Z0-9_-]+$')][string]$Run = 'profiles-ui',
    [string]$Binary
)

$ErrorActionPreference = 'Stop'
$lightning = Split-Path -Parent $PSScriptRoot
if (!$Binary) { $Binary = Join-Path $lightning 'target/release/axiom-lightning.exe' }
$exe = (Get-Item -LiteralPath $Binary).FullName
$testRoot = (New-Item -ItemType Directory -Path "$lightning/target/profile-qa-$([guid]::NewGuid().ToString('N'))").FullName
$profile = (New-Item -ItemType Directory -Path "$testRoot/profile").FullName
$resultDirectory = (New-Item -ItemType Directory -Force -Path "$PSScriptRoot/$Run").FullName
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes, System.Windows.Forms, System.Drawing.Common
Add-Type -Path "$PSScriptRoot/Window.cs", "$PSScriptRoot/UiHarness.cs", "$lightning/bench/Fixture.cs"

# Reuse only the UIA functions. smoke.ps1 itself is a separate executable test.
$parseErrors = $null
$smoke = [System.Management.Automation.Language.Parser]::ParseFile("$PSScriptRoot/smoke.ps1", [ref]$null, [ref]$parseErrors)
if ($parseErrors) { throw "Cannot parse smoke.ps1: $parseErrors" }
$names = 'Await', 'Find', 'Act', 'Address', 'Visit', 'Snapshot', 'Pass'
$shared = @($smoke.EndBlock.Statements | Where-Object {
    $_ -is [System.Management.Automation.Language.FunctionDefinitionAst] -and $_.Name -in $names
})
if ($shared.Count -ne $names.Count) { throw 'Missing shared UI Automation functions' }
. ([scriptblock]::Create(($shared.Extent.Text -join "`n")))

$scope = [System.Windows.Automation.TreeScope]::Descendants
$invoke = [System.Windows.Automation.InvokePattern]::Pattern
$expand = [System.Windows.Automation.ExpandCollapsePattern]::Pattern
$toggle = [System.Windows.Automation.TogglePattern]::Pattern
$value = [System.Windows.Automation.ValuePattern]::Pattern
$script:stage = 'Start'
$script:browser = $null
$script:window = $null
$script:handle = [IntPtr]::Zero
$processes = [Collections.Generic.List[Diagnostics.Process]]::new()
$result = [ordered]@{
    binary_sha256 = (Get-FileHash -LiteralPath $exe).Hash
    automation = 'Windows UI Automation'
    steps = [Collections.Generic.List[string]]::new()
}

function Start-TestBrowser([string[]]$Arguments = @()) {
    $launch = [Diagnostics.ProcessStartInfo]::new($exe)
    $launch.WorkingDirectory = $testRoot
    $launch.UseShellExecute = $false
    foreach ($key in @($launch.Environment.Keys)) {
        if ($key -match '^(WEBVIEW2|LIGHTNING|AXIOM)_') { $null = $launch.Environment.Remove($key) }
    }
    $launch.Environment['LIGHTNING_PROFILE'] = $profile
    $launch.Environment['LIGHTNING_NO_UPDATES'] = '1'
    foreach ($argument in $Arguments) { $launch.ArgumentList.Add($argument) }
    $process = [Diagnostics.Process]::Start($launch)
    $processes.Add($process)
    return $process
}
function Select-TestWindow([Diagnostics.Process]$Process, [string]$Id, [string]$Name) {
    $script:browser = $Process
    $script:handle = [IntPtr]::Zero
    $script:handle = Await "window with $Id $Name (PID $($Process.Id))" {
        if ($Process.HasExited) { throw "Test browser exited $($Process.ExitCode)" }
        foreach ($candidate in [LightningQaInput]::ProcessWindows($Process.Id)) {
            $element = [System.Windows.Automation.AutomationElement]::FromHandle($candidate)
            if (Find -id $Id -name $Name -kind Button -within $element) { return $candidate }
        }
    }
    $script:window = [System.Windows.Automation.AutomationElement]::FromHandle($script:handle)
}
function Wait-TestExit([Diagnostics.Process]$Process, [string]$Description) {
    $script:stage = "Wait for $Description (PID $($Process.Id))"
    $timer = [Diagnostics.Stopwatch]::StartNew()
    # Keep pumping the UI Automation client's STA while WebView2 closes.
    while (!$Process.WaitForExit(100) -and $timer.Elapsed.TotalSeconds -lt 15) {
        [Windows.Forms.Application]::DoEvents()
    }
    if (!$Process.HasExited) {
        throw "Browser PID $($Process.Id) is still running after 15 seconds"
    }
    if ($Process.ExitCode -ne 0) {
        throw "Browser PID $($Process.Id) exited with code $($Process.ExitCode)"
    }
}
. "$PSScriptRoot/menu.ps1"
function Invoke-ProfileControl($button) {
    # Native UIA Invoke can leave a focus ring without toggling a checkbox
    # during activation. Click the actual control, scoped to this PID/HWND.
    [LightningQaInput]::Focus($script:handle, $script:browser.Id)
    if (![LightningQaInput]::IsForeground($script:handle)) {
        # A desktop that is busy elsewhere must not receive global input.
        if ($button.Current.AutomationId -eq 'ask') {
            $button.GetCurrentPattern($toggle).Toggle()
        } else {
            Act $button
        }
        return
    }
    $bounds = MenuClientBounds $button
    [LightningQaMenuBounds]::ClickClientPoint($script:handle, ($bounds.Left + $bounds.Width / 2), ($bounds.Top + $bounds.Height / 2))
}
function Close-TestWindow {
    $button = Await 'visible close button' {
        $candidate = Find -name 'Закрыть окно' -kind Button
        if ($candidate -and $candidate.Current.IsEnabled -and !$candidate.Current.IsOffscreen) { $candidate }
    }
    Invoke-ProfileControl $button
    Wait-TestExit $script:browser 'the selected window to close'
}

try {
    $fixture = [LightningTestSite]::new()
    $baseUrl = "http://127.0.0.1:$($fixture.Port)/page/"
    $workId = [guid]::NewGuid().ToString('N')
    $work = "$profile/profiles/$workId"
    @{Работа=$workId} | ConvertTo-Json | Set-Content -LiteralPath "$profile/profiles.json" -Encoding utf8NoBOM
    @{tabs=@(@{url=$baseUrl+'1'})} | ConvertTo-Json -Depth 4 |
        Set-Content -LiteralPath "$profile/session.json" -Encoding utf8NoBOM
    $original = (Get-FileHash -LiteralPath "$profile/session.json").Hash
    $owner = Start-TestBrowser -Arguments @(($baseUrl + '2'))
    Select-TestWindow $owner 'profile-1' 'Работа'
    $null = Await 'default, create and private actions' {
        (Find -id profile-0 -name 'Основной') -and (Find -id add) -and (Find -id private)
    }
    Snapshot 'chooser'
    if ($fixture.Loaded -or (Test-Path -LiteralPath "$profile/instance.lock") -or
        (Test-Path -LiteralPath "$profile/webview") -or (Test-Path -LiteralPath $work)) {
        throw 'Profile content was opened before selection'
    }
    Pass 'Choose before restoring any profile content'

    $ask = Find -id ask -kind CheckBox
    if ($ask.GetCurrentPattern($toggle).Current.ToggleState -ne 'On') { throw 'Chooser must default to enabled' }
    Invoke-ProfileControl $ask
    $null = Await 'opt out' { $ask.GetCurrentPattern($toggle).Current.ToggleState -eq 'Off' }
    Act (Find -id profile-1 -kind Button)
    Select-TestWindow $owner 'profileButton' 'Профиль · Работа'
    Visit 2 1
    if (1 -in $fixture.LoadedIds) { throw 'Default session leaked into the chosen profile' }
    Pass 'Select another profile and carry the launch URL to it'

    Act (Find -name 'Свернуть' -kind Button)
    $null = Await 'owner hidden in notification area' { ![LightningWindow]::IsWindowVisible($script:handle) }
    $repeat = Start-TestBrowser -Arguments @('javascript:void(0)', 'file:///invalid', ($baseUrl + '3'))
    Wait-TestExit $repeat 'relaunch with a URL to hand off'
    $null = Await 'same window restored from notification area' { [LightningWindow]::IsWindowVisible($script:handle) }
    $result.foreground_after_restore = [LightningQaInput]::IsForeground($script:handle)
    Visit 3 2
    $null = Await 'previous tab retained' { Find -kind Button -name 'Lightning test 2' }
    $instance = Get-Content -Raw -LiteralPath "$work/instance.json" | ConvertFrom-Json
    if ($instance.pid -ne $owner.Id) { throw 'Relaunch took the profile lock from the owner' }
    Pass 'Restore the same tray window and open a safe URL in a new tab'

    $repeat = Start-TestBrowser -Arguments @('--profile-id', $workId)
    Wait-TestExit $repeat 'relaunch without URLs'
    if ((Address) -ne ($baseUrl + '3')) { throw 'Relaunch without links changed the active page' }
    Close-TestWindow
    $saved = Get-Content -Raw -LiteralPath "$work/session.json" | ConvertFrom-Json
    if ($saved.tabs.Count -ne 2 -or $saved.tabs[0].url -ne ($baseUrl + '2') -or
        $saved.tabs[1].url -ne ($baseUrl + '3')) { throw 'Wrong tabs after relaunch' }
    Pass 'No extra tab for an empty relaunch or unsupported schemes'

    # Loaded counts unique page IDs. Require a fresh callback on restore.
    $fixture.Reset()
    $a = Start-TestBrowser
    $b = Start-TestBrowser
    $winner = Await 'one owner after two simultaneous starts' {
        if (Test-Path -LiteralPath "$work/instance.json") {
            $instance = Get-Content -Raw -LiteralPath "$work/instance.json" | ConvertFrom-Json
            if ($instance.pid -eq $a.Id) { return $a }
            if ($instance.pid -eq $b.Id) { return $b }
        }
    }
    Select-TestWindow $winner 'profileButton' 'Профиль · Работа'
    $loser = if ($winner.Id -eq $a.Id) { $b } else { $a }
    Wait-TestExit $loser 'the simultaneous launch to hand off'
    Visit 3 1
    Close-TestWindow
    Pass 'Remember the chosen profile and serialize simultaneous starts'

    $chooser = Start-TestBrowser -Arguments @('--profile-chooser')
    Select-TestWindow $chooser 'profile-1' 'Работа'
    $ask = Find -id ask -kind CheckBox
    if ($ask.GetCurrentPattern($toggle).Current.ToggleState -ne 'Off') { throw 'Lost opt-out state' }
    Invoke-ProfileControl $ask
    $null = Await 'opt back in' { $ask.GetCurrentPattern($toggle).Current.ToggleState -eq 'On' }
    Act (Find -id add)
    $field = Await 'profile name' { Find -id name -kind Edit }
    $field.GetCurrentPattern($value).SetValue('Работа')
    Act (Await 'create button' { $button = Find -id save; if ($button.Current.IsEnabled) { $button } })
    $null = Await 'duplicate warning' { Find -name 'Профиль уже существует' }
    $field.GetCurrentPattern($value).SetValue('Личный')
    Act (Find -id save)
    Select-TestWindow $chooser 'profileButton' 'Профиль · Личный'
    Close-TestWindow
    Pass 'Reject duplicate names, add a profile, and turn selection back on'

    $chooser = Start-TestBrowser
    Select-TestWindow $chooser 'profile-0' 'Основной'
    $chooserStart = $chooser.StartTime
    Act (Find -id private -kind Button)
    Wait-TestExit $chooser 'the chooser to hand off to the private launcher'
    $private = Await 'isolated private profile' {
        if (!(Test-Path -LiteralPath "$profile/private")) { return }
        foreach ($dir in Get-ChildItem -LiteralPath "$profile/private" -Directory) {
            $path = Join-Path $dir.FullName 'instance.json'
            if (!(Test-Path -LiteralPath $path)) { continue }
            $meta = Get-Content -Raw -LiteralPath $path | ConvertFrom-Json
            $child = Get-Process -Id $meta.pid -ErrorAction SilentlyContinue
            if ($child -and $child.Path -ieq $exe -and $child.StartTime -ge $chooserStart) { return $child }
        }
    }
    # Get-Process may not retain a query handle until it is first opened.
    $null = $private.SafeHandle
    $processes.Add($private)
    Select-TestWindow $private 'profileButton' 'Инкогнито'
    Close-TestWindow
    $null = Await 'private folder removed' { !(Get-ChildItem -LiteralPath "$profile/private" -Force) }
    if ((Get-FileHash -LiteralPath "$profile/session.json").Hash -ne $original -or 1 -in $fixture.LoadedIds) {
        throw 'Default session was changed or restored unexpectedly'
    }
    Pass 'Start private browsing from the chooser and leave the default session untouched'
    $result.status = 'passed'
} catch {
    $result.status = 'failed'
    $result.failure = "$($script:stage): $_"
    if ($script:browser -and !$script:browser.HasExited -and $script:handle -ne [IntPtr]::Zero) {
        try { Snapshot 'failure' } catch { Write-Warning "Screenshot failed: $_" }
    }
    throw
} finally {
    foreach ($process in $processes) {
        if (!$process.HasExited) {
            $null = $process.CloseMainWindow()
            if (!$process.WaitForExit(3000)) { $process.Kill($true) }
        }
    }
    if ($fixture) { $fixture.Dispose() }
    $result | ConvertTo-Json -Depth 6 | Set-Content -Encoding utf8NoBOM -LiteralPath (Join-Path $resultDirectory 'result.json')
}
