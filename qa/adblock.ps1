Add-Type -TypeDefinition @'
using System;
using System.Collections.Concurrent;
using System.IO;
using System.Net;
using System.Net.Sockets;
using System.Text;
using System.Threading;
using System.Threading.Tasks;

public sealed class LightningAdBlockFixture : IDisposable
{
    private readonly TcpListener listener = new TcpListener(IPAddress.Loopback, 0);
    private readonly ConcurrentDictionary<string,int> counts = new();
    private static readonly byte[] Banner = Convert.FromBase64String(
        "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAAAXNSR0IArs4c6QAAAARnQU1BAACxjwv8YQUAAAAJcEhZcwAADsMAAA7DAcdvqGQAAAANSURBVBhXY5Cb8P8/AAUqAq2kaUksAAAAAElFTkSuQmCC");

    private readonly string playerFixture;
    public LightningAdBlockFixture(string script)
    {
        playerFixture = script;
        listener.Start();
        _ = Listen();
    }

    public int Port => ((IPEndPoint)listener.LocalEndpoint).Port;
    public int Hits(string path) => counts.TryGetValue(path, out int hits) ? hits : 0;
    public void Dispose() => listener.Stop();

    private async Task Listen()
    {
        try { while (true) _ = Respond(await listener.AcceptTcpClientAsync()); }
        catch (SocketException) { }
        catch (ObjectDisposedException) { }
    }

    private async Task Respond(TcpClient client)
    {
        using (client)
        using (var timeout = new CancellationTokenSource(TimeSpan.FromSeconds(5)))
        try
        {
            var stream = client.GetStream();
            var buffer = new byte[8192];
            int length = 0;
            string request;
            do
            {
                int read = await stream.ReadAsync(buffer.AsMemory(length), timeout.Token);
                if (read == 0) return;
                length += read;
                request = Encoding.ASCII.GetString(buffer, 0, length);
            } while (!request.Contains("\r\n\r\n") && length < buffer.Length);

            var first = request.Split(' ');
            if (first.Length < 3 || first[0] != "GET") return;
            string path = first[1].Split('?')[0];
            bool document = request.IndexOf("\r\nSec-Fetch-Dest: document\r\n", StringComparison.OrdinalIgnoreCase) >= 0;
            string type = "text/html; charset=utf-8", status = "200 OK", content = "";
            if (path.StartsWith("/page/", StringComparison.Ordinal) && int.TryParse(path.Substring(6), out int id) && id >= 1 && id <= 5)
            {
                content = $@"<!doctype html><meta charset='utf-8'><title>Lightning AdBlock fixture {id}</title>
<link rel='icon' href='data:,'><h1>AdBlock fixture {id}</h1>
<p>Fixture ordinary content {id}</p><p id='banner-box' class='ad-banner'>Fixture advertisement {id}</p>
<p id='app-state'>Application script pending</p><p id='news-state'>News script pending</p>
<p id='banner-state'>Banner script pending</p><p id='image-state'>Banner image pending</p>
<img id='banner-image' src='/ads/banner.png' width='12' height='12' alt='Fixture test image'>
<p id='load-state'>Waiting for fixture resources</p><p id='cosmetic-state'>Waiting for banner visibility</p>
<a href='/ads/banner.js'>Open top-level fixture</a>
<button id='probe'>Check live filtering</button><p id='probe-state'></p>
<script defer src='/assets/app.js'></script><script defer src='/ads/banner.js'></script>
<script defer src='/ads-news/banner.js'></script>";
            }
            else if (path == "/page/6")
            {
                content = @"<!doctype html><meta charset='utf-8'><title>Player fixture</title>
<link rel='icon' href='data:,'><h1>Player fixture</h1>
<p id='result'>Testing player controls</p><main></main>
<script defer src='/assets/player.js'></script>";
            }
            else if (path == "/assets/player.js")
            {
                type = "text/javascript; charset=utf-8";
                content = playerFixture;
            }
            else if (path == "/ads/banner.js" && document)
            {
                content = "<!doctype html><meta charset='utf-8'><link rel='icon' href='data:,'>" +
                    "<title>AdBlock top-level fixture</title><p>Top-level fixture resource loaded</p>";
                path = "document:" + path;
            }
            else if (path == "/assets/app.js")
            {
                type = "text/javascript; charset=utf-8";
                content = @"document.getElementById('app-state').textContent = 'Application script ran';
const banner = document.getElementById('banner-box');
const cosmeticState = document.getElementById('cosmetic-state');
let probe = 0;
document.getElementById('probe').onclick = () => {
  const img = new Image();
  const id = ++probe;
  const report = () => {
    document.getElementById('probe-state').textContent = 'Probe ' + id + (img.naturalWidth ? ' loaded' : ' blocked');
    const late = document.createElement('p');
    late.className = 'ad-banner';
    late.textContent = 'Dynamic banner ' + id;
    document.body.append(late);
    document.getElementById('probe-state').textContent += late.checkVisibility() ? ' visible' : ' hidden';
  };
  img.onload = img.onerror = report;
  // Force a new request. A decoded image reused from memory has no network event.
  img.src = '/ads/live.png?probe=' + id;
};
function reportVisibility() {
  const visible = banner.checkVisibility({checkOpacity: true, checkVisibilityCSS: true});
  const description = visible ? 'Cosmetic banner visible' : 'Cosmetic banner hidden';
  if (cosmeticState.textContent !== description) cosmeticState.textContent = description;
}
addEventListener('load', () => {
  document.getElementById('image-state').textContent = document.getElementById('banner-image').naturalWidth
    ? 'Banner image loaded' : 'Banner image unavailable';
  document.getElementById('load-state').textContent = 'Fixture load completed';
  reportVisibility();
  setInterval(reportVisibility, 150);
});";
            }
            else if (path == "/ads/banner.js" || path == "/ads-news/banner.js")
            {
                type = "text/javascript; charset=utf-8";
                content = path == "/ads/banner.js" ? "document.getElementById('banner-state').textContent = 'Banner script ran';"
                    : "document.getElementById('news-state').textContent = 'News script ran';";
            }
            else if (path == "/ads/banner.png" || path == "/ads/live.png")
            {
                type = "image/png";
            }
            else { status = "404 Not Found"; }

            counts.AddOrUpdate(path, 1, (_, previous) => previous + 1);
            byte[] bytes = type == "image/png" ? Banner : Encoding.UTF8.GetBytes(content);
            var header = Encoding.ASCII.GetBytes($"HTTP/1.1 {status}\r\nContent-Type: {type}\r\n" +
                "Content-Security-Policy: default-src 'none'; script-src 'self'; img-src 'self' data:\r\n" +
                "Vary: Sec-Fetch-Dest\r\nCache-Control: no-store\r\nConnection: close\r\n" +
                $"Content-Length: {bytes.Length}\r\n\r\n");
            await stream.WriteAsync(header.AsMemory(), timeout.Token);
            await stream.WriteAsync(bytes.AsMemory(), timeout.Token);
        }
        catch (IOException) { }
        catch (SocketException) { }
        catch (OperationCanceledException) { }
    }
}
'@

function OpenAdBlockSettings {
    OpenSettingsTab
    Act (Await 'the Plugins settings section' {
        $settings = Find -id settings
        if ($settings) { Find -name 'Плагины' -kind Button -within $settings }
    })
    $null = Await 'the AdBlock settings controls' {
        (Find -id adblockToggle -kind CheckBox) -and (Find -id adblockExceptions -kind Edit) -and
            (Find -id adblockSave -kind Button) -and (Find -id adblockRefresh -kind Button)
    }
}

function SetAdBlockEnabled([bool]$enabled) {
    $checkbox = Find -id adblockToggle -kind CheckBox
    $expected = if ($enabled) { 'On' } else { 'Off' }
    if ($checkbox.GetCurrentPattern($toggle).Current.ToggleState -ne $expected) { Act $checkbox }
    $null = Await "AdBlock is $expected" {
        $current = Find -id adblockToggle -kind CheckBox
        $current -and $current.GetCurrentPattern($toggle).Current.ToggleState -eq $expected
    }
}

function ConfirmAdBlockPolicy([bool]$enabled, [string[]]$domains = @()) {
    $file = Join-Path $profile 'adblock.json'
    $null = Await 'AdBlock settings saved in the isolated profile' {
        if (!(Test-Path -LiteralPath $file)) { return }
        $saved = try { Get-Content -Raw -LiteralPath $file | ConvertFrom-Json -AsHashtable } catch { return }
        $saved.enabled -is [bool] -and $saved.enabled -eq $enabled -and $saved.exceptions -is [array] -and
            $saved.exceptions.Count -eq $domains.Count -and
            (($saved.exceptions -join "`n") -ceq ($domains -join "`n"))
    }
}

function SaveAdBlockException([string]$domain) {
    $field = Find -id adblockExceptions -kind Edit
    $field.GetCurrentPattern($value).SetValue($domain)
    $null = Await 'the edited AdBlock exceptions field' {
        (Find -id adblockExceptions -kind Edit).GetCurrentPattern($value).Current.Value -ceq $domain
    }
    Act (Find -id adblockSave -kind Button)
    $domains = if ($domain) { @($domain) } else { @() }
    ConfirmAdBlockPolicy $true $domains
}

function ReadAdBlockStats([string]$stage, $expected = $null, [long]$excepted = 0) {
    Act (Find -id adblockRefresh -kind Button)
    Start-Sleep -Milliseconds 300
    $pattern = 'Заблокировано запросов:\s*(\d+)'
    $exceptionPattern = 'Пропущено по исключениям:\s*(\d+)'
    $reading = Await "the AdBlock counter for $stage" {
        $skipped = [regex]::Match(((ReadText (Find -id adblockSkipped)) -join ' '), $exceptionPattern)
        if (!$skipped.Success) { $skipped = [regex]::Match(((ReadText (Find -id settings)) -join ' '), $exceptionPattern) }
        if (!$skipped.Success) { return }
        $result.adblock_exceptions[$stage] = [long]$skipped.Groups[1].Value
        if ($result.adblock_exceptions[$stage] -ne $excepted) { return }
        $label = [regex]::Match(((ReadText (Find -id adblockStats)) -join ' '), $pattern)
        if (!$label.Success) { $label = [regex]::Match(((ReadText (Find -id settings)) -join ' '), $pattern) }
        if ($label.Success) {
            $number = [long]$label.Groups[1].Value
            $result.adblock_counts[$stage] = $number
            if ($null -eq $expected -or $number -eq $expected) { @{ count = $number } }
        }
    }
    $reading.count
}

function TestAdBlockPage([int]$id, [string]$label, [bool]$blocked) {
    $paths = @('/assets/app.js', '/ads-news/banner.js', '/ads/banner.js', '/ads/banner.png')
    $previous = @{}
    foreach ($path in $paths) { $previous[$path] = $adBlockFixture.Hits($path) }
    Navigate $id
    $doc = Await "the loaded fixture and its ordinary content for $label" {
        $current = Find -name "Lightning AdBlock fixture $id" -kind Document
        if ($current -and (Address) -ceq ($baseUrl + $id)) {
            $text = ReadText $current
            if ($text -clike "*Fixture ordinary content $id*" -and $text -clike '*Application script ran*' -and
                $text -clike '*News script ran*' -and $text -clike '*Fixture load completed*') { $current }
        }
    }
    $null = Await "the banner resources and cosmetic filtering for $label" {
        $text = ReadText $doc
        $advert = Find -name "Fixture advertisement $id" -kind Text -within $doc
        $advertVisible = $advert -and !$advert.Current.IsOffscreen
        if ($blocked) {
            !$advertVisible -and $text -clike '*Cosmetic banner hidden*' -and
                $text -cnotlike '*Banner script ran*' -and $text -clike '*Banner image unavailable*'
        } else {
            $advertVisible -and $text -clike '*Cosmetic banner visible*' -and
                $text -clike '*Banner script ran*' -and $text -clike '*Banner image loaded*'
        }
    }
    $script:stage = "Check server request deltas for $label"
    $hits = [ordered]@{}
    foreach ($path in $paths) { $hits[$path] = $adBlockFixture.Hits($path) - $previous[$path] }
    $result.adblock_requests[$label] = $hits
    if ($hits['/assets/app.js'] -lt 1 -or $hits['/ads-news/banner.js'] -lt 1 -or
        ($blocked -and ($hits['/ads/banner.js'] -ne 0 -or $hits['/ads/banner.png'] -ne 0)) -or
        (!$blocked -and ($hits['/ads/banner.js'] -lt 1 -or $hits['/ads/banner.png'] -lt 1))) {
        throw "Unexpected fixture requests: $($hits | ConvertTo-Json -Compress)"
    }
    Snapshot ("{0:D2}-{1}" -f $id, $label)
    Pass "AdBlock $label leaves the page and allowed scripts working with the expected banner behavior"
}

function TestAdBlockTopLevel {
    $previous = $adBlockFixture.Hits('document:/ads/banner.js')
    $link = Await 'the link to the AdBlock top-level test address' { Find -name 'Open top-level fixture' -kind Hyperlink }
    Act $link
    $null = Await 'the top-level /ads/banner.js document loads while filtering is enabled' {
        $doc = Find -name 'AdBlock top-level fixture' -kind Document
        (Address) -ceq ($fixtureOrigin + '/ads/banner.js') -and $adBlockFixture.Hits('document:/ads/banner.js') -gt $previous -and
            (ReadText $doc) -clike '*Top-level fixture resource loaded*'
    }
    Pass 'A top-level navigation to the blocked subresource path still loads'
}

function TestAdBlockLive([int]$id, [int]$probe, [string]$label, [bool]$blocked) {
    $path = "/page/$id"
    $previous = $adBlockFixture.Hits('/ads/live.png')
    $banner = if ($blocked) { 'hidden' } else { 'visible' }
    $expected = if ($blocked) { "Probe $probe blocked hidden" } else { "Probe $probe loaded visible" }
    $doc = Await "the same document adopts the new cosmetic rules for $label" {
        $current = Find -name "Lightning AdBlock fixture $id" -kind Document
        if ($current -and (ReadText $current) -clike "*Cosmetic banner $banner*") { $current }
    }
    Act (Find -id probe -kind Button -within $doc)
    $null = Await "late image and banner for $label" { (ReadText $doc) -clike "*$expected*" }
    $hits = $adBlockFixture.Hits('/ads/live.png') - $previous
    $result.adblock_requests[$label] = @{ '/ads/live.png' = $hits }
    if ($hits -ne [int](!$blocked) -or $adBlockFixture.Hits($path) -ne 1) {
        throw "Unexpected live request count or page reload for $label"
    }
    Pass "AdBlock $label applies to existing banners, dynamic banners and new requests without reloading"
}

function TestAdBlockPlayer {
    Navigate 6
    $null = Await 'the local simulation of YouTube player controls' {
        $doc = Find -name 'Player fixture' -kind Document
        $doc -and (ReadText $doc) -clike '*Player simulation passed*'
    }
    Pass 'Local player simulation uses the production scripts and rules, no external video or account'
}

function CheckAdBlock {
    # The local fixture uses the production scripts directly. No special-case
    # test host or hostname override is present in the binary.
    $rules = Get-Content -Raw "$lightning/plugins/lightning-adblock.json" | ConvertFrom-Json
    $css = (($rules.hide + $rules.youtubeHide) -join ',') + '{display:none!important}'
    $apply = Get-Content -Raw "$lightning/src/plugins/adblock.js"
    $watch = Get-Content -Raw "$lightning/src/plugins/adblock-player.js"
    $simulation = Get-Content -Raw "$PSScriptRoot/adblock-player.js"
    $scriptText = "const apply = $apply; const watch = $watch; const css = $($css | ConvertTo-Json -Compress);`n$simulation"
    $adBlockFixture = [LightningAdBlockFixture]::new($scriptText)
    $fixtureOrigin = "http://127.0.0.1:$($adBlockFixture.Port)"
    $baseUrl = "$fixtureOrigin/page/"
    $result.adblock_counts = [ordered]@{}
    $result.adblock_exceptions = [ordered]@{}
    $result.adblock_requests = [ordered]@{}
    try {
        OpenBrowser
        OpenAdBlockSettings
        SetAdBlockEnabled $false
        $start = ReadAdBlockStats 'start'
        CloseSettingsTab
        TestAdBlockPage 1 'disabled-control' $false

        OpenAdBlockSettings
        $null = ReadAdBlockStats 'disabled-control' $start
        SetAdBlockEnabled $true
        ConfirmAdBlockPolicy $true
        CloseSettingsTab
        TestAdBlockLive 1 1 'live-enabled' $true
        TestAdBlockPage 2 'enabled' $true
        TestAdBlockTopLevel

        OpenAdBlockSettings
        $afterEnabled = ReadAdBlockStats 'enabled-and-top-level' ($start + 3)
        SaveAdBlockException '127.0.0.1'
        CloseSettingsTab
        TestAdBlockPage 3 'exception' $false
        TestAdBlockLive 3 1 'live-exception' $false

        OpenAdBlockSettings
        $null = ReadAdBlockStats 'exception' $afterEnabled 3
        SaveAdBlockException ''
        CloseSettingsTab
        TestAdBlockLive 3 2 'live-exception-removed' $true
        TestAdBlockPage 4 'exception-removed' $true

        OpenAdBlockSettings
        $afterRemoval = ReadAdBlockStats 'exception-removed' ($afterEnabled + 3) 3
        SetAdBlockEnabled $false
        ConfirmAdBlockPolicy $false
        CloseSettingsTab
        TestAdBlockLive 4 1 'live-disabled' $false
        TestAdBlockPage 5 'disabled' $false

        OpenAdBlockSettings
        $null = ReadAdBlockStats 'disabled' $afterRemoval 3
        Pass 'The refreshed counter includes each blocked resource once and stays unchanged for allowed traffic'
        CloseSettingsTab
        TestAdBlockPlayer
        CloseBrowser
    } finally { $adBlockFixture.Dispose() }
}
