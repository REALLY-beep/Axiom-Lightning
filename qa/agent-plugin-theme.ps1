#requires -Version 7.4
<#
Run in a fresh process on Windows:
  pwsh -NoProfile -STA -File qa/agent-plugin-theme.ps1 -Binary <path-to-the-tested-exe>
Only a new profile under target/ is used. No installed settings, user sessions
or external sites. The fixture accepts only its own exact native consent dialogs.
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Binary,
    [ValidateSet('Both','Theme','Plugins')][string]$Scenario='Both',
    [ValidatePattern('^[a-fA-F0-9]{64}$')][string]$ExpectedSha256
)
$ErrorActionPreference='Stop'
$lightning=Split-Path -Parent $PSScriptRoot
$binaryFile=Get-Item -LiteralPath $Binary
$exe=$binaryFile.FullName
if ($binaryFile.Name -ine 'axiom-lightning.exe' -or $binaryFile.VersionInfo.ProductName -cne 'Axiom Lightning') {
    throw 'Expected the Lightning Windows executable'
}
$hash=(Get-FileHash -LiteralPath $exe -Algorithm SHA256).Hash
if ($ExpectedSha256 -and $ExpectedSha256 -ine $hash) {throw 'Unexpected executable SHA-256'}
$key=[guid]::NewGuid().ToString('N')
$testRoot=(New-Item -ItemType Directory -Path "$lightning/target/qa-agent-plugin-theme-$key").FullName
$profile=(New-Item -ItemType Directory -Path "$testRoot/profile").FullName
$resultDirectory=$testRoot
$result=[ordered]@{
    started=[DateTimeOffset]::Now.ToString('o'); scenario=$Scenario; binary_sha256=$hash
    version=$binaryFile.VersionInfo.ProductVersion; status='failed'
    steps=[Collections.Generic.List[string]]::new(); prompts=[Collections.Generic.List[object]]::new()
    captures=[ordered]@{}
}
Write-Host "Results: $testRoot"
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes, System.Drawing.Common
Add-Type -Path "$PSScriptRoot/Window.cs","$PSScriptRoot/UiHarness.cs","$lightning/bench/Fixture.cs"
# Win32 MessageBox children can be exposed as Pane, without InvokePattern.
# The PID, title, action and unique manifest are also checked in Reply-FixtureConsent.
Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
public static class FixtureConsent {
    [DllImport("user32")] static extern uint GetWindowThreadProcessId(IntPtr window, out int pid);
    [DllImport("user32")] static extern IntPtr GetDlgItem(IntPtr dialog, int id);
    [DllImport("user32")] static extern bool PostMessage(IntPtr window, uint msg, IntPtr w, IntPtr l);
    public static bool Respond(IntPtr dialog, int pid, bool allow) {
        if (GetWindowThreadProcessId(dialog, out int owner)==0 || owner!=pid) return false;
        int id=allow ? 6 : 7;
        IntPtr item=GetDlgItem(dialog, id);
        return item!=IntPtr.Zero && GetWindowThreadProcessId(item, out int child)!=0 &&
               child==pid && PostMessage(dialog, 0x0111, (IntPtr)id, item);
    }
}
"@
# Reuse the entry points and owned-window capture of the existing QA suites.
# Select functions only. Do not run either suite's top-level launch/cleanup.
foreach ($source in 'smoke.ps1','agent-test.ps1') {
    $errors=$null
    $ast=[Management.Automation.Language.Parser]::ParseFile("$PSScriptRoot/$source",[ref]$null,[ref]$errors)
    if ($errors) {throw $errors}
    $functions=$ast.EndBlock.Statements | Where-Object {$_ -is [Management.Automation.Language.FunctionDefinitionAst]}
    . ([scriptblock]::Create(($functions.Extent.Text -join [Environment]::NewLine)))
}
$scope=[System.Windows.Automation.TreeScope]::Descendants
$all=[System.Windows.Automation.Condition]::TrueCondition
$invoke=[System.Windows.Automation.InvokePattern]::Pattern
$expand=[System.Windows.Automation.ExpandCollapsePattern]::Pattern
$toggle=[System.Windows.Automation.TogglePattern]::Pattern
$value=[System.Windows.Automation.ValuePattern]::Pattern
$textPattern=[System.Windows.Automation.TextPattern]::Pattern
$script:browser=$null
$script:stage='Start'
$script:mcp=$null
$script:rpcId=1
$timeoutMs=25000
$session="css-$($key.Substring(0,10))"
$other="other-$($key.Substring(0,10))"
$pluginId="qa-$($key.Substring(0,12))"
$fixture=$null

function Import-FixtureTheme([string]$file) {
    $file=(Get-Item -LiteralPath $file).FullName
    $control=Await 'theme file selector' {Find -id themeFile}
    $pattern=$null
    if (!$control.TryGetCurrentPattern($invoke,[ref]$pattern)) {
        $control=Find -kind Button -within $control
    }
    Act $control
    $null=Await 'theme in the owned file picker' {
        $field=Find -id '1148'
        if ($field -and $field.Current.NativeWindowHandle) {
            [LightningQaInput]::CompletePicker($script:handle,[IntPtr]$field.Current.NativeWindowHandle,$script:browser.Id,$file)
        }
    }
}
function Save-ThemeCapture([string]$name) {
    # The appearance section starts its 230 ms entry animation after the UIA
    # tree is available. Leave time for WebView2 to present a settled frame.
    Start-Sleep -Milliseconds 400
    Snapshot $name
    $bitmap=[Drawing.Bitmap]::new("$testRoot/$name.png")
    try {
        $blue=0
        for ($y=4;$y -lt $bitmap.Height;$y+=12) {
            for ($x=4;$x -lt $bitmap.Width;$x+=12) {
                $p=$bitmap.GetPixel($x,$y)
                if ($p.B -gt $p.R+35 -and $p.B -gt $p.G+14) { $blue++ }
            }
        }
        $result.captures[$name]=$blue
        return $blue
    } finally { $bitmap.Dispose() }
}
function Test-FixtureTheme {
    $theme=[ordered]@{version=1;name='QA Ocean';base='dark';background='#132F49';panel='#10395A';text='#FAFAFA';accent='#FFDA43'}
    $theme | ConvertTo-Json -Compress | Set-Content -LiteralPath "$testRoot/ocean.json" -Encoding utf8NoBOM
    $theme.accent=$theme.background
    $theme.name='QA Rejected'
    $theme | ConvertTo-Json -Compress | Set-Content -LiteralPath "$testRoot/invalid.json" -Encoding utf8NoBOM
    OpenBrowser
    OpenSettingsTab
    Act (Await 'appearance' { Find -name 'Оформление' -kind Button })
    $null=Await 'theme controls' {Find -id resetTheme}
    $before=Save-ThemeCapture '01-default'
    Import-FixtureTheme "$testRoot/ocean.json"
    $null=Await 'active imported theme' { (ReadText (Find -id themeStatus)) -match 'QA Ocean' }
    $active=Save-ThemeCapture '02-ocean'
    if ($active -lt $before+20) { throw 'Imported colors not visible in captured client area' }
    Pass 'Real file picker, named theme and changed client-area colors'
    Import-FixtureTheme "$testRoot/invalid.json"
    $null=Await 'reject low contrast, keep active theme' {
        (ReadText (Find -id feedback)) -match 'Тема отклонена' -and (ReadText (Find -id themeStatus)) -match 'QA Ocean'
    }
    CloseBrowser
    $saved=Get-Content -LiteralPath "$profile/session.json" -Raw | ConvertFrom-Json
    if ($saved.custom_theme.name -cne 'QA Ocean' -or $saved.custom_theme.panel -cne '#10395A') {throw 'Wrong saved theme'}
    OpenBrowser
    if ((Address) -cne 'about:preferences') { OpenSettingsTab }
    Act (Await 'restored appearance' {Find -name 'Оформление' -kind Button})
    $null=Await 'imported theme after restart' { (ReadText (Find -id themeStatus)) -match 'QA Ocean' }
    if ((Save-ThemeCapture '03-restored') -lt $before+20) {throw 'Restored theme not visible'}
    Pass 'Rejected low contrast without losing the theme and restored the theme after a normal restart'
    Act (Find -id resetTheme -kind Button)
    $null=Await 'reset removes the active theme name' { (ReadText (Find -id themeStatus)) -notmatch 'QA Ocean' }
    if ((Save-ThemeCapture '04-reset') -gt $before+20) {throw 'Theme colors remained after reset'}
    CloseBrowser
    $saved=Get-Content -LiteralPath "$profile/session.json" -Raw | ConvertFrom-Json
    if ($saved.custom_theme) {throw 'Reset persisted a custom theme'}
    Pass 'Reset removed the color overrides and saved selection'
}

function Reply-FixtureConsent([string]$action,[bool]$allow) {
    $title='Lightning · Управление агентом'
    $fragments=@($session,$pluginId)
    if ($action -in 'plugin_install','plugin_enable') {
        $title='Lightning · Управление плагинами'
        $fragments+=@($manifestHash,'page.css','127.0.0.1','/page/1')
    }
    $fragments+=switch ($action) {
        'plugin_install' {'установку плагина выключенным'}
        'plugin_enable' {'включение плагина'}
        'plugin_disable' {'отключение плагина'}
        'plugin_remove' {'удаление плагина'}
        default { throw 'Unsupported native prompt' }
    }
    $null=Await "exact consent for $action" {
        $path="$profile/agents/session-$session/endpoint.json"
        if (!(Test-Path -LiteralPath $path)) { return }
        $endpoint=Get-Content -Raw -LiteralPath $path | ConvertFrom-Json
        $worker=Get-Process -Id $endpoint[1] -ErrorAction Stop
        if ($worker.Path -ine $exe) {throw 'Unexpected executable in fixture endpoint'}
        $result.dialogs=@()
        foreach ($hwnd in [LightningQaInput]::ProcessWindows($worker.Id)) {
            $dialog=[System.Windows.Automation.AutomationElement]::FromHandle($hwnd)
            $result.dialogs+=@{title=$dialog.Current.Name;kind=$dialog.Current.ClassName;pid=$dialog.Current.ProcessId}
            if ($dialog.Current.ClassName -ne '#32770' -or $dialog.Current.Name -cne $title -or
                $dialog.Current.ProcessId -ne $worker.Id) {continue}
            $body=ReadText $dialog
            foreach ($part in $fragments) {if (!$body.Contains($part)) {$result.dialogs[-1].missing=$part;return}}
            return [FixtureConsent]::Respond($hwnd,$worker.Id,$allow)
        }
    }
    $result.Remove('dialogs')
    $result.prompts.Add(@{action=$action;allow=$allow})
}
function Invoke-FixtureTool([string]$tool,[hashtable]$fields=@{},[ValidateSet('yes','no','none')][string]$consent='none',[string]$denial) {
    $script:rpcId++
    $requestId=$script:rpcId
    SendMcpMessage $script:mcp @{jsonrpc='2.0';id=$requestId;method='tools/call';params=@{name=$tool;arguments=$fields}}
    if ($consent -ne 'none') {Reply-FixtureConsent $tool ($consent -ceq 'yes')}
    $reply=ReceiveMcpReply $script:mcp $requestId
    $body=$reply.content[0].text
    if ($denial) {
        if (!$reply.isError -or !$body.Contains($denial)) {throw "Expected $denial from $tool, got $body"}
        return
    }
    if ($reply.isError) {throw "$tool failed: $body"}
    $body | ConvertFrom-Json -AsHashtable
}
function Confirm-FixtureHeading([bool]$hidden) {
    $null=Await "fixture heading hidden=$hidden" {
        $dom=Invoke-FixtureTool 'dom' @{selector='h1'}
        $row=$dom.matches[0]
        $dom.count -eq 1 -and $row.visible -eq (!$hidden) -and ($row.display -ceq 'none') -eq $hidden
    }
}
function Confirm-FixturePlugin([bool]$enabled,[bool]$loaded) {
    $items=(Invoke-FixtureTool 'plugin_list').plugins
    if ($items.Count -ne 1 -or $items[0].id -cne $pluginId -or $items[0].enabled -ne $enabled -or
        $items[0].loaded -ne $loaded -or $items[0].error) {throw 'Unexpected plugin registry state'}
}

function Test-FixturePlugins {
    $origin="http://127.0.0.1:$($fixture.Port)"
    # The only permitted origin is an ephemeral loopback fixture. This legacy
    # policy allows interaction but not capture, downloads or scenarios.
    SetAgentPolicy $origin $false $false $true
    $manifest=[ordered]@{
        api_version='0.2'; id=$pluginId; name='QA Heading'; version='1.0.0'
        permissions=@('page.css')
        page=@{css=@(@{domains=@('127.0.0.1');paths=@('/page/1');css='h1 { display: none !important; }'})}
    } | ConvertTo-Json -Depth 8 -Compress
    $file="$testRoot/test-plugin.json"
    [IO.File]::WriteAllText($file,$manifest,[Text.UTF8Encoding]::new($false))
    $manifestHash=(Get-FileHash -LiteralPath $file).Hash.ToLowerInvariant()
    $result.manifest_sha256=$manifestHash
    $validation=ReadAgentJson (InvokeAgent $session @('plugin_validate',$file))
    if ($validation.sha256 -cne $manifestHash -or $validation.api_version -cne '0.2') {throw 'CLI validation mismatch'}
    $script:mcp=StartAgentProcess $session @('mcp') -Stdio
    SendMcpMessage $script:mcp @{jsonrpc='2.0';id=1;method='initialize';params=@{
        protocolVersion='2025-06-18';capabilities=@{};clientInfo=@{name='lightning-fixture';version='1'}
    }}
    $init=ReceiveMcpReply $script:mcp 1
    if ($init.serverInfo.name -cne 'axiom-lightning') {throw 'Wrong MCP server'}
    SendMcpMessage $script:mcp @{jsonrpc='2.0';method='notifications/initialized'}
    $checked=Invoke-FixtureTool 'plugin_validate' @{manifest=$manifest}
    if ($checked.sha256 -cne $manifestHash -or $checked.scopes[0].paths[0] -cne '/page/1' -or
        (Invoke-FixtureTool 'plugin_list').plugins.Count -ne 0) {throw 'Unexpected MCP validation or initial registry'}
    $first=Invoke-FixtureTool 'open' @{url="$origin/page/1"}
    Confirm-FixtureHeading $false
    $null=Await 'fixture onload' {$fixture.LoadedIds -contains 1}
    $fixture.Reset()
    Pass 'CLI and MCP validate the exact JSON without installing it, and the local heading starts visible'
    $null=Invoke-FixtureTool 'plugin_install' @{manifest=$manifest} yes
    Confirm-FixturePlugin $false $false
    Confirm-FixtureHeading $false
    $enable=@{id=$pluginId;grants=@('page.css')}
    Invoke-FixtureTool 'plugin_enable' @{id=$pluginId;grants=@('ui.toast')} -denial 'Permissions must match manifest'
    Invoke-FixtureTool 'plugin_enable' $enable no 'User denied action'
    Confirm-FixturePlugin $false $false
    Confirm-FixtureHeading $false
    Pass 'Installed disabled, rejected unrelated grants and honored an explicit native refusal'
    $null=Invoke-FixtureTool 'plugin_enable' $enable yes
    Confirm-FixturePlugin $true $true
    Confirm-FixtureHeading $true
    $null=Invoke-FixtureTool 'open' @{url="$origin/page/2"}
    Confirm-FixtureHeading $false
    $null=Invoke-FixtureTool 'activate' @{tab=$first.id}
    Confirm-FixtureHeading $true
    $null=Invoke-FixtureTool 'plugin_disable' @{id=$pluginId} yes
    Confirm-FixturePlugin $false $false
    Confirm-FixtureHeading $false
    if ($fixture.LoadedIds -contains 1) {throw 'Fixture reloaded during lifecycle'}
    Pass 'CSS changes the matching path only and disabling restores the open page without a reload'
    $null=Invoke-FixtureTool 'plugin_enable' $enable yes
    Confirm-FixtureHeading $true
    $otherList=ReadAgentJson (InvokeAgent $other @('plugin_list'))
    if ($otherList.plugins.Count -or (Test-Path -LiteralPath "$profile/plugins/index.json")) {
        throw 'The agent registry escaped its named session'
    }
    ConfirmAgentStop $other
    ConfirmAgentStop $session
    SetAgentPolicy $origin $false $false $false
    Confirm-FixturePlugin $true $false
    $null=Invoke-FixtureTool 'open' @{url="$origin/page/1"}
    Confirm-FixtureHeading $false
    Invoke-FixtureTool 'plugin_disable' @{id=$pluginId} -denial 'Plugin changes disabled in read mode'
    Pass 'Second session has no plugin, interaction-disabled policy leaves persisted CSS unloaded and refuses changes'
    ConfirmAgentStop $session
    SetAgentPolicy $origin $false $false $true
    $null=Invoke-FixtureTool 'open' @{url="$origin/page/1"}
    Confirm-FixtureHeading $true
    $null=Invoke-FixtureTool 'plugin_remove' @{id=$pluginId} yes
    Confirm-FixtureHeading $false
    if ((Invoke-FixtureTool 'plugin_list').plugins.Count -ne 0 -or
        (ReadAgentJson (InvokeAgent $session @('plugin_list'))).plugins.Count -ne 0) {throw 'Removal was not visible over both transports'}
    ConfirmAgentStop $session
    Pass 'Restored saved consent, removed the active plugin and confirmed clean CLI and MCP lists'
}
try {
    if ($Scenario -ne 'Plugins') {Test-FixtureTheme}
    if ($Scenario -ne 'Theme') {
        $fixture=[LightningTestSite]::new()
        Test-FixturePlugins
    }
    if ((Get-FileHash -LiteralPath $exe).Hash -cne $hash) {throw 'Executable changed during the test'}
    $result.status='passed'
} catch {
    $result.failure="$($script:stage): $_"
    $result.at=$_.ScriptStackTrace
    if ($script:browser -and !$script:browser.HasExited -and $script:window) {
        try {
            Snapshot 'diagnostic'
            $result.theme_status=ReadText (Find -id themeStatus)
            $result.feedback=ReadText (Find -id feedback)
            $result.picker_open=[bool](Find -id '1148')
        } catch { $result.diagnostic_error="$_" }
    }
    throw
} finally {
    if ($script:mcp) {
        $script:mcp.StandardInput.Close()
        CloseTestProcess $script:mcp
    }
    if ($fixture) {
        foreach ($name in $session,$other) {
            if (Test-Path -LiteralPath "$profile/agents/session-$name/host.lock") {
                try {ConfirmAgentStop $name} catch {$result.status='failed';$result.stop_error="$name failed to stop"}
            }
        }
        $fixture.Dispose()
    }
    if ($script:browser -and !$script:browser.HasExited) {CloseTestProcess $script:browser}
    $result.finished=[DateTimeOffset]::Now.ToString('o')
    $result | ConvertTo-Json -Depth 8 | Set-Content -LiteralPath "$testRoot/result.json" -Encoding utf8NoBOM
    if ($result.stop_error) {throw $result.stop_error}
}
