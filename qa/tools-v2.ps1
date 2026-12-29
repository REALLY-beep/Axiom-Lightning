#requires -Version 7.2
param(
    [ValidatePattern('^[a-zA-Z0-9_-]+$')][string]$Run = 'tools-v2',
    [string]$Binary,
    [switch]$Media,
    [switch]$Services
)
$ErrorActionPreference = 'Stop'
$lightning = Split-Path -Parent $PSScriptRoot
if (!$Binary) { $Binary = Join-Path $lightning 'target/release/axiom-lightning.exe' }
$exe = (Get-Item -LiteralPath $Binary).FullName
if (![Text.Encoding]::ASCII.GetString([IO.File]::ReadAllBytes($exe)).Contains('LIGHTNING_TEST_DESKTOP')) {
    throw 'Build must support an isolated shortcut directory.'
}
# Do not launch an old build which might write to the real Downloads folder.
if (![Text.Encoding]::ASCII.GetString([IO.File]::ReadAllBytes($exe)).Contains('LIGHTNING_TEST_DOWNLOADS')) {
    throw 'Build must support LIGHTNING_TEST_DOWNLOADS before this scenario can run.'
}
$testRoot = (New-Item -ItemType Directory -Path "$lightning/target/tools-qa-$([guid]::NewGuid().ToString('N'))").FullName
$profile = (New-Item -ItemType Directory -Path "$testRoot/profile").FullName
$downloads = (New-Item -ItemType Directory -Path "$profile/downloads").FullName
$resultDirectory = (New-Item -ItemType Directory -Path "$PSScriptRoot/$Run" -Force).FullName
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes, System.Drawing.Common
Add-Type -Path "$PSScriptRoot/Window.cs"
Add-Type -TypeDefinition @'
using System;
using System.IO;
using System.Net;
using System.Net.Sockets;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;
using System.Threading.Tasks;

public sealed class ToolsFixture : IDisposable {
    private readonly TcpListener server = new TcpListener(IPAddress.Loopback, 0);
    private int attachments;
    public int Attachments => Volatile.Read(ref attachments);
    public int Port => ((IPEndPoint)server.LocalEndpoint).Port;
    public const string Filename = "lightning-tools-test.txt";
    public const string Payload = "Lightning tools QA test download";
    private const string Html = @"<!doctype html><html><head>
<meta charset='utf-8'><title>Lightning tools fixture</title>
<link rel='icon' href='data:,'>
<style>html,body{margin:0;padding:0;background:#fff;color:#111}
main{box-sizing:border-box;padding:24px;height:3200px}
footer{height:180px;background:#178647}</style></head>
<body><main><h1>Lightning tools fixture</h1>
<p id='dark'>Mode pending</p>
<a href='/attachment' download='lightning-tools-test.txt'>Download QA attachment</a>
</main><footer>Below the viewport</footer>
<script>
function refresh() {
  const filter = getComputedStyle(document.documentElement).filter;
  const output = document.getElementById('dark');
  const state = filter.includes('invert') ? 'Dark filter active' : 'Normal bright page';
  if (output.textContent !== state) output.textContent = state;
}
refresh(); setInterval(refresh, 125);
if (location.hash === '#media') {
  const output = document.createElement('p');
  const video = document.createElement('video');
  const canvas = document.createElement('canvas');
  canvas.width = 320; canvas.height = 180;
  const ctx = canvas.getContext('2d');
  video.muted = true;
  video.autoplay = true;
  document.querySelector('main').append(output, video);
  video.srcObject = canvas.captureStream(8);
  setInterval(() => {
    ctx.fillStyle = '#167c72';
    ctx.fillRect(0,0,320,180);
    ctx.fillStyle = '#fff';
    ctx.fillRect(Math.floor(Date.now()/20)%300,30,20,120);
    const msg = [video.readyState >= 2 ? 'Video ready' : 'Waiting',
      document.pictureInPictureElement ? 'PiP active' : 'PiP closed',
      speechSynthesis.speaking ? 'Speech active' : 'Speech idle'].join(' ');
    if (output.innerText !== msg) output.innerText = msg;
  },125);
}
</script></body></html>";

    public ToolsFixture() { server.Start(); _ = Serve(); }
    public void Dispose() => server.Stop();
    private async Task Serve() {
        try { while (true) _ = Reply(await server.AcceptTcpClientAsync()); }
        catch (ObjectDisposedException) { }
        catch (SocketException) { }
    }
    private async Task Reply(TcpClient client) {
        using (client)
        using (var deadline = new CancellationTokenSource(TimeSpan.FromSeconds(4)))
        try {
            var stream = client.GetStream();
            var buffer = new byte[8192];
            int n = 0; string req;
            do {
                int read = await stream.ReadAsync(buffer.AsMemory(n), deadline.Token);
                if (read == 0) return;
                req = Encoding.ASCII.GetString(buffer, 0, n += read);
            } while (n < buffer.Length && !req.Contains("\r\n\r\n"));
            bool file = req.StartsWith("GET /attachment HTTP/");
            bool page = req.StartsWith("GET /page HTTP/");
            if (file) Interlocked.Increment(ref attachments);
            string status = file || page ? "200 OK" : "404 Not Found";
            byte[] body = Encoding.UTF8.GetBytes(file ? Payload : page ? Html : "");
            string mime = file
                ? "text/plain; charset=utf-8\r\nContent-Disposition: attachment; filename=\"" + Filename + "\""
                : "text/html; charset=utf-8";
            var header = Encoding.ASCII.GetBytes("HTTP/1.1 " + status + "\r\nContent-Type: " + mime +
                "\r\nCache-Control: no-store\r\nConnection: close\r\nContent-Length: " + body.Length +
                "\r\nContent-Security-Policy: default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; img-src data:\r\n\r\n");
            await stream.WriteAsync(header.AsMemory(), deadline.Token);
            await stream.WriteAsync(body.AsMemory(), deadline.Token);
        } catch (IOException) { } catch (OperationCanceledException) { } catch (SocketException) { }
    }
}
public static class ToolsTray {
    [StructLayout(LayoutKind.Sequential)]
    struct IconIdentifier { public uint cbSize; public IntPtr hwnd; public uint id; public Guid guid; }
    [StructLayout(LayoutKind.Sequential)]
    struct Rect { public int left, top, right, bottom; }
    [DllImport("shell32.dll")] static extern int Shell_NotifyIconGetRect(ref IconIdentifier icon, out Rect rect);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr hwnd, out uint pid);
    [DllImport("user32.dll")] static extern bool ShowWindow(IntPtr hwnd, int action);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr hwnd);
    [DllImport("user32.dll")] public static extern bool IsIconic(IntPtr hwnd);
    private static void Validate(IntPtr hwnd, int pid) {
        if (GetWindowThreadProcessId(hwnd, out uint owner) == 0 || owner != pid)
            throw new InvalidOperationException("Unexpected window owner");
    }
    public static int IconStatus(IntPtr hwnd, int pid) {
        Validate(hwnd,pid);
        var icon = new IconIdentifier{ cbSize=(uint)Marshal.SizeOf<IconIdentifier>(), hwnd=hwnd, id=73 };
        return Shell_NotifyIconGetRect(ref icon,out _);
    }
    public static void Restore(IntPtr hwnd, int pid) { Validate(hwnd,pid); ShowWindow(hwnd,9); }
}
'@

# Import only the required test helpers. Do not run smoke.ps1's main scenario.
$errors = $null
$smoke = [System.Management.Automation.Language.Parser]::ParseFile("$PSScriptRoot/smoke.ps1", [ref]$null, [ref]$errors)
if ($errors) { throw "Cannot parse smoke.ps1: $errors" }
$helpers = 'Await','Find','Act','ReadText','Address','Snapshot','Pass','OpenSettingsTab','CloseSettingsTab'
$shared = @($smoke.EndBlock.Statements | Where-Object {
    $_ -is [System.Management.Automation.Language.FunctionDefinitionAst] -and $_.Name -in $helpers
})
if ($shared.Count -ne $helpers.Count) { throw 'Missing UI Automation helper in smoke.ps1' }
. ([scriptblock]::Create(($shared.Extent.Text -join [Environment]::NewLine)))
$scope = [System.Windows.Automation.TreeScope]::Descendants
$all = [System.Windows.Automation.Condition]::TrueCondition
$invoke = [System.Windows.Automation.InvokePattern]::Pattern
$expand = [System.Windows.Automation.ExpandCollapsePattern]::Pattern
$toggle = [System.Windows.Automation.TogglePattern]::Pattern
$value = [System.Windows.Automation.ValuePattern]::Pattern
$textPattern = [System.Windows.Automation.TextPattern]::Pattern
$script:stage = 'Initialization'
$script:browser = $null
$script:handle = [IntPtr]::Zero
$script:window = $null
$result = [ordered]@{
    binary_sha256 = (Get-FileHash -LiteralPath $exe).Hash
    automation = 'Windows UI Automation and owned HWND'
    steps = [Collections.Generic.List[string]]::new()
}

function Invoke-PageTool([string]$tool) {
    Act (Await 'the tools toolbar button' { Find -id toolsButton -kind Button })
    Act (Await "the $tool command" {
        $button = Find -id "tool-$tool" -kind Button
        if ($button -and $button.Current.IsEnabled) { $button }
    })
    $null = Await 'the tools popup to close' { !(Find -id toolsPanel) }
}
function Get-FixtureDocument {
    if ((Address) -ceq $pageUrl) { Find -name 'Lightning tools fixture' -kind Document }
}
function Set-PageTool([string]$tool,[bool]$enabled) {
    $box = Await "the $tool preference" { Find -id "toolToggle-$tool" -kind CheckBox }
    $goal = if ($enabled) { 'On' } else { 'Off' }
    if ($box.GetCurrentPattern($toggle).Current.ToggleState -ne $goal) { Act $box }
    $null = Await "the persisted $tool flag" {
        $file = Join-Path $profile 'library.json'
        if (!(Test-Path -LiteralPath $file)) { return }
        $library = Get-Content -Raw -LiteralPath $file | ConvertFrom-Json
        ($library.tools -contains $tool) -eq $enabled
    }
}
$fixture = $null
try {
    $fixture = [ToolsFixture]::new()
    $pageUrl = "http://127.0.0.1:$($fixture.Port)/page"
    if ($Media) { $pageUrl+='#media' }
    if ($Services) {
        $pageUrl='https://example.org/?test=discard#discard'
        Add-Type -Path "$PSScriptRoot/UiHarness.cs"
    }
    $launch = [Diagnostics.ProcessStartInfo]::new($exe)
    $launch.WorkingDirectory = $testRoot
    $launch.UseShellExecute = $false
    foreach ($key in @($launch.Environment.Keys)) {
        if ($key -match '^(WEBVIEW2|LIGHTNING|AXIOM)_') { $null = $launch.Environment.Remove($key) }
    }
    $launch.Environment['LIGHTNING_PROFILE'] = $profile
    $launch.Environment['LIGHTNING_TEST_DOWNLOADS'] = $downloads
    $launch.Environment['LIGHTNING_TEST_DESKTOP'] = '1'
    $launch.Environment['LIGHTNING_NO_UPDATES'] = '1'
    $launch.ArgumentList.Add($pageUrl)
    $script:browser = [Diagnostics.Process]::Start($launch)
    $script:handle = Await 'a visible window in the isolated profile' {
        $browser.Refresh()
        if ($browser.HasExited) { throw "Browser exited with code $($browser.ExitCode)" }
        if ($browser.MainWindowHandle -ne [IntPtr]::Zero -and (Test-Path -LiteralPath "$profile/instance.json")) {
            $browser.MainWindowHandle
        }
    }
    $script:window = [System.Windows.Automation.AutomationElement]::FromHandle($handle)
    if ($Services) {
        $null=Await 'the public test document' { Find -name 'Example Domain' -kind Document }
        OpenSettingsTab 'Плагины'
        foreach ($id in 'translate','gemini','lens') { Set-PageTool $id $true }
        CloseSettingsTab
        foreach ($answer in '7','6') {
            Act (Await 'the tools menu' { Find -id toolsButton -kind Button })
            Act (Await 'translation command' { Find -id tool-translate -kind Button })
            $dialog=Await 'owned translation confirmation' {
                foreach ($hwnd in [LightningQaInput]::ProcessWindows($browser.Id)) {
                    if ($hwnd -eq $handle) {continue}
                    $node=[System.Windows.Automation.AutomationElement]::FromHandle($hwnd)
                    if ($node.Current.Name -eq 'Lightning · Перевод на русский') {return $node}
                }
            }
            $prompt=ReadText $dialog
            if ($prompt -notmatch 'https://example\.org/' -or $prompt.Contains('discard')) { throw 'Unsafe translation prompt' }
            $ownedHandle=[IntPtr]$dialog.Current.NativeWindowHandle
            if (![LightningQaInput]::ReplyToTranslation($ownedHandle,$browser.Id,($answer -eq '6'))) {
                throw 'Cannot activate owned translation confirmation'
            }
            $null=Await 'close confirmation' { ![LightningWindow]::IsWindowVisible($ownedHandle) }
            if ($answer -eq '7') {
                $null=Await 'cancel keeps the original document' { (Address) -ceq $pageUrl -and (Find -name 'Example Domain' -kind Document) }
            }
        }
        $null=Await 'translator opened with only the public address' {
            $url=Address
            $url -like 'https://translate.google.com/translate?*' -and $url -notmatch 'discard' -and [uri]::UnescapeDataString($url).Contains('u=https://example.org/')
        }
        Pass 'Cancel translation, then explicitly confirm the stripped public fixture URL'
        Invoke-PageTool 'gemini'
        $null=Await 'Gemini entry point' { (Address) -like 'https://gemini.google.com/*' }
        Invoke-PageTool 'lens'
        $null=Await 'Google Images entry point' { (Address) -like 'https://images.google.com/*' }
        Pass 'Open Gemini and Images entry points without submitting content'
        $result.status='passed'
        return
    }
    $null = Await 'a bright document before enabling plugins' {
        (ReadText (Get-FixtureDocument)) -clike '*Normal bright page*'
    }
    if ($Media) {
        $null=Await 'playing silent local video' { (ReadText (Get-FixtureDocument)) -like '*Video ready*' }
        OpenSettingsTab 'Плагины'
        Set-PageTool 'pip' $true
        Set-PageTool 'read' $true
        CloseSettingsTab
        Invoke-PageTool 'pip'
        $null=Await 'native picture in picture' { (ReadText (Get-FixtureDocument)) -like '*PiP active*' }
        Invoke-PageTool 'pip'
        $null=Await 'leave picture in picture' { (ReadText (Get-FixtureDocument)) -like '*PiP closed*' }
        Pass 'Enter and exit picture in picture with a synthetic canvas stream'
        Invoke-PageTool 'read'
        $null=Await 'local speech synthesis' { (ReadText (Get-FixtureDocument)) -like '*Speech active*' }
        Invoke-PageTool 'read'
        $null=Await 'stop local speech synthesis' { (ReadText (Get-FixtureDocument)) -like '*Speech idle*' }
        Pass 'Start and stop the speech synthesizer on fixture text'
        $result.status='passed'
        return
    }
    OpenSettingsTab 'Плагины'
    Set-PageTool 'capture' $true
    CloseSettingsTab
    $doc = Await 'the test page after enabling Capture' { Get-FixtureDocument }
    $viewport = $doc.Current.BoundingRectangle.Height
    if ($viewport -lt 100 -or $viewport -ge 3200) { throw "Unexpected test viewport height $viewport" }
    Invoke-PageTool 'capture'
    $png = Await 'a readable full-page PNG in the isolated downloads folder' {
        $file = Get-ChildItem -LiteralPath $downloads -File -Filter 'Lightning-*.png' | Select-Object -First 1
        if (!$file) { return }
        try {
            $bitmap = [Drawing.Bitmap]::new($file.FullName)
            try {
                $foot = $bitmap.GetPixel([int]($bitmap.Width * .7),[int]($bitmap.Height * .98))
                @{ width = $bitmap.Width; height = $bitmap.Height; viewport = $viewport; footer = $foot.Name; file = $file }
            } finally { $bitmap.Dispose() }
        } catch { return }
    }
    $result.capture = @{ width=$png.width; height=$png.height; viewport=$viewport; footer=$png.footer }
    if ($png.height -le $viewport -or $png.height -lt 3380 -or $png.footer -ine 'ff178647') {
        throw "PNG is clipped or has no green footer: $($result.capture | ConvertTo-Json -Compress)"
    }
    Copy-Item -LiteralPath $png.file.FullName -Destination "$resultDirectory/01-full-page.png" -Force
    Pass 'A full-page PNG contains the footer far below the visible viewport'

    OpenSettingsTab 'Плагины'
    Set-PageTool 'dark' $true
    CloseSettingsTab
    Invoke-PageTool 'dark'
    $null = Await 'the test page to report an active dark filter' {
        (ReadText (Get-FixtureDocument)) -clike '*Dark filter active*'
    }
    Snapshot '02-dark'
    Pass 'The dark tool changes the computed page filter'
    OpenSettingsTab 'Плагины'
    Set-PageTool 'dark' $false
    CloseSettingsTab
    $null = Await 'restoration of the original page palette' {
        (ReadText (Get-FixtureDocument)) -clike '*Normal bright page*'
    }
    Snapshot '03-restored'
    Pass 'Disabling the dark plugin removes its page filter'

    $link = Await 'the loopback attachment link' {
        $document = Get-FixtureDocument
        if ($document) { Find -name 'Download QA attachment' -kind Hyperlink -within $document }
    }
    Act $link
    $download = Join-Path $downloads ([ToolsFixture]::Filename)
    $null = Await 'the exact attachment body under the isolated profile' {
        if ($fixture.Attachments -gt 0 -and (Test-Path -LiteralPath $download -PathType Leaf)) {
            try { [IO.File]::ReadAllText($download) -ceq [ToolsFixture]::Payload } catch { $false }
        }
    }
    $result.download_sha256 = (Get-FileHash -LiteralPath $download).Hash
    Act (Await 'the Downloads toolbar button' { Find -id downloadsButton -kind Button })
    $null = Await 'completed attachment in the downloads list' {
        $panel = Find -id downloadsPanel
        if ($panel) {
            $text = ReadText $panel
            $text.Contains([ToolsFixture]::Filename) -and $text.Contains('Скачано')
        }
    }
    Snapshot '04-download'
    Act (Find -id closeDownloads -kind Button)
    $null = Await 'close the downloads panel' { !(Find -id downloadsPanel) }
    Pass 'The loopback attachment is saved intact and marked complete in Downloads'

    $script:stage = 'Minimize the isolated browser window to the system tray'
    $result.tray_before = [ToolsTray]::IconStatus($handle,$browser.Id)
    Act (Find -name 'Свернуть' -kind Button)
    $null = Await 'the same process to remain alive with a hidden test window' {
        !$browser.HasExited -and ![ToolsTray]::IsWindowVisible($handle)
    }
    $null = Await 'Shell notification icon registration for the test HWND' {
        $result.tray_hidden = [ToolsTray]::IconStatus($handle,$browser.Id)
        $result.tray_hidden -ge 0
    }
    [ToolsTray]::Restore($handle,$browser.Id)
    $null = Await 'a restored, usable browser and removal of its tray icon' {
        $result.tray_restored = [ToolsTray]::IconStatus($handle,$browser.Id)
        [ToolsTray]::IsWindowVisible($handle) -and ![ToolsTray]::IsIconic($handle) -and
            $result.tray_restored -lt 0 -and (Get-FixtureDocument)
    }
    Snapshot '05-window-restored'
    Pass 'Minimizing registers the tray icon, ShowWindow restores the same window and removes its icon'
    Act (Await 'an enabled site install button' { Find -id installSite -kind Button })
    $shortcut = Await 'a shortcut in the private QA directory' {
        Get-ChildItem -LiteralPath $downloads -Filter '*.lnk' | Select-Object -First 1
    }
    $lnk = (New-Object -ComObject WScript.Shell).CreateShortcut($shortcut.FullName)
    if ($lnk.TargetPath -ine $exe -or $lnk.Arguments -notmatch '^--app ([0-9a-f]{32})$') { throw 'Unexpected site shortcut' }
    $appId = $Matches[1]
    if ((Get-Content -Raw -LiteralPath "$profile/apps/$appId.json" | ConvertFrom-Json) -cne $pageUrl) {
        throw 'Wrong application site'
    }
    $launch.ArgumentList.Clear()
    $launch.ArgumentList.Add('--app')
    $launch.ArgumentList.Add($appId)
    $site = [Diagnostics.Process]::Start($launch)
    try {
        $null = Await 'the separate site application window' {
            $site.Refresh()
            if ($site.MainWindowHandle -ne [IntPtr]::Zero) {
                $root = [System.Windows.Automation.AutomationElement]::FromHandle($site.MainWindowHandle)
                (Find -within $root -name 'Lightning tools fixture' -kind Document) -and !(Find -within $root -id address)
            }
        }
    } finally {
        if (!$site.HasExited) {
            $null = $site.CloseMainWindow()
            if (!$site.WaitForExit(5000)) { $site.Kill($true) }
        }
    }
    Pass 'An isolated shortcut opens the site in a separate application window'
    Act (Find -name 'Закрыть окно' -kind Button)
    if (!$browser.WaitForExit(10000) -or $browser.ExitCode -ne 0) { throw 'Unexpected test browser exit' }
    $result.status = 'passed'
} catch {
    $result.status = 'failed'
    $result.failure = "$($script:stage): $_"
    if ($browser -and !$browser.HasExited -and $handle -ne [IntPtr]::Zero -and [ToolsTray]::IsWindowVisible($handle)) {
        try { Snapshot 'failure' } catch { Write-Warning 'Could not save the failed test window' }
    }
    throw
} finally {
    if ($browser -and !$browser.HasExited) {
        $null = $browser.CloseMainWindow()
        if (!$browser.WaitForExit(3500)) { $browser.Kill($true) }
    }
    if ($fixture) { $fixture.Dispose() }
    $result | ConvertTo-Json -Depth 6 | Set-Content -LiteralPath "$resultDirectory/result.json" -Encoding utf8NoBOM
}
