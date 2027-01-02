#requires -Version 7.2
param([switch]$Enabled,[switch]$Except,[ValidatePattern('^[a-zA-Z0-9_-]+$')][string]$Run='control',[ValidatePattern('^[\w-]{11}$')][string]$Video='aqz-KE-bpKQ',[int]$Seconds=22,[string]$Binary,[ValidateRange(0,4)][int]$Recommendations=0)
$ErrorActionPreference='Stop'
$root=Split-Path -Parent $PSScriptRoot
if(!$Binary){$Binary=Join-Path $root 'target/release/axiom-lightning.exe'}
$exe=(Get-Item -LiteralPath $Binary).FullName
$testRoot=(New-Item -Path "$root/target/youtube-$([guid]::NewGuid().ToString('N'))" -ItemType Directory).FullName
$profile=(New-Item -Path "$testRoot/profile" -ItemType Directory).FullName
$resultDirectory=(New-Item -Path "$PSScriptRoot/$Run" -ItemType Directory -Force).FullName
if($Enabled){
  $sites=@()
  if($Except){$sites=@('youtube.com')}
  @{enabled=$true;exceptions=$sites} | ConvertTo-Json | Set-Content -LiteralPath "$profile/adblock.json" -Encoding utf8NoBOM
}
Add-Type -AssemblyName UIAutomationClient,UIAutomationTypes,System.Drawing.Common
Add-Type -Path "$PSScriptRoot/Window.cs"
$baseUrl="https://www.youtube.com/watch?v=$Video"
$report=[ordered]@{url=$baseUrl;exe_hash=(Get-FileHash $exe).Hash;enabled=$Enabled.IsPresent;except=$Except.IsPresent;cpu_count=[Environment]::ProcessorCount;samples=@()}
function ReadVideoState {
    $document=Find -kind Document -within $script:window
    $site=(Find -name 'YouTube' -kind Document)
    $states=@()
    foreach($kind in 'Slider','Button','Text') {
        $items=$script:window.FindAll($scope,[System.Windows.Automation.PropertyCondition]::new([System.Windows.Automation.AutomationElement]::ControlTypeProperty,[System.Windows.Automation.ControlType]::$kind))
        foreach($item in $items){
            $label=[string]$item.Current.Name
            if($kind -eq 'Slider' -or $label -match '^(Play\b|Pause\b|Смотреть\b|Воспроизвести|Пауза|Реклама|Skip Ad|Sponsored|Ad [0-9]|Пропустить|[0-9]{1,2}:[0-9]{2}\b|Sign in to confirm|Войдите, чтобы|Ad blockers|Блокировщики|Отключите блокировщик|Перемотка)'){
                $v=$null
                if($item.TryGetCurrentPattern($value,[ref]$v)){$label+=" "+$v.Current.Value}
                $states+=$label.Substring(0,[Math]::Min($label.Length,100))
            }
        }
    }
    return $states | Select-Object -First 18
}
function MeasureInterval($first,$last) {
    $ticks=0L; $working=0L; $total=0L; $stable=0
    foreach($p in $last.Values){
        $working+=$p.WorkingSetPrivate
        $total+=$p.PrivateBytes
        $prev=$first[[int]$p.IDProcess]
        if ($prev -and $prev.ElapsedTime -eq $p.ElapsedTime){
            $ticks+=$p.PercentProcessorTime-$prev.PercentProcessorTime
            $stable++
        }
    }
    $dt=$last[$browser.Id].Timestamp_Sys100NS-$first[$browser.Id].Timestamp_Sys100NS
    $cpu=if($stable -eq $first.Count -and $stable -eq $last.Count){[Math]::Round(100.0*$ticks/$dt/[Environment]::ProcessorCount,2)}
    [ordered]@{start=$first.Count;end=$last.Count;stable=$stable;seconds=[Math]::Round($dt/1e7,1);cpu_pct=$cpu;private_ws_mib=[Math]::Round($working/1MB,1);commit_mib=[Math]::Round($total/1MB,1);host_private_mib=[Math]::Round($last[$browser.Id].WorkingSetPrivate/1MB,1)}
}
$scope = [System.Windows.Automation.TreeScope]::Descendants
$all = [System.Windows.Automation.Condition]::TrueCondition
$invoke = [System.Windows.Automation.InvokePattern]::Pattern
$expand = [System.Windows.Automation.ExpandCollapsePattern]::Pattern
$toggle = [System.Windows.Automation.TogglePattern]::Pattern
$value = [System.Windows.Automation.ValuePattern]::Pattern
$textPattern = [System.Windows.Automation.TextPattern]::Pattern

function Await([string]$description, [scriptblock]$test) {
    $script:stage = $description
    $timer = [Diagnostics.Stopwatch]::StartNew()
    do {
        $found = try { & $test } catch [System.Windows.Automation.ElementNotAvailableException] { $null }
        if ($found) { return $found }
        Start-Sleep -Milliseconds 120
    } while ($timer.Elapsed.TotalSeconds -lt 12)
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

function Get-BrowserCounters([Diagnostics.Process]$browserProc) {
    $rootId = $browserProc.Id
    if ($browserProc.HasExited) { throw "Browser PID $rootId exited before measurement" }
    # Read the complete process table so every link in the parent chain can be
    # traversed. ElapsedTime is the raw process creation timestamp.
    $all = @(Get-CimInstance -ClassName Win32_PerfRawData_PerfProc_Process -Property IDProcess,CreatingProcessID,ElapsedTime,PercentProcessorTime,Timestamp_Sys100NS,WorkingSet,WorkingSetPrivate,PrivateBytes)
    $mine = @{}
    $main = $all | Where-Object IDProcess -eq $rootId
    if ($browserProc.HasExited -or !$main -or !$main.WorkingSetPrivate -or !$main.Timestamp_Sys100NS) {
        throw "No performance counters for live browser PID $rootId"
    }
    $mine[$rootId] = $main
    do {
        $n = $mine.Count
        foreach ($proc in $all) {
            $parent = $mine[[int]$proc.CreatingProcessID]
            if ($parent -and $proc.ElapsedTime -ge $parent.ElapsedTime) { $mine[[int]$proc.IDProcess] = $proc }
        }
    } while ($mine.Count -gt $n)
    if ($mine.Count -lt 2) { throw 'Missing browser child processes' }
    return $mine
}


try{
    $launch=[Diagnostics.ProcessStartInfo]::new($exe)
    $launch.UseShellExecute=$false
    $launch.WorkingDirectory=$testRoot
    foreach ($key in @($launch.Environment.Keys)) {
        if ($key -match '^(WEBVIEW2|LIGHTNING|AXIOM)_') { $null=$launch.Environment.Remove($key) }
    }
    $launch.Environment['LIGHTNING_PROFILE']=$profile
    $launch.Environment['LIGHTNING_NO_UPDATES']='1'
    $launch.ArgumentList.Add($baseUrl)
    $script:browser=[Diagnostics.Process]::Start($launch)
    $script:handle=Await 'fresh test profile' {
        $browser.Refresh()
        if($browser.MainWindowHandle -ne [IntPtr]::Zero -and (Test-Path -LiteralPath "$profile/instance.json")){$browser.MainWindowHandle}
    }
    $script:window=[System.Windows.Automation.AutomationElement]::FromHandle($handle)
    $null=Await 'toolbar' {Find -id address -kind Edit}
    $clock=[Diagnostics.Stopwatch]::StartNew()
    $prev=$null
    foreach($time in @(3,7,12,22,$Seconds) | Sort-Object -Unique){
        Start-Sleep -Milliseconds ([Math]::Max(0,[int]($time*1000-$clock.ElapsedMilliseconds)))
        Snapshot "t$time"
        $labels=@(ReadVideoState)
        $now=Get-BrowserCounters $browser
        $stats=if($prev){MeasureInterval $prev $now}
        $prev=$now
        $actualAddress = Address
        $sameVideo = $actualAddress -match ('[?&]v=' + [regex]::Escape($Video) + '(&|$)')
        if (!$sameVideo) { throw 'The selected video changed during the test. Discard this sample.' }
        $row=@{same_video=$sameVideo;timestamp=[Math]::Round($clock.Elapsed.TotalSeconds,2);controls=$labels;perf=$stats}
        $report.samples+=$row
        Write-Host ($row|ConvertTo-Json -Compress)
        if($time -eq 7 -and ($labels -match '^(Play \(k\)|Смотреть \(k\)|Воспроизвести \(k\))')){
            $button=Find -name (@($labels|Where-Object {$_ -match '^(Play|Смотреть|Воспроизвести) \(k\)'})[0]) -kind Button
            if($button){Act $button;$report.manualPlay=$true}
        }
    }
    # Optional same-tab navigation through visible YouTube recommendation links.
    # Failure to expose a link through UI Automation is recorded as unverified.
    $report.recommendations=@()
    for($i=1;$i -le $Recommendations;$i++){
        $before=Address
        $link=try {
            Await 'a distinct YouTube watch recommendation' {
                $condition=[System.Windows.Automation.PropertyCondition]::new(
                    [System.Windows.Automation.AutomationElement]::ControlTypeProperty,
                    [System.Windows.Automation.ControlType]::Hyperlink)
                foreach($item in $script:window.FindAll($scope,$condition)){
                    $url=''
                    $pattern=$null
                    if($item.TryGetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern,[ref]$pattern)){
                        $url=$pattern.Current.Value
                    }
                    if(!$url){
                        $pattern=$null
                        if($item.TryGetCurrentPattern([System.Windows.Automation.LegacyIAccessiblePattern]::Pattern,[ref]$pattern)){
                            $url=$pattern.Current.Value
                        }
                    }
                    if($url -match '^https://(www\.)?youtube\.com/watch\?v=[\w-]{11}' -and
                       $url -notlike "*v=$Video*" -and $url -ne $before -and $item.Current.Name -and
                       !$item.Current.IsOffscreen){return $item}
                }
            }
        } catch { $null }
        if(!$link){$report.recommendation_limit='No distinct accessible visible watch link';break}
        Act $link
        $changed=try {Await 'same-tab recommendation navigation' {
            $address=Address
            if($address -ne $before -and $address -match '^https://(www\.)?youtube\.com/watch\?v='){$address}
        }} catch {$null}
        if(!$changed){$report.recommendation_limit='Click did not produce verified same-tab navigation';break}
        Start-Sleep -Seconds 7
        Snapshot "recommendation-$i"
        $first=Get-BrowserCounters $browser
        Start-Sleep -Seconds 5
        $last=Get-BrowserCounters $browser
        $report.recommendations+=@{address=$changed;controls=@(ReadVideoState);perf=(MeasureInterval $first $last)}
    }
    OpenSettingsTab 'Плагины'
    $cb=Find -id adblockToggle -kind CheckBox
    if($cb){
        $report.toggle="$($cb.GetCurrentPattern($toggle).Current.ToggleState)"
        Act (Find -id adblockRefresh -kind Button)
        Start-Sleep -Milliseconds 350
        $report.stats=ReadText (Find -id adblockStats)
        $report.skipped=ReadText (Find -id adblockSkipped)
        $report.rules=ReadText (Find -id adblockRules)
        $report.error=ReadText (Find -id adblockError)
        Snapshot 'settings'
        Write-Host $report.toggle $report.stats
    }
}finally{
    if($script:browser -and !$script:browser.HasExited){
        $null=$script:browser.CloseMainWindow()
        if(!$script:browser.WaitForExit(6000)){$script:browser.Kill($true)}
    }
    $report|ConvertTo-Json -Depth 8|Set-Content -LiteralPath "$resultDirectory/result.json" -Encoding utf8NoBOM
}
