Add-Type -TypeDefinition @'
using System;
using System.IO;
using System.Net;
using System.Net.Sockets;
using System.Text;
using System.Threading;
using System.Threading.Tasks;

public sealed class LightningMonitorFixture : IDisposable
{
    private const int TransferSize = 64 * 1024;
    private readonly TcpListener listener = new TcpListener(IPAddress.Loopback, 0);
    private readonly byte[] response = new byte[TransferSize];
    private int exchanges;

    private const string Page = @"<!doctype html><meta charset='utf-8'>
<title>Lightning monitor fixture</title><link rel='icon' href='data:,'>
<h1>Local network monitor fixture</h1><p>Loopback upload and download every 500 ms.</p>
<script>
const upload = new Uint8Array(64 * 1024);
async function exchange() {
  try {
    const response = await fetch('/exchange', {method: 'POST', body: upload, cache: 'no-store'});
    await response.arrayBuffer();
  } finally {
    setTimeout(exchange, 500);
  }
}
exchange();
</script>";

    public LightningMonitorFixture()
    {
        listener.Start();
        _ = Listen();
    }

    public int Port => ((IPEndPoint)listener.LocalEndpoint).Port;
    public int Exchanges => Volatile.Read(ref exchanges);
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
        using (var timeout = new CancellationTokenSource(TimeSpan.FromSeconds(6)))
        try
        {
            var stream = client.GetStream();
            var buffer = new byte[8192];
            int length = 0, end = -1;
            string headers = "";
            while (end < 0 && length < buffer.Length)
            {
                int read = await stream.ReadAsync(buffer.AsMemory(length), timeout.Token);
                if (read == 0) return;
                length += read;
                headers = Encoding.ASCII.GetString(buffer, 0, length);
                end = headers.IndexOf("\r\n\r\n", StringComparison.Ordinal);
            }
            if (end < 0) return;
            var lines = headers.Substring(0, end).Split("\r\n");
            if (lines[0].StartsWith("GET /traffic/1 HTTP/", StringComparison.Ordinal))
            {
                await Reply(stream, "200 OK", "text/html; charset=utf-8", Encoding.UTF8.GetBytes(Page), timeout.Token);
                return;
            }
            if (lines[0].StartsWith("POST /exchange HTTP/", StringComparison.Ordinal))
            {
                int contentLength = 0;
                foreach (string line in lines)
                    if (line.StartsWith("Content-Length:", StringComparison.OrdinalIgnoreCase))
                        int.TryParse(line.Substring("Content-Length:".Length), out contentLength);

                if (contentLength == TransferSize)
                {
                    int received = length - (end + 4);
                    while (received < contentLength)
                    {
                        int read = await stream.ReadAsync(buffer.AsMemory(0,
                            Math.Min(buffer.Length, contentLength - received)), timeout.Token);
                        if (read == 0) return;
                        received += read;
                    }
                    await Reply(stream, "200 OK", "application/octet-stream", response, timeout.Token);
                    Interlocked.Increment(ref exchanges);
                    return;
                }
            }
            await Reply(stream, "404 Not Found", "text/plain", Array.Empty<byte>(), timeout.Token);
        }
        catch (IOException) { }
        catch (SocketException) { }
        catch (OperationCanceledException) { }
    }

    private static async Task Reply(NetworkStream stream, string status, string contentType, byte[] body,
        CancellationToken token)
    {
        byte[] headers = Encoding.ASCII.GetBytes($"HTTP/1.1 {status}\r\nContent-Type: {contentType}\r\n" +
            "Content-Security-Policy: default-src 'none'; script-src 'unsafe-inline'; connect-src 'self'; img-src data:\r\n" +
            $"Cache-Control: no-store\r\nConnection: close\r\nContent-Length: {body.Length}\r\n\r\n");
        await stream.WriteAsync(headers.AsMemory(), token);
        await stream.WriteAsync(body.AsMemory(), token);
    }
}
'@

function GetVisibleMonitor {
    $button = Find -id netMonitor -kind Button
    if ($button -and !$button.Current.IsOffscreen -and !$button.Current.BoundingRectangle.IsEmpty) { $button }
}

function ConvertMonitorRate([string]$text) {
    if ($text -notmatch '\d+(?:[.,]\d+)?') { return }
    [double]::Parse($Matches[0].Replace(',', '.'), [Globalization.CultureInfo]::InvariantCulture)
}

function GetMonitorReading {
    $button = GetVisibleMonitor
    if (!$button) { return }
    $download = Find -id netDown -within $button
    $upload = Find -id netUp -within $button
    if ($download -and $upload -and !$download.Current.IsOffscreen -and !$upload.Current.IsOffscreen) {
        $downText = ReadText $download
        $upText = ReadText $upload
    }
    if ($null -eq (ConvertMonitorRate $downText) -or $null -eq (ConvertMonitorRate $upText)) {
        # Chromium can fold the inline spans into the parent button's accessible name.
        $name = ReadText $button
        if ($name -notmatch '(?:↓|При[ёе]м|Download)\s*:?\s*(?<down>\d+(?:[.,]\d+)?[^↑]*?)\s*(?:↑|Отправка|Upload)\s*:?\s*(?<up>\d+(?:[.,]\d+)?[^↓]*)') { return }
        $downText = $Matches.down.Trim()
        $upText = $Matches.up.Trim()
    }
    [ordered]@{ download = $downText; upload = $upText; down_rate = (ConvertMonitorRate $downText); up_rate = (ConvertMonitorRate $upText) }
}

function AwaitMonitorTraffic([string]$label) {
    $minimum = $monitorFixture.Exchanges + 2
    Await "nonzero upload and download from $label loopback traffic" {
        if ($monitorFixture.Exchanges -lt $minimum) { return }
        $reading = GetMonitorReading
        if ($reading -and $reading.down_rate -gt 0 -and $reading.up_rate -gt 0) { $reading }
    }
}

function CheckMonitorPlacement {
    $script:stage = 'The Monitor sits to the left of the window buttons'
    $monitor = (GetVisibleMonitor).Current.BoundingRectangle
    $minimize = (Find -name 'Свернуть' -kind Button).Current.BoundingRectangle
    if ($monitor.IsEmpty -or $minimize.IsEmpty -or $monitor.Right -gt ($minimize.Left + 2) -or
        $monitor.Bottom -le $minimize.Top -or $minimize.Bottom -le $monitor.Top) {
        throw 'The network Monitor is outside the window button row'
    }
}

function OpenMonitorSettings {
    OpenSettingsTab
    Act (Await 'the Plugins settings section' {
        $settings = Find -id settings
        if ($settings) { Find -name 'Плагины' -kind Button -within $settings }
    })
    Await 'the network Monitor preference checkbox' { Find -id networkToggle -kind CheckBox }
}

function ConfirmMonitorToggle([bool]$enabled) {
    $expected = if ($enabled) { 'On' } else { 'Off' }
    $null = Await "network Monitor preference is $expected" {
        $checkbox = Find -id networkToggle -kind CheckBox
        $checkbox -and $checkbox.GetCurrentPattern($toggle).Current.ToggleState -eq $expected
    }
}

function CheckMonitor {
    $monitorFixture = [LightningMonitorFixture]::new()
    $baseUrl = "http://127.0.0.1:$($monitorFixture.Port)/traffic/"
    $result.monitor_readings = [ordered]@{}
    try {
        OpenBrowser
        $null = Await 'the first complete interval in an idle browser' {
            $r = GetMonitorReading
            $r -and $r.down_rate -eq 0 -and $r.up_rate -eq 0
        }
        $http = [Net.Http.HttpClient]::new()
        try {
            $uri = "http://127.0.0.1:$($monitorFixture.Port)/exchange"
            $body = [Net.Http.ByteArrayContent]::new([byte[]]::new(65536))
            for ($i=0; $i -lt 16; $i++) {
                $reply = $http.PostAsync($uri, $body).GetAwaiter().GetResult()
                try { $null=$reply.EnsureSuccessStatusCode() } finally { $reply.Dispose() }
                Start-Sleep -Milliseconds 140
                $r = GetMonitorReading
                if (!$r -or $r.down_rate -ne 0 -or $r.up_rate -ne 0) {throw 'Non-browser traffic in the meter'}
            }
        } finally { $http.Dispose() }
        Pass 'Unrelated HTTP traffic in the PowerShell process leaves an idle browser at zero'
        CloseBrowser
        OpenBrowser -First
        $null = Await 'the local traffic fixture in the clean profile' {
            (Address) -ceq ($baseUrl + '1') -and (Find -name 'Lightning monitor fixture' -kind Document)
        }
        $null = Await 'the default network Monitor toolbar button' { GetVisibleMonitor }
        $result.monitor_readings.dark = AwaitMonitorTraffic 'the dark theme'
        CheckMonitorPlacement
        Snapshot '00-dark-monitor'
        Pass 'A clean profile shows nonzero download and upload to the left of the window buttons'

        OpenSettingsTab
        Act (Await 'the Appearance settings section' { Find -name 'Оформление' -kind Button })
        Act (Await 'the light theme control' { Find -name 'Светлая' -kind Button })
        $null = Await 'the light theme is selected' {
            $button = Find -name 'Светлая' -kind Button
            $button -and $button.GetCurrentPattern($toggle).Current.ToggleState -eq 'On'
        }
        CloseSettingsTab
        $result.monitor_readings.light = AwaitMonitorTraffic 'the light theme'
        CheckMonitorPlacement
        Snapshot '01-light-monitor'
        Pass 'Network readings remain visible in the light theme'

        Act (GetVisibleMonitor)
        $checkbox = Await 'click on the indicator opens the plugin preference' { Find -id networkToggle -kind CheckBox }
        Snapshot '01-plugin-settings'
        Pass 'Clicking the indicator opens the plugin setting'
        if ($Run -like '*-015' -or $Run -like '*-modes') {
            $access = Await 'Agent settings' { Find -id agentEnabled -kind CheckBox }
            if ($access.GetCurrentPattern($toggle).Current.ToggleState -ne 'Off') {throw 'Agent enabled by default'}
            foreach ($mode in 'Read','Confirm','Auto') {
                Act (Find -id "mode$mode" -kind Button)
                $savePolicy = Find -id agentSave -kind Button
                $savePolicy.SetFocus()
                Act $savePolicy
                $null = Await "native agent policy $mode" {
                    $file = Join-Path $profile 'agent-policy.json'
                    if (Test-Path -LiteralPath $file) {
                        $policy=Get-Content -Raw -LiteralPath $file | ConvertFrom-Json
                        $policy.enabled -and $policy.pilot -and $policy.mode -eq $mode -and
                          $policy.confirm -eq ($mode -ne 'Auto') -and $policy.interact -eq ($mode -ne 'Read') -and
                          $policy.capture -eq ($mode -ne 'Read') -and $policy.downloads -eq ($mode -ne 'Read') -and
                          $policy.origins.Count -eq 0 -and !(Find -id agentSave -kind Button).Current.IsEnabled
                    }
                }
            }
            Snapshot '01-agent-settings'
            Act (Find -id agentEnabled -kind CheckBox)
            Act (Find -id agentSave -kind Button)
            $null=Await 'disable agent' {!(Get-Content -Raw -LiteralPath (Join-Path $profile 'agent-policy.json') | ConvertFrom-Json).enabled}
            Pass 'Native UI saves all three agent modes with no pre-approved sites, then revokes access'
        }
        ConfirmMonitorToggle $true
        Act $checkbox
        ConfirmMonitorToggle $false
        CloseSettingsTab
        $null = Await 'the disabled Monitor disappears from the toolbar' { !(GetVisibleMonitor) }
        Snapshot '02-monitor-disabled'
        Pass 'Disabling Monitor in Plugins removes it from the toolbar'
        CloseBrowser

        $minimum = $monitorFixture.Exchanges + 2
        OpenBrowser
        $null = Await 'the restored fixture completes more traffic with Monitor disabled' {
            (Address) -ceq ($baseUrl + '1') -and $monitorFixture.Exchanges -ge $minimum
        }
        $script:stage = 'The Monitor remains hidden after restart'
        if (GetVisibleMonitor) { throw 'The disabled Monitor reappeared after restart' }
        $checkbox = OpenMonitorSettings
        ConfirmMonitorToggle $false
        Pass 'The switch stays off and the toolbar Monitor stays hidden after restart'

        Act $checkbox
        ConfirmMonitorToggle $true
        CloseSettingsTab
        $result.monitor_readings.reenabled = AwaitMonitorTraffic 'the re-enabled Monitor'
        CheckMonitorPlacement
        Snapshot '03-monitor-reenabled'
        Pass 'Re-enabling Monitor restores live upload and download readings'
        CloseBrowser
    } finally {
        $result.loopback_exchanges = $monitorFixture.Exchanges
        $monitorFixture.Dispose()
    }
}
