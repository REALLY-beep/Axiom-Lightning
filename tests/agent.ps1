#requires -Version 7.2
param(
    [ValidatePattern('^[a-zA-Z0-9_-]+$')][string]$Run = 'agent-qa',
    [string]$Binary
)

$ErrorActionPreference = 'Stop'
$lightning = Split-Path -Parent $PSScriptRoot
if (!$Binary) { $Binary = Join-Path $lightning 'target/release/axiom-lightning.exe' }
$exe = (Get-Item -LiteralPath $Binary).FullName
$testRoot = (New-Item -ItemType Directory -Path (Join-Path $lightning "target/qa-agent-$([Guid]::NewGuid().ToString('N'))")).FullName
$profile = Join-Path $testRoot 'profile'
$resultDirectory = (New-Item -ItemType Directory -Force -Path (Join-Path $lightning "qa/$Run")).FullName
$result = [ordered]@{
    binary_sha256 = (Get-FileHash -LiteralPath $exe).Hash
    profile = $profile
    steps = [Collections.Generic.List[string]]::new()
}
$script:stage = 'Initialize the isolated Agent fixture'
$timeoutMs = 35000

Add-Type -TypeDefinition @'
using System;
using System.IO;
using System.Net;
using System.Net.Sockets;
using System.Text;
using System.Threading;
using System.Threading.Tasks;

public sealed class LightningAgentFixture : IDisposable
{
    private readonly TcpListener listener = new TcpListener(IPAddress.Loopback, 0);
    public int Port => ((IPEndPoint)listener.LocalEndpoint).Port;

    public LightningAgentFixture()
    {
        listener.Start();
        _ = Listen();
    }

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

            var fields = request.Split(' ');
            string page = fields.Length > 2 && fields[0] == "GET" ? fields[1] : "";
            string label = page == "/primary" ? "primary" : page == "/secondary" ? "secondary" : "";
            string body = label.Length == 0 ? "" : $@"<!doctype html><meta charset='utf-8'>
<title>Lightning Agent {label}</title><link rel='icon' href='data:,'>
<h1>Lightning Agent {label}</h1><label for='entry'>QA input {label}</label>
<input id='entry' type='text' autocomplete='off'>
<button id='apply' type='button' disabled>Apply {label}</button>
<input type='password' aria-label='Protected'><input type='file' aria-label='Upload'>
<a href='/secondary' download='test.html'>Save fixture</a>
<p id='feedback' role='status'>Ready {label}</p>
<script>
const entry = document.getElementById('entry');
const apply = document.getElementById('apply');
const feedback = document.getElementById('feedback');
entry.addEventListener('input', () => {{ setTimeout(() => {{ apply.disabled = !entry.value; }}, 900); }});
apply.addEventListener('click', () => {{
  const value = entry.value;
  setTimeout(() => {{ feedback.textContent = 'Applied {label}: ' + value; }}, 1400);
}});
</script>";
            var bytes = Encoding.UTF8.GetBytes(body);
            string status = label.Length == 0 ? "404 Not Found" : "200 OK";
            var headers = Encoding.ASCII.GetBytes($"HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\n" +
                "Content-Security-Policy: default-src 'none'; script-src 'unsafe-inline'; img-src data:\r\n" +
                $"Cache-Control: no-store\r\nConnection: close\r\nContent-Length: {bytes.Length}\r\n\r\n");
            await stream.WriteAsync(headers.AsMemory(), timeout.Token);
            await stream.WriteAsync(bytes.AsMemory(), timeout.Token);
        }
        catch (IOException) { }
        catch (SocketException) { }
        catch (OperationCanceledException) { }
    }
}
'@

function StartAgentProcess([string]$session, [string[]]$command, [switch]$Stdio) {
    $start = [Diagnostics.ProcessStartInfo]::new($exe)
    $start.WorkingDirectory = $testRoot
    $start.UseShellExecute = $false
    $start.CreateNoWindow = $true
    $start.RedirectStandardOutput = $true
    $start.RedirectStandardError = $true
    $start.RedirectStandardInput = $Stdio.IsPresent
    $start.StandardOutputEncoding = [Text.Encoding]::UTF8
    $start.StandardErrorEncoding = [Text.Encoding]::UTF8
    if ($Stdio) { $start.StandardInputEncoding = [Text.UTF8Encoding]::new($false) }
    foreach ($key in @($start.Environment.Keys)) {
        if ($key -match '^(WEBVIEW2|LIGHTNING|AXIOM)_') { $null = $start.Environment.Remove($key) }
    }
    $start.Environment['LIGHTNING_PROFILE'] = $profile
    $start.Environment['LIGHTNING_NO_UPDATES'] = '1'
    foreach ($argument in (@('agent', '--session', $session) + $command)) {
        $start.ArgumentList.Add($argument)
    }
    [Diagnostics.Process]::Start($start)
}

function StartAgentCommand([string]$session, [string[]]$command) {
    $process = StartAgentProcess $session $command
    @{
        process = $process
        stdout = $process.StandardOutput.ReadToEndAsync()
        stderr = $process.StandardError.ReadToEndAsync()
        description = "$session $($command[0])"
    }
}

function CloseTestProcess($process) {
    if (!$process) { return }
    try {
        if (!$process.HasExited) {
            $process.Kill()
            $null = $process.WaitForExit(3000)
        }
    } finally { $process.Dispose() }
}

function CompleteAgentCommand($started, [switch]$ExpectFailure) {
    try {
        if (!$started.process.WaitForExit($timeoutMs)) { throw "Agent command timed out ($($started.description))" }
        $stdout = $started.stdout.WaitAsync([TimeSpan]::FromSeconds(3)).GetAwaiter().GetResult()
        $stderr = $started.stderr.WaitAsync([TimeSpan]::FromSeconds(3)).GetAwaiter().GetResult()
        $code = $started.process.ExitCode
        if (!$ExpectFailure -and $code -ne 0) {
            throw "Agent command failed ($($started.description), code $code): $stderr $stdout"
        }
        if ($ExpectFailure -and $code -eq 0) { throw "Agent command unexpectedly succeeded ($($started.description))" }
        [pscustomobject]@{ stdout = $stdout; stderr = $stderr; code = $code }
    } finally {
        CloseTestProcess $started.process
        $started.process = $null
    }
}

function InvokeAgent([string]$session, [string[]]$command, [switch]$ExpectFailure) {
    CompleteAgentCommand (StartAgentCommand $session $command) -ExpectFailure:$ExpectFailure
}

function WriteAgentPass([string]$message) {
    $result.steps.Add($message)
    Write-Host "PASS $message"
}

function SendMcpMessage($process, [hashtable]$message) {
    $process.StandardInput.WriteLine(($message | ConvertTo-Json -Depth 12 -Compress))
    $process.StandardInput.Flush()
}

function ReceiveMcpReply($process, [int]$id) {
    $clock = [Diagnostics.Stopwatch]::StartNew()
    while ($clock.ElapsedMilliseconds -lt $timeoutMs) {
        $remaining = [TimeSpan]::FromMilliseconds([Math]::Max(1, $timeoutMs - $clock.ElapsedMilliseconds))
        $line = $process.StandardOutput.ReadLineAsync().WaitAsync($remaining).GetAwaiter().GetResult()
        if ($null -eq $line) { throw "MCP stdio closed while waiting for request $id" }
        $reply = $line | ConvertFrom-Json -AsHashtable
        if ($reply.id -ne $id) { continue }
        if ($reply.jsonrpc -cne '2.0' -or $reply.error -or !$reply.Contains('result')) {
            throw "Invalid MCP reply for request ${id}: $line"
        }
        return $reply.result
    }
    throw "MCP request $id timed out"
}

function ReadAgentJson($reply) {
    $reply.stdout | ConvertFrom-Json -AsHashtable
}

function GetAgentReference($inspection, [string]$name, [string]$role) {
    $element = @($inspection.elements | Where-Object { $_.name -ceq $name -and $_.role -ceq $role })
    if ($element.Count -ne 1 -or $element[0].ref -notmatch '^@[0-9]+$') {
        throw "Expected one interactive $role named '$name' in the local fixture"
    }
    $element[0].ref
}

function ConfirmAgentTabs($reply, [string]$url, $active) {
    if (!$reply.Contains('tabs') -or @($reply.tabs).Count -ne 1 -or
        $reply.tabs[0].url -cne $url -or $reply.active -ne $active -or $reply.tabs[0].id -ne $active) {
        throw 'The Agent session did not contain exactly its own active fixture tab'
    }
}

function ConfirmAgentStop([string]$session) {
    $stopped = ReadAgentJson (InvokeAgent $session @('stop'))
    if ($stopped.stopped -ne $true) { throw "Agent session $session did not stop" }
}

function ConfirmAgentDenial([string]$session, [string[]]$command, [string]$reason) {
    $reply = InvokeAgent $session $command -ExpectFailure
    if (!(($reply.stderr + $reply.stdout).Contains($reason))) {
        throw "The Agent failed $($command[0]) for a reason other than '$reason'"
    }
}

function SetAgentPolicy([string]$origin, [bool]$capture, [bool]$pilot = $true, [bool]$downloads = $false) {
    [ordered]@{
        enabled = $true
        origins = @($origin)
        interact = $true
        capture = $capture
        downloads = $downloads
        pilot = $pilot
        confirm = $false
    } | ConvertTo-Json -Compress | Set-Content -LiteralPath (Join-Path $profile 'agent-policy.json') -Encoding utf8NoBOM
}

function CheckAgentMcp([string]$session, [string]$url, $active) {
    $mcp = StartAgentProcess $session @('mcp') -Stdio
    $stderr = $mcp.StandardError.ReadToEndAsync()
    try {
        SendMcpMessage $mcp @{ jsonrpc = '2.0'; id = 1; method = 'initialize'; params = @{
            protocolVersion = '2025-06-18'; capabilities = @{}; clientInfo = @{ name = 'lightning-qa'; version = '1' }
        } }
        $greeting = ReceiveMcpReply $mcp 1
        if ($greeting.protocolVersion -cne '2025-06-18' -or $greeting.serverInfo.name -cne 'axiom-lightning' -or
            !$greeting.capabilities.Contains('tools') -or !$greeting.capabilities.Contains('resources') -or
            $greeting.instructions -notlike '*capabilities*') { throw 'Unexpected MCP initialize response' }
        SendMcpMessage $mcp @{ jsonrpc = '2.0'; method = 'notifications/initialized' }
        SendMcpMessage $mcp @{ jsonrpc = '2.0'; id = 2; method = 'tools/list'; params = @{} }
        $discovery = ReceiveMcpReply $mcp 2
        $names = @('capabilities','tabs','activate','close','open','inspect','dom','click','type','wait','screenshot','downloads','log','stop','run','plugin_validate','plugin_list','plugin_install','plugin_enable','plugin_disable','plugin_remove')
        if (Compare-Object $names @($discovery.tools | ForEach-Object { $_.name }) -CaseSensitive) {
            throw 'The MCP tool names do not match the CLI actions'
        }
        SendMcpMessage $mcp @{ jsonrpc = '2.0'; id = 10; method = 'resources/list'; params = @{} }
        $listed = ReceiveMcpReply $mcp 10
        if (@($listed.resources | Where-Object uri -CEQ 'lightning://capabilities').Count -ne 1) {
            throw 'MCP did not publish the capabilities resource'
        }
        SendMcpMessage $mcp @{ jsonrpc = '2.0'; id = 11; method = 'resources/read'; params = @{ uri = 'lightning://capabilities' } }
        $resource = ReceiveMcpReply $mcp 11
        if (($resource.contents[0].text | ConvertFrom-Json -AsHashtable).product -cne 'Axiom Lightning') {
            throw 'MCP capabilities resource returned unexpected data'
        }
        SendMcpMessage $mcp @{ jsonrpc = '2.0'; id = 12; method = 'tools/call'; params = @{ name = 'dom'; arguments = @{ selector = 'input'; limit = 10 } } }
        $domReply = ReceiveMcpReply $mcp 12
        if ($domReply.isError) { throw $domReply.content[0].text }
        $dom = $domReply.content[0].text | ConvertFrom-Json -AsHashtable
        if ($dom.count -ne 3 -or @($dom.matches).Count -ne 3 -or
            @($dom.matches | Where-Object { $_.Contains('value') }).Count) {
            throw 'MCP dom returned unexpected input summaries'
        }
        SendMcpMessage $mcp @{ jsonrpc = '2.0'; id = 3; method = 'tools/call'; params = @{ name = 'tabs'; arguments = @{} } }
        $tabResult = ReceiveMcpReply $mcp 3
        if ($tabResult.isError -or @($tabResult.content).Count -ne 1 -or $tabResult.content[0].type -cne 'text') {
            throw 'MCP tabs did not return text content'
        }
        ConfirmAgentTabs ($tabResult.content[0].text | ConvertFrom-Json -AsHashtable) $url $active
        $steps = @(
            @{action='type'; name='QA input primary'; text='Пример 42'}
            @{action='click'; name='Apply primary'}
            @{action='wait'; text='Applied primary: Пример 42'}
            @{action='inspect'}
        )
        SendMcpMessage $mcp @{jsonrpc='2.0';id=4;method='tools/call';params=@{name='run';arguments=@{steps=$steps}}}
        $run = ReceiveMcpReply $mcp 4
        if ($run.isError) { throw $run.content[0].text }
        $out = ($run.content[0].text | ConvertFrom-Json -AsHashtable).steps
        if ($out.Count -ne 4 -or !$out[2].found -or !$out[3].text.Contains('Пример 42')) { throw 'MCP scenario failed' }
        WriteAgentPass 'MCP runs Skydive by accessible names and reads the delayed Unicode response'
        $mcp.StandardInput.Close()
        if (!$mcp.WaitForExit(5000)) { throw 'MCP process did not exit after stdin EOF' }
        if ($mcp.ExitCode -ne 0) { throw "MCP process exited with $($mcp.ExitCode): $($stderr.GetAwaiter().GetResult())" }
    } finally { CloseTestProcess $mcp }
}

$fixture = $null
$otherFixture = $null
try {
    $fixture = [LightningAgentFixture]::new()
    $otherFixture = [LightningAgentFixture]::new()
    $origin = "http://127.0.0.1:$($fixture.Port)"
    $mainUrl = "$origin/primary"
    $otherUrl = "$origin/secondary"
    $outsideUrl = "http://127.0.0.1:$($otherFixture.Port)/primary"
    $null = New-Item -ItemType Directory -Path $profile

    $script:stage = 'Agent is disabled in a clean profile'
    $capabilities = ReadAgentJson (InvokeAgent 'primary' @('capabilities'))
    if ($capabilities.product -cne 'Axiom Lightning' -or $capabilities.access.modes -notcontains 'auto' -or
        @($capabilities.tools | Where-Object name -CEQ 'dom').Count -ne 1 -or
        (Test-Path -LiteralPath (Join-Path $profile 'agents'))) {
        throw 'Capabilities must describe tools without enabling or starting a session'
    }
    ConfirmAgentDenial 'primary' @('tabs','list') 'Agent disabled'
    if (Test-Path -LiteralPath (Join-Path $profile 'agents')) { throw 'A denied command created a session directory' }
    SetAgentPolicy $origin $true
    WriteAgentPass 'The default policy denies worker actions while static capabilities stay available'

    $script:stage = 'Open and inspect parallel, isolated Agent sessions'
    $initial = ReadAgentJson (InvokeAgent 'primary' @('tabs','list'))
    if (!$initial.Contains('tabs') -or @($initial.tabs).Count) { throw 'A fresh Agent session should have no tabs' }
    $first = StartAgentCommand 'primary' @('open', $mainUrl)
    try {
        $second = StartAgentCommand 'secondary' @('open', $otherUrl)
        $secondaryTab = ReadAgentJson (CompleteAgentCommand $second)
        $primaryTab = ReadAgentJson (CompleteAgentCommand $first)
    } finally { CloseTestProcess $first.process }
    if ($null -eq $primaryTab.id -or $null -eq $secondaryTab.id) { throw 'Open did not return tab IDs' }
    ConfirmAgentTabs (ReadAgentJson (InvokeAgent 'primary' @('tabs','list'))) $mainUrl $primaryTab.id
    ConfirmAgentTabs (ReadAgentJson (InvokeAgent 'secondary' @('tabs','list'))) $otherUrl $secondaryTab.id
    WriteAgentPass 'Concurrent sessions open distinct tabs and each list contains only its own tab'

    $script:stage = 'Reject an origin outside the Agent allowlist'
    ConfirmAgentDenial 'primary' @('open', $outsideUrl) 'Origin not allowed'
    ConfirmAgentTabs (ReadAgentJson (InvokeAgent 'primary' @('tabs','list'))) $mainUrl $primaryTab.id
    WriteAgentPass 'The Agent refuses a second reachable loopback origin outside the allowlist'

    $script:stage = 'Inspect, type, click and wait for the delayed fixture result'
    $ready = ReadAgentJson (InvokeAgent 'primary' @('wait','--text','Ready primary','--timeout-ms','5000'))
    if ($ready.found -ne $true) { throw 'The fixture did not become ready' }
    $inspected = ReadAgentJson (InvokeAgent 'primary' @('inspect','--interactive'))
    $entry = GetAgentReference $inspected 'QA input primary' 'textbox'
    $apply = GetAgentReference $inspected 'Apply primary' 'button'
    $value = 'QA synthetic text example 71c8'
    $visibleText = "Applied primary: $value"
    $typed = ReadAgentJson (InvokeAgent 'primary' @('type', $entry, $value))
    $clicked = ReadAgentJson (InvokeAgent 'primary' @('click', $apply))
    if ($typed.performed -ne $true -or $clicked.performed -ne $true) { throw 'Type or click did not perform the action' }
    $waited = ReadAgentJson (InvokeAgent 'primary' @('wait','--text', $visibleText,'--timeout-ms','5000'))
    if ($waited.found -ne $true) { throw 'Wait did not see the delayed text after clicking' }
    $secondaryPage = ReadAgentJson (InvokeAgent 'secondary' @('inspect','--interactive'))
    if ($secondaryPage.text -cnotlike '*Ready secondary*' -or $secondaryPage.text.Contains($value)) {
        throw 'The primary input affected a second session'
    }
    WriteAgentPass 'Inspect finds the visible controls, click waits for the enabled button and wait sees the delayed result'

    $script:stage = 'Query the main document with the read-only dom command'
    $dom = ReadAgentJson (InvokeAgent 'primary' @('dom', '#entry'))
    if ($dom.count -ne 1 -or @($dom.matches).Count -ne 1 -or $dom.matches[0].tag -cne 'input' -or
        $dom.matches[0].id -cne 'entry' -or $dom.matches[0].Contains('value') -or
        ($dom | ConvertTo-Json -Depth 8 -Compress).Contains($value)) {
        throw 'CLI dom returned unexpected or value-bearing input data'
    }
    $protected = ReadAgentJson (InvokeAgent 'primary' @('dom', 'input[type=password]', '--limit', '5'))
    if ($protected.count -ne 1 -or @($protected.matches).Count -ne 1 -or $protected.matches[0].Contains('value')) {
        throw 'CLI dom exposed a protected input'
    }
    WriteAgentPass 'dom returns bounded selector summaries without control values'

    $script:stage = 'Capture a PNG and inspect the downloads list'
    $pngPath = Join-Path $testRoot 'fixture.png'
    $shot = ReadAgentJson (InvokeAgent 'primary' @('screenshot', $pngPath))
    $bytes = [IO.File]::ReadAllBytes($pngPath)
    if ($shot.path -cne $pngPath -or $shot.bytes -ne $bytes.Length -or $bytes.Length -le 24 -or
        [Convert]::ToHexString($bytes, 0, 16) -cne '89504E470D0A1A0A0000000D49484452') { throw 'The screenshot is not a PNG file' }
    Copy-Item -LiteralPath $pngPath -Destination (Join-Path $resultDirectory '01-agent-fixture.png') -Force
    $downloads = ReadAgentJson (InvokeAgent 'primary' @('downloads','list'))
    if (!$downloads.Contains('downloads') -or @($downloads.downloads).Count) { throw 'Expected an empty downloads list' }
    WriteAgentPass 'Capture writes a PNG and the isolated session has no downloads'

    $script:stage = 'Run a Skydive sequence in the same session'
    $plan = ConvertTo-Json -InputObject @(@{action='wait'; text=$visibleText}, @{action='inspect'}) -Compress
    $ran = ReadAgentJson (InvokeAgent 'primary' @('run', $plan))
    if (@($ran.steps).Count -ne 2 -or $ran.steps[0].found -ne $true -or
        !(GetAgentReference $ran.steps[1] 'QA input primary' 'textbox')) { throw 'Skydive returned unexpected step results' }
    WriteAgentPass 'Skydive executes wait and inspect and returns both results in order'
    ConfirmAgentDenial 'primary' @('click',$apply) 'Stale reference'
    if ($ran.steps[1].elements.name -contains 'Protected' -or $ran.steps[1].elements.name -contains 'Upload') {
        throw 'Sensitive controls are exposed'
    }
    $invalidPlan = ConvertTo-Json -InputObject @(@{action='tabs'},@{action='wait';text='absent';timeout_ms=100},@{action='close';tab=$primaryTab.id}) -Compress
    ConfirmAgentDenial 'primary' @('run',$invalidPlan) 'Skydive step 2 failed'
    ConfirmAgentTabs (ReadAgentJson (InvokeAgent 'primary' @('tabs'))) $mainUrl $primaryTab.id
    WriteAgentPass 'Stale references fail, protected fields are skipped and an error stops subsequent steps'

    $extra = ReadAgentJson (InvokeAgent 'primary' @('open',$otherUrl))
    $null = InvokeAgent 'primary' @('activate',"$($primaryTab.id)")
    $activePage = ReadAgentJson (InvokeAgent 'primary' @('inspect'))
    if (!$activePage.text.Contains($visibleText)) { throw 'Did not activate the original tab' }
    $null = InvokeAgent 'primary' @('close',"$($extra.id)")
    ConfirmAgentTabs (ReadAgentJson (InvokeAgent 'primary' @('tabs'))) $mainUrl $primaryTab.id
    WriteAgentPass 'Multiple tabs in one session retain their state when switched and closed'

    $script:stage = 'Verify MCP discovery and access to the existing CLI session'
    CheckAgentMcp 'primary' $mainUrl $primaryTab.id
    WriteAgentPass 'MCP initializes over stdio, lists tools, serves capabilities/dom and reads the same scoped session as the CLI'

    $script:stage = 'Check the action log for entered or observed text'
    $logReply = InvokeAgent 'primary' @('log')
    $log = (ReadAgentJson $logReply).log
    if (!@($log).Count -or !($log -cmatch '^\d+ type ok$') -or
        ($log -cnotmatch '^\d+ [a-z]+ (?:ok|error)$')) { throw 'Expected only action names, times and outcomes in the log' }
    WriteAgentPass 'The action log records commands without entered text or fixture content'

    $script:stage = 'Stop one session and check that the other still has its tab'
    $waiting = StartAgentCommand 'primary' @('wait','--text','Never appears','--timeout-ms','30000')
    Start-Sleep -Milliseconds 550
    if ($waiting.process.HasExited) {throw 'The long wait exited before Stop'}
    ConfirmAgentStop 'primary'
    $null = CompleteAgentCommand $waiting -ExpectFailure
    WriteAgentPass 'Stop interrupts an in-flight wait without queuing behind it'
    ConfirmAgentTabs (ReadAgentJson (InvokeAgent 'secondary' @('tabs','list'))) $otherUrl $secondaryTab.id
    $empty = ReadAgentJson (InvokeAgent 'primary' @('tabs','list'))
    if (!$empty.Contains('tabs') -or @($empty.tabs).Count) { throw 'A stopped Agent session retained its tabs' }
    ConfirmAgentStop 'primary'
    ConfirmAgentStop 'secondary'
    WriteAgentPass 'Stopping one session clears its tabs without affecting another session'

    $script:stage = 'Verify screenshot and Skydive permissions are enforced'
    SetAgentPolicy $origin $false $false
    $null = InvokeAgent 'primary' @('open', $mainUrl)
    $ready = ReadAgentJson (InvokeAgent 'primary' @('wait','--text','Ready primary','--timeout-ms','5000'))
    if ($ready.found -ne $true) { throw 'Fixture did not load with capture disabled' }
    ConfirmAgentDenial 'primary' @('screenshot') 'Screenshots disabled'
    ConfirmAgentDenial 'primary' @('run','[{"action":"tabs"}]') 'Skydive disabled'
    $links = ReadAgentJson (InvokeAgent 'primary' @('inspect'))
    $null = InvokeAgent 'primary' @('click',(GetAgentReference $links 'Save fixture' 'link'))
    Start-Sleep -Milliseconds 550
    if (Test-Path (Join-Path $profile 'agents/session-primary/downloads')) { throw 'Download unexpectedly allowed' }
    ConfirmAgentStop 'primary'
    WriteAgentPass 'The Agent can browse while disabled screenshot and Skydive capabilities are rejected'
    $script:stage = 'Check that a permitted download is isolated'
    SetAgentPolicy $origin $false $false $true
    $null = InvokeAgent 'primary' @('open',$mainUrl)
    $links = ReadAgentJson (InvokeAgent 'primary' @('inspect'))
    $null = InvokeAgent 'primary' @('click',(GetAgentReference $links 'Save fixture' 'link'))
    for ($i=0; $i -lt 25; $i++) {
        Start-Sleep -Milliseconds 200
        $files = (ReadAgentJson (InvokeAgent 'primary' @('downloads'))).downloads
        if ($files.Count) {break}
    }
    if ($files.Count -ne 1 -or !$files[0].success -or $files[0].file -notmatch '^[0-9a-f]{32}\.download$' -or
        !(Test-Path (Join-Path $profile "agents/session-primary/downloads/$($files[0].file)"))) { throw 'Missing isolated download' }
    WriteAgentPass 'Only an explicitly enabled download is saved under a random .download name'
    $longWait = StartAgentCommand 'primary' @('wait','--text','Never appears','--timeout-ms','30000')
    Start-Sleep -Milliseconds 500
    SetAgentPolicy $origin $false $false
    if (!$longWait.process.WaitForExit(3000)) {throw 'Revoked policy did not interrupt wait'}
    $null = CompleteAgentCommand $longWait -ExpectFailure
    WriteAgentPass 'Revocation takes effect on a running session'
    $result.status = 'passed'
} catch {
    $result.status = 'failed'
    $result.failure = "$($script:stage): $_"
    throw
} finally {
    foreach ($session in 'primary','secondary') {
        try { ConfirmAgentStop $session } catch { Write-Warning "Cleanup of $session failed: $_" }
    }
    if ($otherFixture) { $otherFixture.Dispose() }
    if ($fixture) { $fixture.Dispose() }
    $result | ConvertTo-Json -Depth 6 | Set-Content -LiteralPath (Join-Path $resultDirectory 'result.json') -Encoding utf8NoBOM
}
