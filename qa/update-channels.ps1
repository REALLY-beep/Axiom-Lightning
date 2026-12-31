#requires -Version 7.2
# Version-pinned acceptance for 0.3.0-beta.1 on an isolated EXE and clean
# test profile. Run without other foreground UIA scenarios; no network check,
# installation, registry change, personal profile or installed EXE is used.
param([string]$Root=(Split-Path -Parent $PSScriptRoot),[string]$InputExe)
$ErrorActionPreference='Stop'
$root=(Get-Item -LiteralPath $Root).FullName
if(!$InputExe){$InputExe=Join-Path $root 'target/release/axiom-lightning.exe'}
$release=(Get-Item -LiteralPath $InputExe).FullName
$testRoot=(New-Item -ItemType Directory -Path (Join-Path $root ("target/qa-updatechannel-"+[Guid]::NewGuid().ToString('N')))).FullName
$profile=(New-Item -ItemType Directory -Path (Join-Path $testRoot 'profile')).FullName
$releaseHash=(Get-FileHash -LiteralPath $release).Hash
$exe=(Copy-Item -LiteralPath $release -Destination (Join-Path $testRoot 'axiom-lightning.exe') -PassThru).FullName
if ((Get-FileHash -LiteralPath $exe).Hash -ne $releaseHash) {throw 'Copy hash mismatch'}
if ((Get-Item -LiteralPath $exe).VersionInfo.ProductVersion -ne '0.3.0-beta.1') {throw 'Wrong browser version'}
# Preserve default-Beta migration semantics: no channel field, but prevent live
# network checks by a local seeded preference and fake offered prerelease.
$sessionPath=Join-Path $profile 'session.json'
$cachePath=Join-Path $profile 'pending-update.bin'
'{"auto_updates":false,"offered_tag":"v0.3.0-beta.2"}' | Set-Content -LiteralPath $sessionPath -Encoding utf8NoBOM
[IO.File]::WriteAllBytes($cachePath,[byte[]](1,2,3))
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes
$scope=[System.Windows.Automation.TreeScope]::Descendants
$all=[System.Windows.Automation.Condition]::TrueCondition
$invoke=[System.Windows.Automation.InvokePattern]::Pattern
$script:browser=$null
$script:win=$null
$res=[ordered]@{binary_sha256=$releaseHash; version='0.3.0-beta.1'; root=$testRoot; profile=$profile; steps=[Collections.Generic.List[string]]::new()}
function Pass([string]$s){$res.steps.Add($s); Write-Host "PASS $s"}
function Await([string]$desc,[scriptblock]$test,[int]$timeout=18){
    $sw=[Diagnostics.Stopwatch]::StartNew()
    do {
        $value=try{& $test}catch [System.Windows.Automation.ElementNotAvailableException]{$null}
        if($value){return $value}
        Start-Sleep -Milliseconds 150
    } while($sw.Elapsed.TotalSeconds -lt $timeout)
    throw "Timed out: $desc"
}
function Find([string]$id,[string]$name,[string]$kind,$within=$script:win){
    $type=[System.Windows.Automation.AutomationElement]
    $p=@(
        if($id){[System.Windows.Automation.PropertyCondition]::new($type::AutomationIdProperty,$id)}
        if($name){[System.Windows.Automation.PropertyCondition]::new($type::NameProperty,$name)}
        if($kind){[System.Windows.Automation.PropertyCondition]::new($type::ControlTypeProperty,[System.Windows.Automation.ControlType]::$kind)}
    )
    $condition=if($p.Count -gt 1){[System.Windows.Automation.AndCondition]::new([System.Windows.Automation.Condition[]]$p)}else{$p[0]}
    $within.FindFirst($scope,$condition)
}
function ReadText($node){
    if(!$node){return ''}
    $textPattern=$null
    if($node.TryGetCurrentPattern([System.Windows.Automation.TextPattern]::Pattern,[ref]$textPattern)){
        return $textPattern.DocumentRange.GetText(-1)
    }
    @($node.Current.Name;foreach($child in $node.FindAll($scope,$all)){$child.Current.Name}) -join ' '
}
function Act($node){
    if(!$node){throw 'Control absent'}
    $pattern=$null
    if(!$node.Current.IsEnabled){throw "Control disabled: $($node.Current.Name)"}
    if($node.TryGetCurrentPattern($invoke,[ref]$pattern)){$pattern.Invoke();return}
    if($node.TryGetCurrentPattern([System.Windows.Automation.ExpandCollapsePattern]::Pattern,[ref]$pattern)){$pattern.Expand();return}
    if($node.TryGetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern,[ref]$pattern)){$pattern.Toggle();return}
    throw "No supported action pattern: $($node.Current.Name)"
}
function OpenBrowser{
    $launch=[Diagnostics.ProcessStartInfo]::new($exe)
    $launch.WorkingDirectory=$testRoot
    $launch.UseShellExecute=$false
    foreach($key in @($launch.Environment.Keys)){
        if($key -match '^(WEBVIEW2|LIGHTNING|AXIOM)_'){$null=$launch.Environment.Remove($key)}
    }
    $launch.Environment['LIGHTNING_PROFILE']=$profile
    $script:browser=[Diagnostics.Process]::Start($launch)
    $handle=Await 'isolated process' {
        $script:browser.Refresh()
        if($script:browser.HasExited){throw "Browser exited $($script:browser.ExitCode)"}
        $ready=Join-Path $profile 'instance.json'
        if($script:browser.MainWindowHandle -ne [IntPtr]::Zero -and (Test-Path -LiteralPath $ready)){
            $data=Get-Content -LiteralPath $ready -Raw | ConvertFrom-Json
            if($data.ready -and $data.pid -eq $script:browser.Id){$script:browser.MainWindowHandle}
        }
    }
    $script:win=[System.Windows.Automation.AutomationElement]::FromHandle($handle)
    $null=Await 'toolbar' {Find -id address -kind Edit}
}
function OpenUpdates{
    $current=Find -id address -kind Edit
    $value=$current.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value
    if($value -ne 'about:preferences'){
        Act (Find -id menuButton -kind Button)
        $menu=Await 'menu' {Find -id menu}
        Act (Await 'settings menu entry' {Find -name 'Настройки' -kind Button -within $menu})
    }
    Act (Await 'updates section' {Find -name 'Обновления' -kind Button})
    $null=Await 'enabled channel buttons' {
        $b=Find -id channelBeta -kind Button
        $s=Find -id channelStable -kind Button
        if($b -and $s -and $b.Current.IsEnabled -and $s.Current.IsEnabled){$true}
    }
}
function ConfirmChannel([string]$expected){
    $null=Await "$expected current channel label" {
        $label=ReadText (Find -id channelCurrent)
        $doc=ReadText $script:win
        if($label -match "Текущий канал:\s*$expected" -and $label -notmatch 'применение'){
            $label
        }elseif($doc -match "Текущий канал:\s*$expected" -and $doc -notmatch 'применение'){
            $matches[0]
        }
    }
    $version=ReadText (Find -id currentVersion)
    if($version -and $version -notmatch '0\.3\.0-beta\.1'){throw "Unexpected version UI: $version"}
}
function CloseBrowser{
    if($script:browser -and !$script:browser.HasExited){
        Act (Find -name 'Закрыть окно' -kind Button)
        if(!$script:browser.WaitForExit(10000) -or $script:browser.ExitCode -ne 0){throw 'Graceful close failed'}
    }
}
function ConfirmDisk([string]$channel){
    $saved=Get-Content -LiteralPath $sessionPath -Raw | ConvertFrom-Json
    if($saved.channel -ne $channel -or $saved.auto_updates -ne $false){throw "Wrong persisted settings: $($saved.channel)"}
    if($saved.offered_tag -or (Test-Path -LiteralPath $cachePath)){throw 'Stale offer or cache remained'}
}
try {
    OpenBrowser; OpenUpdates; ConfirmChannel 'Beta'
    $status=ReadText (Find -id updateStatus)
    if($status -notmatch '0\.3\.0-beta\.2'){throw "Fake prerelease offer absent in Beta UI: $status"}
    if(!(Test-Path -LiteralPath $cachePath)){throw 'Seeded cache unexpectedly cleared before channel switch'}
    Pass 'Missing channel field defaults to Beta; fake prerelease offer visible, cached placeholder retained before switch; no network check'
    Act (Find -id channelStable -kind Button); ConfirmChannel 'Stable'
    $status=ReadText (Find -id updateStatus)
    if($status -match '0\.3\.0-beta\.2' -or (Test-Path -LiteralPath $cachePath)){throw "Stale prerelease offer/cache after switch: $status"}
    Pass 'Beta→Stable through actual settings UI clears old prerelease offer and cached fixture synchronously'
    CloseBrowser; ConfirmDisk 'stable'
    Pass 'Stable and removed offer persist on disk after clean exit'
    OpenBrowser; OpenUpdates; ConfirmChannel 'Stable'
    Pass 'Stable selector state restored in a new process'
    Act (Find -id channelBeta -kind Button); ConfirmChannel 'Beta'
    CloseBrowser; ConfirmDisk 'beta'
    Pass 'Stable→Beta through actual settings, saved without re-offering stale package'
    OpenBrowser; OpenUpdates; ConfirmChannel 'Beta'; CloseBrowser; ConfirmDisk 'beta'
    Pass 'Beta selector state restored on third launch'
    if((Get-FileHash -LiteralPath $release).Hash -ne $releaseHash -or (Get-FileHash -LiteralPath $exe).Hash -ne $releaseHash){throw 'Browser binary changed'}
    Pass 'Original release and isolated executable hashes unchanged, no install'
    $res.status='passed'
}catch{
    $res.status='failed';$res.failure="$($_.Exception.Message)"
    if($script:win -and $script:browser -and !$script:browser.HasExited){
        try {foreach($n in $script:win.FindAll($scope,$all)){
            $c=$n.Current
            if($c.AutomationId -match 'channel|update|Version'){Write-Host "$($c.ControlType.ProgrammaticName) | $($c.AutomationId) | $($c.Name) | enabled=$($c.IsEnabled)"}
        }}catch{}
    }
    throw
}finally{
    if($script:browser -and !$script:browser.HasExited){
        $null=$script:browser.CloseMainWindow()
        if(!$script:browser.WaitForExit(3000)){$script:browser.Kill($true)}
    }
    $res | ConvertTo-Json -Depth 6 | Set-Content -LiteralPath (Join-Path $testRoot 'result.json') -Encoding utf8NoBOM
    Write-Host "QA_RESULT: $(Join-Path $testRoot 'result.json')"
}
