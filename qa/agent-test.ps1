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
$resultDirectory = (New-Item -ItemType Directory -Force -Path (Join-Path $PSScriptRoot $Run)).FullName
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
<input id='private-password' type='password' value='QA-PASSWORD-SECRET-71c8'>
<input id='private-hidden' type='hidden' value='QA-HIDDEN-SECRET-71c8'>
<input id='private-file' type='file'>
<textarea id='private-textarea'>QA-TEXTAREA-SECRET-71c8</textarea>
<button id='apply' type='button' disabled>Apply {label}</button>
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

function StartAgentProcess([string]$session, [string[]]$command, [switch]$Stdio, [switch]$TopLevel) {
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
    $arguments = if ($TopLevel) { $command } else { @('agent', '--session', $session) + $command }
    foreach ($argument in $arguments) {
        $start.ArgumentList.Add($argument)
    }
    [Diagnostics.Process]::Start($start)
}

function StartAgentCommand([string]$session, [string[]]$command, [switch]$TopLevel) {
    $process = StartAgentProcess $session $command -TopLevel:$TopLevel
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

function ReceiveMcpReply($process, [int]$id, [switch]$ExpectInvalidArguments) {
    $clock = [Diagnostics.Stopwatch]::StartNew()
    while ($clock.ElapsedMilliseconds -lt $timeoutMs) {
        $remaining = [TimeSpan]::FromMilliseconds([Math]::Max(1, $timeoutMs - $clock.ElapsedMilliseconds))
        $line = $process.StandardOutput.ReadLineAsync().WaitAsync($remaining).GetAwaiter().GetResult()
        if ($null -eq $line) { throw "MCP stdio closed while waiting for request $id" }
        $reply = $line | ConvertFrom-Json -AsHashtable
        if ($reply.id -ne $id) { continue }
        if ($ExpectInvalidArguments) {
            if ($reply.jsonrpc -cne '2.0' -or $reply.error.code -ne -32602) { throw "Expected MCP Invalid params: $line" }
            return $reply.error
        }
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

function SetAgentPolicy([string]$origin, [bool]$capture, [bool]$pilot = $true, [bool]$interact = $true) {
    [ordered]@{
        enabled = $true
        origins = @($origin)
        interact = $interact
        capture = $capture
        downloads = $false
        pilot = $pilot
        confirm = $false
    } | ConvertTo-Json -Compress | Set-Content -LiteralPath (Join-Path $profile 'agent-policy.json') -Encoding utf8NoBOM
}

function ConfirmMap($expected, $actual) {
    if (($expected | ConvertTo-Json -Depth 20 -Compress) -cne ($actual | ConvertTo-Json -Depth 20 -Compress)) {
        throw 'CLI/MCP capabilities maps are not equal'
    }
    if ($actual.product -cne 'Axiom Lightning' -or !$actual.version -or
        $actual.platform.engine -cne 'WebView2' -or $actual.limits.domMatchesMax -ne 50 -or
        $actual.limits.domMatchesDefault -ne 20 -or $actual.limits.domSelectorChars -ne 256 -or
        $actual.mcp.resource -cne 'lightning://capabilities') { throw 'Unexpected capabilities content' }
    if ($actual.version -match '^0\.' -and $actual.stage -cne 'beta') { throw 'Pre-1.0 capabilities must report beta' }
    $domTool = @($actual.tools | Where-Object { $_.name -ceq 'dom' })
    if ($domTool.Count -ne 1 -or $domTool[0].readOnly -ne $true) { throw 'DOM tool must be read-only' }
}

function ConfirmDom($reply, [string]$expectedText) {
    if ($reply.count -ne 1 -or @($reply.matches).Count -ne 1 -or $reply.truncated -ne $false) {
        throw 'Expected one untruncated DOM match'
    }
    $element = $reply.matches[0]
    if ($element.tag -cne 'p' -or $element.id -cne 'feedback' -or $element.text -cne $expectedText -or
        $element.visible -ne $true -or $element.attrs.role -cne 'status' -or $element.rect.width -le 0) {
        throw "Unexpected DOM fixture match: $($reply | ConvertTo-Json -Depth 8 -Compress)"
    }
}

function CheckAgentMcp([string]$session, [string]$url, $active, $expectedMap, [string]$expectedText) {
    $mcp = StartAgentProcess $session @('mcp') -Stdio
    $stderr = $mcp.StandardError.ReadToEndAsync()
    try {
        SendMcpMessage $mcp @{ jsonrpc = '2.0'; id = 1; method = 'initialize'; params = @{
            protocolVersion = '2025-06-18'; capabilities = @{}; clientInfo = @{ name = 'lightning-qa'; version = '1' }
        } }
        $greeting = ReceiveMcpReply $mcp 1
        if ($greeting.protocolVersion -cne '2025-06-18' -or $greeting.serverInfo.name -cne 'axiom-lightning' -or
            !$greeting.capabilities.Contains('tools') -or !$greeting.capabilities.Contains('resources') -or
            $greeting.instructions -notmatch 'lightning://capabilities' -or $greeting.instructions -notmatch '\bdom\b') {
            throw 'Unexpected MCP initialize response'
        }
        SendMcpMessage $mcp @{ jsonrpc = '2.0'; method = 'notifications/initialized' }
        SendMcpMessage $mcp @{ jsonrpc = '2.0'; id = 2; method = 'tools/list'; params = @{} }
        $discovery = ReceiveMcpReply $mcp 2
        $names = @('capabilities','tabs','activate','close','open','inspect','dom','click','type','wait','screenshot','downloads','log','stop','run','plugin_validate','plugin_list','plugin_install','plugin_enable','plugin_disable','plugin_remove')
        if (Compare-Object $names @($discovery.tools | ForEach-Object { $_.name }) -CaseSensitive) {
            throw 'The MCP tool names do not match the CLI actions'
        }
        $domSchema = @($discovery.tools | Where-Object { $_.name -ceq 'dom' })[0].inputSchema
        if ($domSchema.additionalProperties -ne $false -or $domSchema.required -notcontains 'selector' -or
            $domSchema.properties.limit.maximum -ne 50 -or $domSchema.properties.selector.maxLength -ne 256) {
            throw 'DOM schema does not describe documented bounds'
        }
        SendMcpMessage $mcp @{ jsonrpc = '2.0'; id = 3; method = 'resources/list'; params = @{} }
        $resources = ReceiveMcpReply $mcp 3
        if (@($resources.resources).Count -ne 1 -or $resources.resources[0].uri -cne 'lightning://capabilities') {
            throw 'MCP capability resource not listed'
        }
        SendMcpMessage $mcp @{ jsonrpc = '2.0'; id = 4; method = 'resources/read'; params = @{uri='lightning://capabilities'} }
        $read = ReceiveMcpReply $mcp 4
        if (@($read.contents).Count -ne 1 -or $read.contents[0].mimeType -cne 'application/json') { throw 'Unexpected resource content' }
        ConfirmMap $expectedMap ($read.contents[0].text | ConvertFrom-Json -AsHashtable)
        SendMcpMessage $mcp @{ jsonrpc = '2.0'; id = 5; method = 'tools/call'; params = @{name='capabilities'; arguments=@{}} }
        $map = ReceiveMcpReply $mcp 5
        if ($map.isError -or @($map.content).Count -ne 1 -or $map.content[0].type -cne 'text') { throw 'MCP capabilities failed' }
        ConfirmMap $expectedMap ($map.content[0].text | ConvertFrom-Json -AsHashtable)
        SendMcpMessage $mcp @{ jsonrpc = '2.0'; id = 6; method = 'tools/call'; params = @{name='dom'; arguments=@{selector='#feedback'; limit=51}} }
        $null = ReceiveMcpReply $mcp 6 -ExpectInvalidArguments
        if ($url) {
            SendMcpMessage $mcp @{ jsonrpc = '2.0'; id = 7; method = 'tools/call'; params = @{ name = 'tabs'; arguments = @{} } }
            $tabResult = ReceiveMcpReply $mcp 7
            if ($tabResult.isError -or @($tabResult.content).Count -ne 1 -or $tabResult.content[0].type -cne 'text') {
                throw 'MCP tabs did not return text content'
            }
            ConfirmAgentTabs ($tabResult.content[0].text | ConvertFrom-Json -AsHashtable) $url $active
            SendMcpMessage $mcp @{ jsonrpc = '2.0'; id = 8; method = 'tools/call'; params = @{name='dom'; arguments=@{selector='#feedback'; limit=1}} }
            $dom = ReceiveMcpReply $mcp 8
            if ($dom.isError -or @($dom.content).Count -ne 1 -or $dom.content[0].type -cne 'text') { throw 'MCP dom failed' }
            ConfirmDom ($dom.content[0].text | ConvertFrom-Json -AsHashtable) $expectedText
        }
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

    $script:stage = 'Capabilities metadata in a clean profile before starting a session'
    $metadata = ReadAgentJson (CompleteAgentCommand (StartAgentCommand 'primary' @('capabilities') -TopLevel))
    ConfirmMap $metadata (ReadAgentJson (InvokeAgent 'primary' @('capabilities')))
    CheckAgentMcp 'primary' '' $null $metadata ''
    if (Test-Path -LiteralPath (Join-Path $profile 'agents')) { throw 'Static metadata created an agent session or profile folder' }
    WriteAgentPass 'CLI top-level and scoped capabilities and MCP resource/tool JSON agree before policy or worker exists; invalid MCP limit rejected'

    $script:stage = 'Agent is disabled in a clean profile'
    ConfirmAgentDenial 'primary' @('tabs','list') 'Agent disabled'
    SetAgentPolicy $origin $true
    WriteAgentPass 'The default policy denies the Agent until enabled'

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
    $formReply = InvokeAgent 'primary' @('dom','input')
    $form = ReadAgentJson $formReply
    if ($form.count -ne 4 -or @($form.matches).Count -ne 4 -or
        $formReply.stdout -match 'QA-PASSWORD-SECRET-71c8|QA-HIDDEN-SECRET-71c8' -or $formReply.stdout.Contains($value) -or
        @($form.matches | Where-Object {$_.attrs.Contains('value')}).Count) { throw 'DOM leaks synthetic form values or returned wrong count' }
    $limited = ReadAgentJson (InvokeAgent 'primary' @('dom','input','--limit','1'))
    if ($limited.count -ne 4 -or @($limited.matches).Count -ne 1 -or !$limited.truncated) { throw 'DOM limit/truncation wrong' }
    $textareaResult = InvokeAgent 'primary' @('dom','#private-textarea')
    if ($textareaResult.stdout.Contains('QA-TEXTAREA-SECRET-71c8')) {
        throw 'DOM direct textarea text leaks synthetic default form value'
    }
    # Read-only metadata omits direct form values, but static HTML value
    # attributes may still affect an arbitrary CSS selector's match count.
    $staticAttributeProbe = ReadAgentJson (InvokeAgent 'primary' @('dom',"input[value^='QA-PASSWORD-SECRET']"))
    $result.dom_static_attribute_match_count = $staticAttributeProbe.count
    if ($staticAttributeProbe.count) {
        $result.dom_limitation = 'CSS selector match counts can reveal whether a static HTML value attribute matches a supplied selector; not a guarantee against inference.'
        Write-Warning $result.dom_limitation
    }
    ConfirmAgentDenial 'primary' @('dom','[') 'Invalid selector'
    ConfirmAgentDenial 'primary' @('dom','#feedback','--limit','0') 'Invalid limit'
    $clicked = ReadAgentJson (InvokeAgent 'primary' @('click', $apply))
    if ($typed.performed -ne $true -or $clicked.performed -ne $true) { throw 'Type or click did not perform the action' }
    $waited = ReadAgentJson (InvokeAgent 'primary' @('wait','--text', $visibleText,'--timeout-ms','5000'))
    if ($waited.found -ne $true) { throw 'Wait did not see the delayed text after clicking' }
    $secondaryPage = ReadAgentJson (InvokeAgent 'secondary' @('inspect','--interactive'))
    if ($secondaryPage.text -cnotlike '*Ready secondary*' -or $secondaryPage.text.Contains($value)) {
        throw 'The primary input affected a second session'
    }
    WriteAgentPass 'Inspect finds the visible controls, click waits for the enabled button and wait sees the delayed result'
    ConfirmDom (ReadAgentJson (InvokeAgent 'primary' @('dom','#feedback'))) $visibleText
    ConfirmDom (ReadAgentJson (InvokeAgent 'secondary' @('dom','#feedback'))) 'Ready secondary'
    WriteAgentPass 'CLI DOM returns scoped text/visibility/rect, caps matches, rejects invalid selector/limit, omits synthetic form values, keeps inspect references usable'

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

    $script:stage = 'Verify MCP discovery and access to the existing CLI session'
    CheckAgentMcp 'primary' $mainUrl $primaryTab.id $metadata $visibleText
    WriteAgentPass 'MCP initializes over stdio, lists tools/resources, verifies capability map and reads live DOM in same isolated CLI session'

    $script:stage = 'Check the action log for entered or observed text'
    $logReply = InvokeAgent 'primary' @('log')
    $log = (ReadAgentJson $logReply).log
    if (!@($log).Count -or !($log -cmatch '^\d+ type ok$') -or
        ($log -cnotmatch '^\d+ [a-z]+ (?:ok|error)$')) { throw 'Expected only action names, times and outcomes in the log' }
    WriteAgentPass 'The action log records commands without entered text or fixture content'

    $script:stage = 'Stop one session and check that the other still has its tab'
    ConfirmAgentStop 'primary'
    ConfirmAgentTabs (ReadAgentJson (InvokeAgent 'secondary' @('tabs','list'))) $otherUrl $secondaryTab.id
    $empty = ReadAgentJson (InvokeAgent 'primary' @('tabs','list'))
    if (!$empty.Contains('tabs') -or @($empty.tabs).Count) { throw 'A stopped Agent session retained its tabs' }
    ConfirmAgentStop 'primary'
    ConfirmAgentStop 'secondary'
    WriteAgentPass 'Stopping one session clears its tabs without affecting another session'

    $script:stage = 'Verify screenshot and Skydive permissions are enforced'
    SetAgentPolicy $origin $false $false $false
    $null = InvokeAgent 'primary' @('open', $mainUrl)
    $ready = ReadAgentJson (InvokeAgent 'primary' @('wait','--text','Ready primary','--timeout-ms','5000'))
    if ($ready.found -ne $true) { throw 'Fixture did not load with capture disabled' }
    ConfirmDom (ReadAgentJson (InvokeAgent 'primary' @('dom','#feedback'))) 'Ready primary'
    CheckAgentMcp 'primary' $mainUrl ((ReadAgentJson (InvokeAgent 'primary' @('tabs','list'))).active) $metadata 'Ready primary'
    ConfirmAgentDenial 'primary' @('click','@1') 'Interaction disabled'
    ConfirmAgentDenial 'primary' @('screenshot') 'Screenshots disabled'
    ConfirmAgentDenial 'primary' @('run','[{"action":"tabs"}]') 'Skydive disabled'
    ConfirmAgentStop 'primary'
    WriteAgentPass 'Read-only policy permits DOM on CLI/MCP and rejects interaction, screenshot and Skydive'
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
