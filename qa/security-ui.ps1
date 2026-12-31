#requires -Version 7.2
param(
    [ValidatePattern('^[a-zA-Z0-9_-]+$')][string]$Run = 'security-ui',
    [string]$Binary,
    [switch]$Before,
    [ValidateRange(620, 3840)][Nullable[int]]$Width
)

$ErrorActionPreference = 'Stop'
$lightning = Split-Path -Parent $PSScriptRoot
if (!$Binary) { $Binary = Join-Path $lightning 'target/release/axiom-lightning.exe' }
$exe = (Get-Item -LiteralPath $Binary).FullName
$testRoot = (New-Item -ItemType Directory -Force -Path "$lightning/target/qa-security-ui-$([guid]::NewGuid().ToString('N'))").FullName
$profile = Join-Path $testRoot 'profile'
$resultDirectory = (New-Item -ItemType Directory -Force -Path "$PSScriptRoot/$Run").FullName

Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes, System.Drawing.Common
Add-Type -Path "$PSScriptRoot/Window.cs", "$lightning/bench/Fixture.cs"

$parseErrors = $null
$smoke = [System.Management.Automation.Language.Parser]::ParseFile("$PSScriptRoot/smoke.ps1", [ref]$null, [ref]$parseErrors)
if ($parseErrors) { throw "Cannot parse smoke.ps1: $parseErrors" }
$helperNames = 'Await', 'Find', 'Act', 'ReadText', 'Address', 'Visit', 'OpenBrowser', 'CloseBrowser', 'Snapshot', 'Pass'
$helpers = @($smoke.EndBlock.Statements | Where-Object {
    $_ -is [System.Management.Automation.Language.FunctionDefinitionAst] -and $_.Name -in $helperNames
})
if ($helpers.Count -ne $helperNames.Count) { throw 'A required smoke UI Automation helper is missing' }
. ([scriptblock]::Create(($helpers.Extent.Text -join "`n")))

$scope = [System.Windows.Automation.TreeScope]::Descendants
$all = [System.Windows.Automation.Condition]::TrueCondition
$invoke = [System.Windows.Automation.InvokePattern]::Pattern
$expand = [System.Windows.Automation.ExpandCollapsePattern]::Pattern
$toggle = [System.Windows.Automation.TogglePattern]::Pattern
$value = [System.Windows.Automation.ValuePattern]::Pattern
$textPattern = [System.Windows.Automation.TextPattern]::Pattern
$script:stage = 'Initialization'
$script:browser = $null
$script:window = $null
$script:handle = [IntPtr]::Zero
$UpdatesOnly = $false
$UpgradeFixture = $false
$result = [ordered]@{
    binary_sha256 = (Get-FileHash -LiteralPath $exe).Hash
    automation = 'Windows UI Automation'
    requested_width = $Width
    steps = [Collections.Generic.List[string]]::new()
}

if ($null -ne $Width) {
    Add-Type -TypeDefinition @'
using System;
using System.ComponentModel;
using System.Runtime.InteropServices;

public static class LightningSecurityWindow
{
    [StructLayout(LayoutKind.Sequential)]
    private struct Rect { public int Left, Top, Right, Bottom; }
    [DllImport("user32", SetLastError = true)]
    private static extern bool GetWindowRect(IntPtr window, out Rect rect);
    [DllImport("user32", SetLastError = true)]
    private static extern bool GetClientRect(IntPtr window, out Rect rect);
    [DllImport("user32")]
    private static extern uint GetDpiForWindow(IntPtr window);
    [DllImport("user32", SetLastError = true)]
    private static extern bool SetWindowPos(IntPtr window, IntPtr after, int x, int y, int width, int height, uint flags);

    public static int ResizeClient(IntPtr window, int logicalWidth)
    {
        uint dpi = GetDpiForWindow(window);
        if (dpi == 0 || !GetWindowRect(window, out Rect outer) || !GetClientRect(window, out Rect client))
            throw new Win32Exception(Marshal.GetLastWin32Error());
        int width = (int)Math.Round(logicalWidth * dpi / 96.0);
        int frame = outer.Right - outer.Left - (client.Right - client.Left);
        const uint keepPositionAndOrder = 0x0002 | 0x0004 | 0x0010; // no move, z-order change, or activation
        if (!SetWindowPos(window, IntPtr.Zero, 0, 0, width + frame, outer.Bottom - outer.Top, keepPositionAndOrder))
            throw new Win32Exception(Marshal.GetLastWin32Error());
        return width;
    }
}
'@
}

function Set-ScenarioWidth {
    if ($null -eq $Width) { return }
    $dpiContext = [LightningWindow]::SetThreadDpiAwarenessContext([IntPtr](-4))
    try {
        $target = [LightningSecurityWindow]::ResizeClient($script:handle, $Width)
        $null = Await "client width of $target device pixels" {
            $actual = [LightningWindow]::Bounds($script:handle, $script:browser.Id).Right
            [Math]::Abs($actual - $target) -le 1
        }
    } finally {
        if ($dpiContext -ne [IntPtr]::Zero) {
            $null = [LightningWindow]::SetThreadDpiAwarenessContext($dpiContext)
        }
    }
}

function Confirm-SettingsSection([string]$name, [string]$marker) {
    $null = Await "the active $name settings section" {
        $button = Find -name $name -kind Button
        $pattern = $null
        (Address) -ceq 'about:preferences' -and (Find -id $marker) -and $button -and
            $button.TryGetCurrentPattern($toggle, [ref]$pattern) -and $pattern.Current.ToggleState -eq 'On'
    }
}

function Select-SettingsSection([string]$name, [string]$marker) {
    $settings = Await 'the settings page' { Find -id settings }
    Act (Await "the $name settings navigation button" { Find -name $name -kind Button -within $settings })
    Confirm-SettingsSection $name $marker
    # UI Automation exposes new sections before Chromium composites them.
    Start-Sleep -Milliseconds 340
}

function Confirm-HistoryToggle([bool]$enabled) {
    $expected = if ($enabled) { 'On' } else { 'Off' }
    $null = Await "search history checkbox is $expected" {
        $checkbox = Find -id saveSearchHistory -kind CheckBox
        $checkbox -and $checkbox.GetCurrentPattern($toggle).Current.ToggleState -eq $expected
    }
}

function Confirm-SavedHistory([bool]$enabled) {
    $path = Join-Path $profile 'library.json'
    $null = Await "library.json has Boolean save_history=$enabled" {
        if (Test-Path -LiteralPath $path) {
            $library = Get-Content -Raw -LiteralPath $path | ConvertFrom-Json
            $library.save_history -is [bool] -and $library.save_history -eq $enabled
        }
    }
}

function Confirm-Theme([string]$name) {
    $null = Await "the $name theme is selected" {
        $button = Find -name $name -kind Button
        $pattern = $null
        $button -and $button.TryGetCurrentPattern($toggle, [ref]$pattern) -and $pattern.Current.ToggleState -eq 'On'
    }
}

$fixture = $null
try {
    $fixture = [LightningTestSite]::new()
    $fixture.ProbePermission = $true
    $baseUrl = "http://localhost:$($fixture.Port)/page/"
    OpenBrowser -First
    Set-ScenarioWidth
    Visit 1 1
    Act (Find -id menuButton -kind Button)
    $menu = Await 'the main menu' { Find -id menu }
    Snapshot 'menu'
    Act (Find -name 'Настройки' -kind Button -within $menu)
    Confirm-SettingsSection 'Оформление' 'sectionTitle'
    Start-Sleep -Milliseconds 400
    Snapshot 'appearance'
    Select-SettingsSection 'Плагины' 'install'
    Snapshot 'plugins'
    Act (Find -name 'Закрыть вкладку «Настройки»' -kind Button)
    Visit 1 1
    if ($Before) {
        CloseBrowser
        $result.status = 'passed'
        return
    }

    Act (Await 'the protection button on the HTTP fixture tab' { Find -id protectionButton -kind Button })
    $null = Await 'the protection dialog explains HTTP and shows localhost' {
        $panel = Find -id protectionPanel
        $panelText = ReadText $panel
        $panel -and $panelText -match '\blocalhost\b' -and $panelText -match '\bHTTP\b'
    }
    Snapshot '00-protection-dark'
    $panel = Find -id protectionPanel
    Act (Await 'the Security settings link in the protection dialog' {
        Find -id protectionSettings -kind Button -within $panel
    })
    Confirm-SettingsSection 'Безопасность' 'security'
    $null = Await 'the protection dialog closes' { !(Find -id protectionPanel) }
    Start-Sleep -Milliseconds 450
    Snapshot '01-security-from-protection-dark'
    Pass 'The HTTP fixture opens a protection dialog with localhost and a link directly to Security'

    Act (Find -id denyPermissions -kind CheckBox)
    $null = Await 'the denial policy saved by the native profile' {
        if (!(Test-Path -LiteralPath "$profile/library.json")) { return $false }
        (Get-Content -Raw -LiteralPath "$profile/library.json" | ConvertFrom-Json).deny_permissions -eq $true
    }
    Act (Find -name 'Lightning test 1' -kind Button)
    Visit 1 1
    Act (Await 'permission probe in the existing tab' { Find -name 'Probe default' -kind Button })
    $null = Await 'the permission request returns denied' { Find -name 'Answer denied' -kind Button }
    Act (Find -name 'Настройки' -kind Button)
    Confirm-SettingsSection 'Безопасность' 'security'
    Act (Find -id denyPermissions -kind CheckBox)
    $null = Await 'the denial policy disabled' {
        (Get-Content -Raw -LiteralPath "$profile/library.json" | ConvertFrom-Json).deny_permissions -eq $false
    }
    Act (Find -name 'Lightning test 1' -kind Button)
    Visit 1 1
    Act (Find -id reload -kind Button)
    $null = Await 'denial did not persist after reload' { Find -name 'Probe default' -kind Button }
    Act (Find -name 'Настройки' -kind Button)
    Confirm-SettingsSection 'Безопасность' 'security'
    Pass 'An existing localhost tab gets denied for notifications and reloads without a remembered denial'

    Confirm-HistoryToggle $true
    Act (Find -id saveSearchHistory -kind CheckBox)
    Confirm-HistoryToggle $false
    Confirm-SavedHistory $false
    CloseBrowser

    OpenBrowser
    Set-ScenarioWidth
    Confirm-SettingsSection 'Безопасность' 'security'
    Confirm-HistoryToggle $false
    Confirm-SavedHistory $false
    Act (Find -id saveSearchHistory -kind CheckBox)
    Confirm-HistoryToggle $true
    Confirm-SavedHistory $true
    Pass 'Search history stays disabled on disk and in the UI after restart, then can be enabled again'

    Select-SettingsSection 'Оформление' 'sectionTitle'
    Confirm-Theme 'Тёмная'
    Snapshot '02-appearance-dark'
    Select-SettingsSection 'Поиск' 'sectionTitle'
    Snapshot '03-search-dark'
    Select-SettingsSection 'Плагины' 'install'
    Snapshot '04-plugins-dark'
    Select-SettingsSection 'Обновления' 'checkUpdates'
    $null = Await 'the installed version on the Updates page' {
        (ReadText (Find -id settings)) -match '0\.\d+\.\d+'
    }
    Snapshot '05-updates-dark'
    Select-SettingsSection 'Безопасность' 'security'
    Snapshot '06-security-dark'
    Pass 'All five settings sections open through the navigation in the dark theme'

    Select-SettingsSection 'Оформление' 'sectionTitle'
    Act (Await 'the light theme option' { Find -name 'Светлая' -kind Button })
    Confirm-Theme 'Светлая'
    Snapshot '07-appearance-light'
    Select-SettingsSection 'Безопасность' 'security'
    Snapshot '08-security-light'
    Pass 'Appearance and Security are captured in the selected light theme'

    CloseBrowser
    $result.status = 'passed'
} catch {
    $result.status = 'failed'
    $result.failure = "$($script:stage): $_"
    if ($script:browser -and !$script:browser.HasExited -and $script:handle -ne [IntPtr]::Zero) {
        try { Snapshot 'failure' } catch { Write-Warning "Screenshot failed: $_" }
    }
    throw
} finally {
    if ($script:browser -and !$script:browser.HasExited) {
        $null = $script:browser.CloseMainWindow()
        if (!$script:browser.WaitForExit(3000)) { $script:browser.Kill($true) }
    }
    if ($fixture) { $fixture.Dispose() }
    $result | ConvertTo-Json -Depth 6 | Set-Content -LiteralPath "$resultDirectory/result.json" -Encoding utf8NoBOM
}
