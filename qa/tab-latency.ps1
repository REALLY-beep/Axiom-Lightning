#requires -Version 7.4
param([ValidatePattern('^[a-zA-Z0-9_-]+$')][string]$Run='tabs', [string]$Binary)
$ErrorActionPreference='Stop'
$lightning=Split-Path -Parent $PSScriptRoot
if (!$Binary) { $Binary="$lightning/target/release/axiom-lightning.exe" }
$exe=(Get-Item -LiteralPath $Binary).FullName
$testRoot=(New-Item -ItemType Directory -Path "$lightning/target/latency-$([guid]::NewGuid().ToString('N'))").FullName
$profile=Join-Path $testRoot 'profile'
$resultDirectory=(New-Item -ItemType Directory -Path "$PSScriptRoot/$Run" -Force).FullName
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes, System.Windows.Forms
Add-Type -Path "$PSScriptRoot/Window.cs", "$PSScriptRoot/UiHarness.cs", "$lightning/bench/Fixture.cs"
. "$PSScriptRoot/menu.ps1"
$smoke=[System.Management.Automation.Language.Parser]::ParseFile("$PSScriptRoot/smoke.ps1",[ref]$null,[ref]$null)
$names='Await','Find','FindTab','Act','Address','Navigate','Visit','OpenBrowser','CloseBrowser'
$defs=@($smoke.EndBlock.Statements | Where-Object {
    $_ -is [System.Management.Automation.Language.FunctionDefinitionAst] -and $_.Name -in $names
})
if ($defs.Count -ne $names.Count) { throw 'UI harness is incomplete' }
. ([scriptblock]::Create(($defs.Extent.Text -join [Environment]::NewLine)))
$scope=[System.Windows.Automation.TreeScope]::Descendants
$invoke=[System.Windows.Automation.InvokePattern]::Pattern
$value=[System.Windows.Automation.ValuePattern]::Pattern
$script:browser=$null
$fixture=[LightningTestSite]::new()
$baseUrl="http://127.0.0.1:$($fixture.Port)/page/"
# Measure through the accessibility API, without the normal 120 ms Await polling interval.
function Measure-TabAction($button, [scriptblock]$condition) {
    Start-Sleep -Milliseconds 350
    $timer=[Diagnostics.Stopwatch]::StartNew()
    Act $button
    do {
        if (& $condition) { return [Math]::Round($timer.Elapsed.TotalMilliseconds,2) }
        [Threading.Thread]::Sleep(1)
    } while ($timer.Elapsed.TotalSeconds -lt 8)
    throw 'Tab did not become accessible'
}
try {
    OpenBrowser -First
    Visit 1 1
    $row=[ordered]@{hash=(Get-FileHash $exe).Hash; run=$Run; swap_ms=@()}
    $row.open_ms=Measure-TabAction (Find -name 'Новая вкладка' -kind Button) { Find -id query -kind Edit }
    Navigate 2
    Visit 2 2
    foreach($id in 1,2,1,2) {
        $row.swap_ms+=Measure-TabAction (FindTab $id) { (Address) -eq ($baseUrl + $id) }
        Visit $id 2
    }
    CloseBrowser
    $row | ConvertTo-Json | Set-Content -LiteralPath "$resultDirectory/result.json" -Encoding utf8NoBOM
    $row | ConvertTo-Json -Compress
} finally {
    if ($script:browser -and !$script:browser.HasExited) {
        $null=$script:browser.CloseMainWindow()
        if (!$script:browser.WaitForExit(6000)) { $script:browser.Kill($true) }
    }
    $fixture.Dispose()
}
