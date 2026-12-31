#requires -Version 7.2
[CmdletBinding()]
param(
    [ValidateSet('Axiom','Lightning')][string]$Browser = 'Lightning',
    [string]$Baseline = '',
    [string]$Binary = '',
    [switch]$Quick,
    [ValidateSet("off","on","except")][string]$FilterCase,
    [ValidatePattern('^[a-zA-Z0-9_-]+$')][string]$Run = '1',
    [ValidatePattern('^[0-9a-fA-F]{64}$')][string]$ExpectedHash,
    [ValidateRange(0,10)][int]$RestorePage = 0,
    [switch]$Smoke
)
$ErrorActionPreference = 'Stop'
if (!$IsWindows) { throw 'This harness needs Windows and WebView2.' }
$root = Split-Path -Parent $PSScriptRoot
$original = $Browser -eq 'Axiom'
if ($original -and !$Baseline) {throw 'Pass -Baseline with the path to the audited executable.'}
$source = if ($original) { Get-Item -LiteralPath $Baseline } elseif ($Binary) { Get-Item -LiteralPath $Binary } else { Get-Item -LiteralPath "$root\target\release\axiom-lightning.exe" }
$sha = (Get-FileHash -LiteralPath $source.FullName -Algorithm SHA256).Hash
if ($original -and $sha -ne '64CF3FFBD329D691EFC5ACBA2D129178606D3DC507F8BC78D8E742EC625735E9') {
    throw 'Only the audited local Axiom Personal 0.8.5 build may be run as baseline.'
}
if ($ExpectedHash -and $sha -ne $ExpectedHash) { throw "Unexpected release hash for $Browser" }
function Confirm-TestIsolation {
    # The original release can replace installed copies even with a custom profile.
    $base = [Environment]::GetFolderPath('LocalApplicationData')
    if (!$base -or ($original -and (Test-Path -LiteralPath "$base\Programs\AxiomPersonal\axiom.exe"))) {
        throw 'Cannot rule out an existing installation. The benchmark has been cancelled.'
    }
}
Confirm-TestIsolation
$id = [Guid]::NewGuid().ToString('N')
$testRoot = (New-Item -ItemType Directory -Path "$root\target\measure\$id").FullName
Copy-Item -LiteralPath $source.FullName -Destination $testRoot
$exe = Join-Path $testRoot $source.Name
if ($FilterCase) {
    if ($original) { throw 'Filter fixture only supports Lightning' }
    $plugDir = New-Item -ItemType Directory -Path "$testRoot/plugins"
    Copy-Item -LiteralPath "$($source.DirectoryName)/plugins/lightning-adblock.json" -Destination $plugDir
}
if ((Get-FileHash -LiteralPath $exe).Hash -ne $sha) { throw 'Incorrect binary copy' }
Write-Host "$Browser SHA-256 $sha"
if (!('LightningTestSite' -as [type])) { Add-Type -Path "$PSScriptRoot\Fixture.cs" }
$server = [LightningTestSite]::new()
$result = Join-Path $testRoot "$Browser-$Run.json"
Write-Host "Results will be saved to $result"
$results = [System.Collections.Generic.List[object]]::new()
$cpuCount = [Environment]::ProcessorCount
$os = [Environment]::OSVersion.Version.ToString()
$webview = $null
$geometry = $null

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

# Sum busy time for the browser process tree, including its GPU process.
# This is engine time (different engines may overlap), not a device percentage.
function Get-EngineTimes($processes) {
    $times = @{}
    try {
        $engines = Get-CimInstance -ClassName Win32_PerfRawData_GPUPerformanceCounters_GPUEngine -Property Name,RunningTime,Timestamp_Sys100NS -ErrorAction Stop
        foreach ($engine in $engines) {
            if ($engine.Name -match '^pid_(\d+)_' -and $processes.ContainsKey([int]$Matches[1])) {
                $times[$engine.Name] = $engine
            }
        }
    } catch { return @{} }
    return $times
}

function Save-BrowserCounters([Diagnostics.Process]$browserProc, [string]$stage, [int]$startup, [int]$ready, [int]$loading, [int]$seconds) {
    $rootId = $browserProc.Id
    $first = Get-BrowserCounters $browserProc
    $before = Get-EngineTimes $first
    Start-Sleep -Seconds $seconds
    $last = Get-BrowserCounters $browserProc
    $after = Get-EngineTimes $last
    $gpu = $null
    if ($before.Count -gt 0 -and $before.Count -eq $after.Count) {
        $gpu = 0.0
        foreach ($key in $after.Keys) {
            if (!$before[$key] -or $after[$key].RunningTime -lt $before[$key].RunningTime -or
                $after[$key].Timestamp_Sys100NS -le $before[$key].Timestamp_Sys100NS) { $gpu=$null; break }
            $gpu += 1000.0 * ($after[$key].RunningTime - $before[$key].RunningTime) /
                ($after[$key].Timestamp_Sys100NS - $before[$key].Timestamp_Sys100NS)
        }
    }
    $private = 0L
    $ws = 0L
    $commit = 0L
    $ticks = 0L
    $stable = 0
    foreach ($item in $last.Values) {
        $private += $item.WorkingSetPrivate
        $ws += $item.WorkingSet
        $commit += $item.PrivateBytes
        $previous = $first[[int]$item.IDProcess]
        if ($previous -and $item.ElapsedTime -eq $previous.ElapsedTime -and
            $item.PercentProcessorTime -ge $previous.PercentProcessorTime) {
            $ticks += $item.PercentProcessorTime - $previous.PercentProcessorTime
            $stable++
        }
    }
    $elapsed = $last[$rootId].Timestamp_Sys100NS - $first[$rootId].Timestamp_Sys100NS
    if ($elapsed -lt 1000000) { throw 'Invalid CPU measurement interval' }
    $cpu = if ($stable -eq $first.Count -and $stable -eq $last.Count) {
        [Math]::Round(100.0 * $ticks / $elapsed / $cpuCount, 4)
    }
    $row = [ordered]@{
        quick=$Quick.IsPresent; gpu_engine_ms_per_sec=$gpu; scenario=$stage; window_ms=$startup; ready_ms=$ready; pages_loaded_ms=$loading; unique_pages=$server.Loaded
        loaded_ids=@($server.LoadedIds); geometry=$script:geometry
        processes_start=$first.Count; processes=$last.Count; stable_pids=$stable; cpu_pct=$cpu
        sample_ms=[Math]::Round($elapsed / 1e4); private_ws_bytes=$private
        sum_ws_bytes=$ws; private_commit_bytes=$commit
        rust_private_ws_bytes=$last[$rootId].WorkingSetPrivate
    }
    if ($FilterCase) {
        $row.requests = $server.Requests
        $row.missed_ads = [int]$row.requests['/ads/banner.js'] + [int]$row.requests['/assets/ads/banner.js']
        $row.false_positives = 48 - $row.requests['/ads-news/app.js'] - $row.requests['/assets/app.js'] -
            $row.requests['/ads/accounts.json'] - $row.requests['/adserver/status.json']
    }
    $results.Add($row)
    [ordered]@{browser=$Browser; run=$Run; hash=$sha; size=$source.Length; os=$os; cpus=$cpuCount;
        webview2=$script:webview; results=$results} | ConvertTo-Json -Depth 6 | Set-Content -LiteralPath $result -Encoding utf8NoBOM
    Write-Host ($row | ConvertTo-Json -Compress)
}

function Invoke-BrowserTrial([string]$stage, [int]$tabs, [string]$slot, [switch]$Restore) {
    Confirm-TestIsolation
    $profile = Join-Path $testRoot $slot
    if (!$Restore) {
        $null = New-Item -ItemType Directory -Path $profile
        if ($FilterCase) {
            $server.ProbeAds = $true
            $sites = @()
            if ($FilterCase -eq 'except') { $sites = @('127.0.0.1') }
            @{enabled=($FilterCase -ne 'off');exceptions=$sites} | ConvertTo-Json | Set-Content -LiteralPath "$profile/adblock.json" -Encoding utf8NoBOM
        }
        if ($original) {
            @{onboarded=$true; usage_stats=$false; crash_reports=$false; check_updates=$false
              search_suggest=$false; adblock_updates=$false; double_search=$false; helper_ai=$false
              restore_tabs=$true; live_tabs=0; sleep_minutes=0; proxy_on=$false; adblock=$true
            } | ConvertTo-Json | Set-Content -LiteralPath "$profile\settings.json" -Encoding utf8NoBOM
        } else {
            # Axiom maximizes on a new profile. Match its viewport from first
            # paint without warming Core's WebView2 data or navigating a site.
            @{
                tabs=@(@{url=''; title=''})
                windows=@(@{active=0; tabs=1; maximized=$true})
            } | ConvertTo-Json -Depth 5 | Set-Content -LiteralPath "$profile\session.json" -Encoding utf8NoBOM
        }
    } else {
        $sessionPath = Join-Path $profile 'session.json'
        $inputSession = Get-Content -Raw -LiteralPath $sessionPath | ConvertFrom-Json
        $inputWindow = @($inputSession.windows)[0]
        if ($tabs -and $RestorePage) {
            $id = $RestorePage - 1
            if ($inputSession.tabs[$id].url -ne "http://127.0.0.1:$($server.Port)/page/$RestorePage") {
                throw 'Restore fixture page missing at the expected saved index'
            }
            if ($inputWindow.active -ne $id) {
                $inputWindow.active = $id
                if ($original) { $inputSession.active = $id }
                $inputSession | ConvertTo-Json -Depth 10 | Set-Content -LiteralPath $sessionPath -Encoding utf8NoBOM
                Write-Host "Aligned the saved active tab to fixture page $RestorePage for $stage"
            }
        }
        $activeUrl = $inputSession.tabs[$inputWindow.active].url
    }
    $launch = [Diagnostics.ProcessStartInfo]::new($exe)
    $launch.WorkingDirectory = $testRoot
    $launch.UseShellExecute = $false
    foreach ($key in @($launch.Environment.Keys)) {
        if ($key -match '^(WEBVIEW2|AXIOM|LIGHTNING)_') { $null = $launch.Environment.Remove($key) }
    }
    if ($original) {
        $launch.Environment['AXIOM_PROFILE'] = $profile
        $launch.Environment['AXIOM_NO_HANDOFF'] = '1'
        $launch.Environment['AXIOM_NO_STATS'] = '1'
    } else {
        $launch.Environment['LIGHTNING_PROFILE'] = $profile
        $launch.Environment['LIGHTNING_NO_UPDATES'] = '1'
    }
    if (!$Restore) {
        for ($i=1; $i -le $tabs; $i++) { $launch.ArgumentList.Add("http://127.0.0.1:$($server.Port)/page/$i") }
    }
    $server.Reset()
    $sw = [Diagnostics.Stopwatch]::StartNew()
    $browserProc = [Diagnostics.Process]::Start($launch)
    try {
        $window = $null
        do {
            $browserProc.Refresh()
            if ($browserProc.HasExited -or $sw.Elapsed.TotalSeconds -ge 30) { throw "$stage could not start" }
            $handle = $browserProc.MainWindowHandle
            if ([BenchmarkWindow]::IsVisible($handle, $browserProc.Id) -and $browserProc.MainWindowTitle -match 'Axiom') {
                if ($null -eq $window) { $window = $sw.ElapsedMilliseconds }
                if ([IO.File]::Exists("$profile\instance.json")) {
                    if (!$original) {
                        $instance = Get-Content -Raw -LiteralPath "$profile\instance.json" | ConvertFrom-Json
                        if ($instance.pid -ne $browserProc.Id -or $instance.ready -ne $true) {
                            throw 'Core readiness record does not identify the test process'
                        }
                    }
                    break
                }
            }
            Start-Sleep -Milliseconds 10
        } while ($true)
        $ready = $sw.ElapsedMilliseconds
        $script:geometry = [BenchmarkWindow]::Geometry($handle, $browserProc.Id)
        $expected = if ($Restore -and $tabs) { 1 } else { $tabs }
        while ($server.Loaded -lt $expected -and $sw.Elapsed.TotalSeconds -lt 40) { Start-Sleep -Milliseconds 20 }
        if ($server.Loaded -lt $expected) { throw "$stage has loaded only $($server.Loaded) pages" }
        $loading = if ($tabs) { $sw.ElapsedMilliseconds } else { 0 }
        $child = Get-CimInstance -ClassName Win32_Process -Filter "ParentProcessId=$($browserProc.Id) AND Name='msedgewebview2.exe'" |
            Where-Object { $_.CommandLine.Contains("$profile\webview", [StringComparison]::OrdinalIgnoreCase) } |
            Select-Object -First 1
        if (!$child -or !(Test-Path -LiteralPath "$profile\webview")) { throw 'WebView2 test profile is not verifiable' }
        $version = [Diagnostics.FileVersionInfo]::GetVersionInfo($child.ExecutablePath).FileVersion
        if ($script:webview -and $script:webview -ne $version) { throw 'WebView2 version changed during the run' }
        $script:webview = $version
        Start-Sleep -Seconds $(if ($Quick) {2} else {4})
        $expectedIds = if ($Restore -and $tabs) { [int]($activeUrl.Split('/')[-1]) } elseif ($tabs) { 1..$tabs }
        if (($server.LoadedIds -join ',') -ne ($expectedIds -join ',')) { throw "Unexpected loaded fixture pages in $stage" }
        Save-BrowserCounters $browserProc $stage $window $ready $loading $(if ($Quick) {2} else {5})
        if ($stage -eq 'tabs10') {
            Start-Sleep -Seconds $(if ($Quick) {5} else {20})
            Save-BrowserCounters $browserProc 'idle10' 0 0 0 $(if ($Quick) {5} else {10})
        }
    } finally {
        if (!$browserProc.HasExited) {
            $browserProc.Refresh()
            Write-Host "Closing isolated $stage, PID $($browserProc.Id): $($browserProc.MainWindowTitle)"
            if (![BenchmarkWindow]::RequestClose($handle, $browserProc.Id) -or !$browserProc.WaitForExit(10000)) {
                if (!$browserProc.HasExited -and $browserProc.MainModule.FileName -eq $exe -and
                    (Test-Path -LiteralPath "$profile\session.json") -and !(Test-Path -LiteralPath "$profile\instance.json")) {
                    Write-Warning "Shutdown timed out after session was saved. Ending our test process."
                    $browserProc.Kill()
                    $null = $browserProc.WaitForExit(3000)
                }
                if (!$browserProc.HasExited) { throw "Timeout closing isolated test PID $($browserProc.Id)." }
            }
        }
        $browserProc.Dispose()
    }
    $session = Get-Content -Raw -LiteralPath "$profile\session.json" | ConvertFrom-Json
    if ($session.tabs.Count -ne [Math]::Max(1, $tabs)) { throw "Unexpected tab count for $stage" }
    $windows = @($session.windows)
    if ($windows.Count -ne 1 -or $windows[0].tabs -ne $session.tabs.Count -or
        $windows[0].active -lt 0 -or $windows[0].active -ge $session.tabs.Count) {
        throw "Unexpected saved window for $stage"
    }
    if ($tabs -and @($session.tabs | Where-Object { !$_.url.StartsWith("http://127.0.0.1:$($server.Port)/page/") }).Count) {
        throw 'Unexpected URL in benchmark session'
    }
    Start-Sleep -Seconds 2
}
try {
    if ($FilterCase) {
        Invoke-BrowserTrial "filter-$FilterCase" 1 'mixed'
        return
    }
    Invoke-BrowserTrial 'new' 0 'empty'
    if (!$Smoke) {
        Invoke-BrowserTrial 'warm' 0 'empty' -Restore
        Invoke-BrowserTrial 'site' 1 'one'
        Invoke-BrowserTrial 'tabs5' 5 'five'
        Invoke-BrowserTrial 'tabs10' 10 'ten'
        Invoke-BrowserTrial 'restore10' 10 'ten' -Restore
    }
} finally { $server.Dispose() }
