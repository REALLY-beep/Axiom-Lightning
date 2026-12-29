#requires -Version 7.2
# Explicit network test. Separate clean profile per page, no accounts, input
# simulation, foreground activation, desktop capture, or settings modifications.
param(
    [ValidatePattern('^[a-zA-Z0-9_-]+$')][string]$Run='dns-v2',
    [string]$Binary,
    [ValidateRange(10,90)][int]$TimeoutSeconds=30
)
$ErrorActionPreference='Stop'
$root = Split-Path -Parent $PSScriptRoot
if (!$Binary) { $Binary = Join-Path $root 'target/release/axiom-lightning.exe' }
$exe = (Get-Item -LiteralPath $Binary).FullName
$outDir = (New-Item -ItemType Directory -Path (Join-Path $PSScriptRoot $Run) -Force).FullName
$report=[ordered]@{sha256=(Get-FileHash -LiteralPath $exe).Hash;results=@();status='incomplete'}
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes
$docFilter=[System.Windows.Automation.PropertyCondition]::new(
    [System.Windows.Automation.AutomationElement]::ControlTypeProperty,
    [System.Windows.Automation.ControlType]::Document)
$scope=[System.Windows.Automation.TreeScope]::Descendants
$pattern=[System.Windows.Automation.TextPattern]::Pattern
$null = Get-Command Get-NetTCPConnection -ErrorAction Stop

function ReadSiteText([IntPtr]$Handle) {
    $window=[System.Windows.Automation.AutomationElement]::FromHandle($Handle)
    $texts=foreach ($doc in $window.FindAll($scope,$docFilter)) {
        if ($doc.Current.Name -eq 'Axiom Lightning') { continue }
        $doc.Current.Name
        $text=$null
        if ($doc.TryGetCurrentPattern($pattern,[ref]$text)) {
            $text.DocumentRange.GetText(12000)
        } else {
            foreach ($item in $doc.FindAll($scope,[System.Windows.Automation.Condition]::TrueCondition)) {
                $item.Current.Name
            }
        }
    }
    ($texts -join ' ') -replace '\s+',' '
}

function CheckTransport($Browser, $Row) {
    # Only examine connections owned by the fresh browser process. Never record
    # arbitrary remote addresses, domain lists, ports or process command lines.
    $sockets=@(Get-NetTCPConnection -OwningProcess $Browser.Id -ErrorAction SilentlyContinue)
    $ports=@($sockets | Where-Object { $_.LocalAddress -eq '127.0.0.1' -and $_.State -eq 'Listen' } |
        ForEach-Object { $_.LocalPort })
    if ($ports.Count) {
        $Row.listener=$true
        foreach ($s in $sockets) {
            if ($s.LocalAddress -eq '127.0.0.1' -and $s.RemoteAddress -eq '127.0.0.1' -and
                $s.State -eq 'Established' -and $s.LocalPort -in $ports) {
                $Row.webview_connection=$true
            }
        }
    }
    if ($sockets | Where-Object { $_.State -eq 'Established' -and $_.RemotePort -eq 443 }) {
        $Row.outbound_https=$true
    }
    if (!$Row.socks_flag) {
        $children=Get-CimInstance Win32_Process -Filter "ParentProcessId=$($Browser.Id) AND Name='msedgewebview2.exe'" -Property CommandLine
        foreach ($child in $children) {
            if ($child.CommandLine -match '--proxy-server=socks5://127\.0\.0\.1:\d+') { $Row.socks_flag=$true }
            if ($child.CommandLine -match '--host-resolver-rules=.*~NOTFOUND') { $Row.resolver_flag=$true }
        }
    }
}

function TestDnsPage([string]$Page, [string]$Url) {
    $profileId=[guid]::NewGuid().ToString('N')
    $base=Join-Path $root "target/qa-dns-$profileId"
    $active=(New-Item -ItemType Directory -Path (Join-Path $base "profiles/$profileId") -Force).FullName
    @{DnsTest=$profileId} | ConvertTo-Json -Compress | Set-Content -LiteralPath "$base/profiles.json" -Encoding utf8NoBOM
    '{"tools":["dns"]}' | Set-Content -LiteralPath "$active/library.json" -Encoding utf8NoBOM
    $launch=[Diagnostics.ProcessStartInfo]::new($exe)
    $launch.UseShellExecute=$false
    $launch.WorkingDirectory=$base
    foreach ($key in @($launch.Environment.Keys)) {
        if ($key -match '^(WEBVIEW2|LIGHTNING|AXIOM)_') { $null=$launch.Environment.Remove($key) }
    }
    $launch.Environment['LIGHTNING_PROFILE']=$base
    $launch.Environment['LIGHTNING_NO_UPDATES']='1'
    foreach ($arg in '--profile-id',$profileId,$Url) { $launch.ArgumentList.Add($arg) }
    $row=[ordered]@{
        url=$Url;profile_verified=$false;socks_flag=$false;resolver_flag=$false
        listener=$false;webview_connection=$false;outbound_https=$false
        page_loaded=$false;doh='unconfirmed';browser_error=$null
    }
    $report.results += $row
    $clock=[Diagnostics.Stopwatch]::StartNew()
    $browser=[Diagnostics.Process]::Start($launch)
    try {
        while ($clock.Elapsed.TotalSeconds -lt $TimeoutSeconds) {
            $browser.Refresh()
            if ($browser.HasExited) { throw "Test process exited with $($browser.ExitCode)" }
            if (!$row.profile_verified) {
                if (!(Test-Path -LiteralPath "$active/instance.json")) { Start-Sleep -Milliseconds 120; continue }
                $instance=Get-Content -Raw -LiteralPath "$active/instance.json" | ConvertFrom-Json
                if ($instance.pid -ne $browser.Id -or !$instance.ready) { throw 'Wrong test profile' }
                $row.profile_verified=$true
            }
            if (!$row.webview_connection -or !$row.outbound_https) { CheckTransport $browser $row }
            if ($browser.MainWindowHandle -ne [IntPtr]::Zero) {
                try { $text=ReadSiteText $browser.MainWindowHandle }
                catch [System.Windows.Automation.ElementNotAvailableException] { continue }
                if ($text -match 'ERR_[A-Z0-9_]+') { $row.browser_error=$Matches[0];break }
                if ($Page -eq 'example') {
                    if ($text -and $text -ne $lastSeen) {
                        Write-Host ('Example test document: '+$text.Substring(0,[Math]::Min($text.Length,300)))
                        $lastSeen=$text
                    }
                    $row.page_loaded = $text -match '(?i)Example Domain' -and $text -match '(?i)documentation examples|use in documentation'
                } else {
                    $row.page_loaded = $text -match '(?i)Using DNS over HTTPS|DNS over HTTPS \(DoH\)|Connected to 1\.1\.1\.1|Подключ[её]н.*1\.1\.1\.1|DNS через HTTPS'
                    if ($text -match '(?i)DNS (?:over|через) HTTPS(?:\s*\(DoH\))?[\s:–-]*(Yes|No|Да|Нет)\b') {
                        $row.doh=if ($Matches[1] -match '(?i)Yes|Да') {'yes'} else {'no'}
                    }
                }
            }
            if ($row.page_loaded -and $row.webview_connection -and $row.outbound_https -and
                ($Page -eq 'example' -or $row.doh -eq 'yes' -or $clock.Elapsed.TotalSeconds -gt 16)) { break }
            Start-Sleep -Milliseconds 350
        }
        $row.seconds=[Math]::Round($clock.Elapsed.TotalSeconds,2)
        $row.transport_observed=$row.webview_connection -and $row.outbound_https -and $row.socks_flag -and $row.resolver_flag
        Write-Host ($row | ConvertTo-Json -Compress)
    } finally {
        if (!$browser.HasExited) {
            $null=$browser.CloseMainWindow()
            if (!$browser.WaitForExit(5000)) { $browser.Kill($true);$null=$browser.WaitForExit(3000) }
        }
        $browser.Dispose()
    }
}

try {
    TestDnsPage 'example' 'https://example.org/'
    TestDnsPage 'cloudflare' 'https://1.1.1.1/help'
    $example,$cf=$report.results
    $report.status=if (!$example.page_loaded -or !$example.transport_observed) {'failed'}
        elseif (!$cf.page_loaded -or !$cf.transport_observed -or $cf.doh -ne 'yes') {'partial'}
        else {'passed'}
    if ($report.status -eq 'failed') { throw 'The isolated WebView2 transport or example.org navigation could not be verified' }
    if ($report.status -eq 'partial') { Write-Warning 'Cloudflare diagnostics did not independently confirm DoH. Do not claim end-to-end verification.' }
} finally {
    $report | ConvertTo-Json -Depth 5 | Set-Content -LiteralPath "$outDir/result.json" -Encoding utf8NoBOM
}
