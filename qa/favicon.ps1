#requires -Version 7.2
param([string]$Binary)

$ErrorActionPreference = 'Stop'
$lightning = Split-Path -Parent $PSScriptRoot
if (!$Binary) { $Binary = Join-Path $lightning 'target/release/axiom-lightning.exe' }
$exe = (Get-Item -LiteralPath $Binary).FullName
$testRoot = (New-Item -ItemType Directory -Path "$lightning/target/qa-favicon-$([Guid]::NewGuid().ToString('N'))").FullName
$profile = Join-Path $testRoot 'profile'
$resultDirectory = $testRoot

Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes, System.Windows.Forms, System.Drawing.Common
Add-Type -Path "$PSScriptRoot/Window.cs", "$PSScriptRoot/UiHarness.cs"
. "$PSScriptRoot/menu.ps1"

$helpers = @{
    'smoke.ps1' = 'Await', 'Find', 'Act', 'Address', 'Navigate', 'Snapshot'
    'core-v2.ps1' = 'Set-BrowserWindow', 'Open-CoreBrowser'
}
foreach ($source in $helpers.GetEnumerator()) {
    $errors = $null
    $ast = [System.Management.Automation.Language.Parser]::ParseFile(
        (Join-Path $PSScriptRoot $source.Key), [ref]$null, [ref]$errors)
    if ($errors) { throw "Cannot parse $($source.Key)" }
    $functions = @($ast.EndBlock.Statements | Where-Object {
        $_ -is [System.Management.Automation.Language.FunctionDefinitionAst] -and $_.Name -in $source.Value
    })
    if ($functions.Count -ne $source.Value.Count) { throw "Missing helpers in $($source.Key)" }
    . ([scriptblock]::Create(($functions.Extent.Text -join "`n")))
}

Add-Type -TypeDefinition @'
using System;
using System.IO;
using System.Net;
using System.Net.Sockets;
using System.Text;
using System.Threading.Tasks;

public sealed class LightningFaviconSite : IDisposable
{
    private readonly TcpListener server = new TcpListener(IPAddress.Loopback, 0);
    // Solid 48x48 PNGs, so the test can identify them in the rendered tab.
    private static readonly byte[] pink = Convert.FromBase64String(
        "iVBORw0KGgoAAAANSUhEUgAAADAAAAAwCAYAAABXAvmHAAAAAXNSR0IArs4c6QAAAARnQU1BAACxjwv8YQUAAAAJcEhZcwAADsMAAA7DAcdvqGQAAABQSURBVGhD7c+hDQAwDMCw/v90x/eAVSnAJCyzs3vZ/OGaBrQGtAa0BrQGtAa0BrQGtAa0BrQGtAa0BrQGtAa0BrQGtAa0BrQGtAa0BrQGtAelaeaHcxdUfAAAAABJRU5ErkJggg==");
    private static readonly byte[] green = Convert.FromBase64String(
        "iVBORw0KGgoAAAANSUhEUgAAADAAAAAwCAYAAABXAvmHAAAAAXNSR0IArs4c6QAAAARnQU1BAACxjwv8YQUAAAAJcEhZcwAADsMAAA7DAcdvqGQAAABsSURBVGhD1cgxEQAADAOh+DfdCngFHBvb4RKahCahSWgSmoQmoUloEpqEJqFJaBKahCahSWgSmoQmoUloEpqEJqFJaBKahCahSWgSmoQmoUloEpqEJqFJaBKahCahSWgSmoQmoUloEpqEJoF5f/zvADBlE1EAAAAASUVORK5CYII=");

    public int Port => ((IPEndPoint)server.LocalEndpoint).Port;
    public LightningFaviconSite() { server.Start(); _ = Listen(); }
    public void Dispose() => server.Stop();

    private async Task Listen()
    {
        try { while (true) _ = Respond(await server.AcceptTcpClientAsync()); }
        catch (SocketException) { }
        catch (ObjectDisposedException) { }
    }

    private static async Task Respond(TcpClient client)
    {
        using (client)
        try
        {
            var stream = client.GetStream();
            using var reader = new StreamReader(stream, Encoding.ASCII, false, 1024, true);
            var request = await reader.ReadLineAsync().WaitAsync(TimeSpan.FromSeconds(5));
            var parts = request?.Split(' ');
            if (parts == null || parts.Length < 2) return;
            for (var i = 0; i < 50; i++)
                if (String.IsNullOrEmpty(await reader.ReadLineAsync().WaitAsync(TimeSpan.FromSeconds(5)))) break;

            var path = parts[1];
            var type = "text/html; charset=utf-8";
            var status = "200 OK";
            byte[] content;
            switch (path)
            {
                case "/pink.png":
                case "/green.png":
                    type = "image/png";
                    content = path == "/pink.png" ? pink : green;
                    break;
                case "/page/1":
                    content = Encoding.UTF8.GetBytes("<!doctype html><title>Fixture with icon</title>"
                        + "<link id=icon rel=icon type=image/png href=/pink.png>"
                        + "<button onclick=\"document.getElementById('icon').href='/green.png'\">Change fixture icon</button> "
                        + "<a href='#target'>Same document</a><p id=target>Same document target</p>");
                    break;
                case "/page/2":
                    content = Encoding.UTF8.GetBytes("<!doctype html><title>Fixture without icon</title><h1>Local page</h1>");
                    break;
                default:
                    status = "404 Not Found";
                    content = Array.Empty<byte>();
                    break;
            }
            var header = Encoding.ASCII.GetBytes($"HTTP/1.1 {status}\r\nContent-Type: {type}\r\n"
                + $"Content-Length: {content.Length}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n");
            await stream.WriteAsync(header);
            await stream.WriteAsync(content);
        }
        catch (IOException) { }
        catch (TimeoutException) { }
        catch (SocketException) { }
    }
}
'@

$scope = [System.Windows.Automation.TreeScope]::Descendants
$invoke = [System.Windows.Automation.InvokePattern]::Pattern
$expand = [System.Windows.Automation.ExpandCollapsePattern]::Pattern
$toggle = [System.Windows.Automation.TogglePattern]::Pattern
$value = [System.Windows.Automation.ValuePattern]::Pattern
$script:main = $null
$script:window = $null
$script:stage = 'Initialization'
$fixture = [LightningFaviconSite]::new()
$secondFixture = $null
$steps = [Collections.Generic.List[string]]::new()

function Confirm-TabIcon([string]$title, [ValidateSet('pink','green','fallback')][string]$expected) {
    $null = Await "$title tab renders $expected" {
        $tab = Find -name $title -kind Button
        if (!$tab) { return $false }
        $bounds = MenuClientBounds $tab
        Snapshot "favicon-$expected"
        $image = [Drawing.Bitmap]::new((Join-Path $resultDirectory "favicon-$expected.png"))
        try {
            $pinkPixels = $greenPixels = 0
            $right = [Math]::Min($bounds.Right, [Math]::Min($image.Width, $bounds.Left + $bounds.Height * 2))
            for ($y = [Math]::Max(0, $bounds.Top); $y -lt [Math]::Min($image.Height, $bounds.Bottom); $y++) {
                for ($x = [Math]::Max(0, $bounds.Left); $x -lt $right; $x++) {
                    $pixel = $image.GetPixel($x, $y)
                    if ($pixel.R -gt 220 -and $pixel.G -lt 35 -and $pixel.B -gt 220) { $pinkPixels++ }
                    if ($pixel.R -lt 35 -and $pixel.G -gt 220 -and $pixel.B -lt 35) { $greenPixels++ }
                }
            }
            switch ($expected) {
                pink { $pinkPixels -ge 16 -and $greenPixels -eq 0 }
                green { $greenPixels -ge 16 -and $pinkPixels -eq 0 }
                fallback { $pinkPixels -eq 0 -and $greenPixels -eq 0 }
            }
        } finally { $image.Dispose() }
    }
    $steps.Add("$title renders $expected")
}

try {
    $baseUrl = "http://127.0.0.1:$($fixture.Port)/page/"
    Open-CoreBrowser -First
    Confirm-TabIcon 'Fixture with icon' pink
    Act (Await 'dynamic icon button' { Find -name 'Change fixture icon' -kind Button })
    Confirm-TabIcon 'Fixture with icon' green

    Act (Await 'same-document link' { Find -name 'Same document' -kind Hyperlink })
    $null = Await 'the fragment navigation' { (Address) -ceq ($baseUrl + '1#target') }
    Confirm-TabIcon 'Fixture with icon' green

    $secondFixture = [LightningFaviconSite]::new()
    $baseUrl = "http://127.0.0.1:$($secondFixture.Port)/page/"
    Navigate 2
    $null = Await 'the iconless fixture document' { Find -name 'Fixture without icon' -kind Document }
    Confirm-TabIcon 'Fixture without icon' fallback

    if (!$script:main.CloseMainWindow() -or !$script:main.WaitForExit(10000) -or $script:main.ExitCode -ne 0) {
        throw 'The test browser did not exit successfully'
    }
    [ordered]@{ binary_sha256 = (Get-FileHash -LiteralPath $exe).Hash; steps = $steps } |
        ConvertTo-Json | Set-Content -LiteralPath "$resultDirectory/result.json" -Encoding utf8NoBOM
    Get-Content -LiteralPath "$resultDirectory/result.json"
    Write-Host "Artifacts: $resultDirectory"
} finally {
    if ($script:main -and !$script:main.HasExited) { $script:main.Kill($true) }
    if ($secondFixture) { $secondFixture.Dispose() }
    $fixture.Dispose()
}
