#requires -Version 7.4
param([string]$Binary, [ValidatePattern('^[a-zA-Z0-9_-]+$')][string]$Run='modes')
# Exercise the actual CLI and the native per-site consent in a disposable profile.
$ErrorActionPreference = 'Stop'
$lightning = Split-Path -Parent $PSScriptRoot
if (!$Binary) { $Binary = Join-Path $lightning 'target/release/axiom-lightning.exe' }
$exe = (Get-Item -LiteralPath $Binary).FullName
$testRoot = (New-Item -ItemType Directory -Path "$lightning/target/modes-$([Guid]::NewGuid().ToString('N'))").FullName
$profile = (New-Item -ItemType Directory -Path "$testRoot/profile").FullName
$timeoutMs = 25000
$session = 'check-' + [Guid]::NewGuid().ToString('N').Substring(0,12)
$parseErrors = $null
$ast = [System.Management.Automation.Language.Parser]::ParseFile("$PSScriptRoot/agent-test.ps1",[ref]$null,[ref]$parseErrors)
if ($parseErrors) { throw 'Invalid CLI test helpers' }
$names = 'StartAgentProcess','StartAgentCommand','CloseTestProcess','CompleteAgentCommand','InvokeAgent','ConfirmAgentDenial'
$helpers = $ast.EndBlock.Statements | Where-Object {
    $_ -is [System.Management.Automation.Language.FunctionDefinitionAst] -and $_.Name -in $names
}
. ([scriptblock]::Create(($helpers.Extent.Text -join "`n")))
Add-Type -AssemblyName UIAutomationClient,UIAutomationTypes
Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
public static class ConsentFixture {
    [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr hwnd, uint msg, IntPtr wp, IntPtr lp);
    [DllImport("user32.dll")] public static extern IntPtr GetDlgItem(IntPtr hwnd, int id);
}
"@
function Select-TestConsent([string]$origin,[bool]$allow) {
    $type = [System.Windows.Automation.AutomationElement]
    $scope = [System.Windows.Automation.TreeScope]
    $condition = [System.Windows.Automation.PropertyCondition]
    $timer = [Diagnostics.Stopwatch]::StartNew()
    $path = "$profile/agents/session-$session/endpoint.json"
    do {
        Start-Sleep -Milliseconds 100
        if (!(Test-Path -LiteralPath $path)) { continue }
        $ownerId = [int](Get-Content -Raw -LiteralPath $path | ConvertFrom-Json)[1]
        if ((Get-Process -Id $ownerId).Path -ne $exe) { throw 'Unexpected worker application' }
        $windows = $type::RootElement.FindAll($scope::Children, $condition::new($type::ProcessIdProperty,$ownerId))
        foreach ($win in $windows) {
            if ($win.Current.Name -ne 'Lightning · Управление агентом') { continue }
            $labels = ($win.FindAll($scope::Descendants,[System.Windows.Automation.Condition]::TrueCondition) |
                ForEach-Object { $_.Current.Name }) -join ' '
            if (!$labels.Contains("Сеанс $session") -or !$labels.Contains("Сайт $origin") -or
                !$labels.Contains('до конца сеанса')) { continue }
            $answer = if ($allow) {'6'} else {'7'}
            $button = $win.FindFirst($scope::Descendants, $condition::new($type::AutomationIdProperty,$answer))
            if (!$button) { continue }
            # Some native MessageBox controls have no UIA Invoke provider.
            $handle = [IntPtr]$win.Current.NativeWindowHandle
            $target = [ConsentFixture]::GetDlgItem($handle,[int]$answer)
            if (!$target -or ![ConsentFixture]::PostMessage($handle, 0x111, [IntPtr][int]$answer, $target)) {
                throw 'Cannot answer the matching test dialog'
            }
            return
        }
    } while ($timer.Elapsed.TotalSeconds -lt 15)
    throw 'No matching consent from the disposable worker'
}
$pending = $null
try {
    '{"enabled":true,"mode":"read"}' | Set-Content -LiteralPath "$profile/agent-policy.json" -Encoding utf8NoBOM
    ConfirmAgentDenial $session @('open','http://example.org/') 'HTTPS'
    $pending = StartAgentCommand $session @('open','https://example.org/')
    Select-TestConsent 'https://example.org' $false
    $reply = CompleteAgentCommand $pending -ExpectFailure
    if (($reply.stdout + $reply.stderr) -notmatch 'Site access denied') { throw 'Expected refusal' }
    Write-Output 'PASS Denied HTTP and a rejected HTTPS origin'
    $pending = StartAgentCommand $session @('open','https://example.org/')
    Select-TestConsent 'https://example.org' $true
    $null = CompleteAgentCommand $pending
    $null = InvokeAgent $session @('open','https://example.org/')
    $null = InvokeAgent $session @('inspect')
    ConfirmAgentDenial $session @('screenshot') 'Screenshots disabled'
    Write-Output 'PASS Granted the test site once, inspected a second tab and confirmed read-only restrictions'
    $pending = StartAgentCommand $session @('open','https://example.net/')
    Select-TestConsent 'https://example.net' $false
    $reply = CompleteAgentCommand $pending -ExpectFailure
    if (($reply.stdout + $reply.stderr) -notmatch 'Site access denied') { throw 'Expected second-site refusal' }
    if ((Get-Content -Raw "$profile/agent-policy.json") -match 'example') { throw 'Unexpected persisted scope' }
    Write-Output 'PASS A separate site needs separate approval and no approvals are stored in policy'
} finally {
    if ($pending -and $pending.process) { CloseTestProcess $pending.process }
    $null = InvokeAgent $session @('stop')
}
