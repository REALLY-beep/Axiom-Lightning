#requires -Version 7.2
# Observe only the test WebView2 environment. Keep raw NetLog out of reports.
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$run = (New-Item -ItemType Directory -Path "$root/target/net-$([guid]::NewGuid().ToString('N'))").FullName
# The elevated test runner cannot rely on WebView2 environment overrides.
# Add one diagnostic flag only to a temporary copy. Keep the release untouched.
$log = Join-Path $run 'webview.json'
foreach ($item in '.cargo','Cargo.toml','Cargo.lock','build.rs','src','sdk','ui') {
    Copy-Item -LiteralPath "$root/$item" -Destination $run -Recurse
}
$source = Get-Content -LiteralPath "$run/src/view.rs" -Raw -Encoding utf8
$original = '.with_additional_browser_args("")'
if (!$source.Contains($original)) { throw 'Review the WebView2 arguments before testing' }
$debug = '.with_additional_browser_args(r#"--log-net-log="' + $log + '""#)'
$source.Replace($original, $debug) | Set-Content -LiteralPath "$run/src/view.rs" -Encoding utf8NoBOM -NoNewline
Add-Content -LiteralPath "$run/Cargo.toml" -Value @('','[[bin]]','name = "lightning-net-test"','path = "src/main.rs"')
Push-Location -LiteralPath $run
try {
    cargo build --locked --offline --target-dir "$root/target" --bin lightning-net-test
    if ($LASTEXITCODE) { throw 'Cannot build test browser' }
    $exe = (Copy-Item -PassThru -LiteralPath "$root/target/debug/lightning-net-test.exe" -Destination $run).FullName
} finally { Pop-Location }
Add-Type -Path "$root/bench/Fixture.cs"
$site = [LightningTestSite]::new()
try {
    $url = "http://127.0.0.1:$($site.Port)/page/1"
    $start = [Diagnostics.ProcessStartInfo]::new($exe)
    $start.WorkingDirectory = $run
    $start.UseShellExecute = $false
    foreach ($key in @($start.Environment.Keys)) {
        if ($key -match '^(LIGHTNING|WEBVIEW2|AXIOM)_') { $null = $start.Environment.Remove($key) }
    }
    $start.Environment['LIGHTNING_PROFILE'] = Join-Path $run 'test-profile'
    $start.ArgumentList.Add($url)
    $app = [Diagnostics.Process]::Start($start)
    try {
        $timer = [Diagnostics.Stopwatch]::StartNew()
        while (!$site.Loaded -and !$app.HasExited -and $timer.Elapsed.TotalSeconds -lt 12) {
            Start-Sleep -Milliseconds 200
        }
        if (!$site.Loaded) { throw 'Test page did not load' }
        Start-Sleep -Seconds 12
    } finally {
        $app.Refresh()
        if (!$app.HasExited) {
            $null = $app.CloseMainWindow()
            if (!$app.WaitForExit(5000)) { $app.Kill($true); throw 'Test browser failed to close' }
        }
    }
    Start-Sleep -Seconds 2
    $raw = Get-Content -LiteralPath $log -Raw -Encoding utf8
    $urls = [regex]::Matches($raw, '"url"\s*:\s*"(https?://[^"]+)"') | ForEach-Object { $_.Groups[1].Value }
    if ($urls -notcontains $url -or $urls -notcontains ($url.Replace('/page/', '/ready/'))) {
        throw 'Missing positive control in WebView2 NetLog'
    }
    $legacy = @('axiom-agent.axiom-browser.workers.dev','179-254-172-240.sslip.io','mylifeitsbest/axiom')
    $hits = @($legacy | Where-Object { $raw.Contains($_, [StringComparison]::OrdinalIgnoreCase) })
    [ordered]@{
        diagnostic_debug_build_sha256 = (Get-FileHash -LiteralPath $exe).Hash
        source_change = 'Temporary build only, additional WebView2 argument --log-net-log'
        scope = 'WebView2 NetLog, new test profile, local page load plus 12 seconds'
        local_page_and_callback_observed = $true
        observed_url_hosts = @($urls | ForEach-Object { ([uri]$_).Host } | Sort-Object -Unique)
        legacy_markers_checked = $legacy
        legacy_matches = $hits
    } | ConvertTo-Json | Tee-Object -FilePath "$PSScriptRoot/network.json"
    if ($hits.Count) { throw 'Unexpected Axiom integration in WebView2 log' }
} finally {
    $site.Dispose()
}
