#requires -Version 7.2
param(
    [ValidatePattern('^[a-zA-Z0-9_-]+$')][string]$Run = 'ai-tabs',
    [string]$Binary
)

$ErrorActionPreference = 'Stop'
$lightning = Split-Path -Parent $PSScriptRoot
if (!$Binary) { $Binary = Join-Path $lightning 'target/release/axiom-lightning.exe' }
$exe = (Get-Item -LiteralPath $Binary).FullName
$testRoot = (New-Item -ItemType Directory -Path "$lightning/target/qa-ai-tabs-$([Guid]::NewGuid().ToString('N'))").FullName
$profile = (New-Item -ItemType Directory -Path "$testRoot/profile").FullName
$resultDirectory = (New-Item -ItemType Directory -Force -Path "$PSScriptRoot/$Run").FullName

Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes, System.Windows.Forms, System.Drawing.Common
Add-Type -Path "$PSScriptRoot/Window.cs", "$PSScriptRoot/UiHarness.cs", "$lightning/bench/Fixture.cs"

# The source scripts have their own entry points. Load only shared declarations.
$helpers = [ordered]@{
    'smoke.ps1' = 'Await', 'Find', 'Act', 'ReadText', 'Address', 'Visit', 'FindTab', 'Snapshot', 'Pass'
    'core-v2.ps1' = 'Set-BrowserWindow', 'Open-CoreBrowser', 'Close-CoreBrowser', 'Open-Panel', 'Close-Panel', 'Find-PanelRow'
    'agent-test.ps1' = 'StartAgentProcess', 'StartAgentCommand', 'CompleteAgentCommand', 'CloseTestProcess', 'InvokeAgent', 'ReadAgentJson', 'ConfirmAgentStop'
}
foreach ($source in $helpers.GetEnumerator()) {
    $parseErrors = $null
    $path = Join-Path $PSScriptRoot $source.Key
    $ast = [System.Management.Automation.Language.Parser]::ParseFile($path, [ref]$null, [ref]$parseErrors)
    if ($parseErrors) { throw "Cannot parse $($source.Key): $parseErrors" }
    $functions = @($ast.EndBlock.Statements | Where-Object {
        $_ -is [System.Management.Automation.Language.FunctionDefinitionAst] -and $_.Name -in $source.Value
    })
    if ($functions.Count -ne $source.Value.Count) { throw "A required helper is missing from $($source.Key)" }
    . ([scriptblock]::Create(($functions.Extent.Text -join "`n")))
}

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
$timeoutMs = 35000
$result = [ordered]@{
    binary_sha256 = (Get-FileHash -LiteralPath $exe).Hash
    automation = 'Windows UI Automation and Agent CLI'
    steps = [Collections.Generic.List[string]]::new()
}

function Read-PersonalBookmark {
    $library = Get-Content -Raw -LiteralPath "$profile/library.json" | ConvertFrom-Json
    $bookmarks = @($library.bookmarks)
    if ($bookmarks.Count -ne 1 -or $bookmarks[0].url -cne ($baseUrl + '1')) {
        throw 'The personal library must contain exactly the bookmark for fixture page 1'
    }
    $bookmarks[0] | ConvertTo-Json -Depth 4 -Compress
}

function Confirm-PersonalState([string]$description) {
    Visit 1 1
    $null = Await "$description personal tab and bookmark" {
        (FindTab 1) -and (Find-PanelRow 'bookmarksBar' 'bookmark-' 1) -and
        (Find -id bookmarkToggle -name 'Удалить закладку' -kind Button)
    }
    $script:stage = "$description personal tab strip and persisted bookmark"
    $buttonType = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::ControlTypeProperty,
        [System.Windows.Automation.ControlType]::Button)
    $tabCloseButtons = @($script:window.FindAll($scope, $buttonType) | Where-Object {
        $_.Current.Name -match '^Закрыть вкладку «'
    })
    if ($tabCloseButtons.Count -ne 1) { throw "The personal tab strip has $($tabCloseButtons.Count) tabs" }
    if ((Read-PersonalBookmark) -cne $initialBookmark) { throw 'The original personal bookmark changed' }
}

function Open-AiPanel {
    Act (Await 'the separate AI tabs button' { Find -id aiButton -name 'Вкладки ИИ' -kind Button })
    Open-Panel 'aiPanel'
}

function Get-AiTab([int]$id) {
    $panel = Find -id aiPanel
    if ($panel) {
        Find -id "aiShow-0-$id" -kind Button -within $panel
    }
}

function Get-AiStop {
    $panel = Find -id aiPanel
    if ($panel) { Find -id 'aiStop-0' -name 'Остановить сеанс review' -kind Button -within $panel }
}

function Test-ReviewWorkerStopped {
    $lockPath = Join-Path $profile 'agents/session-review/host.lock'
    $lock = $null
    try {
        $lock = [IO.File]::Open($lockPath, 'Open', 'ReadWrite', 'ReadWrite')
        $lock.Lock(0, 1)
        $lock.Unlock(0, 1)
        return $true
    } catch [IO.IOException] {
        return $false
    } finally {
        if ($lock) { $lock.Dispose() }
    }
}

$fixture = $null
$agentStarted = $false
try {
    $fixture = [LightningTestSite]::new()
    $origin = "http://127.0.0.1:$($fixture.Port)"
    $baseUrl = "$origin/page/"
    @{ enabled = $true; origins = @($origin); confirm = $true } |
        ConvertTo-Json -Compress | Set-Content -LiteralPath "$profile/agent-policy.json" -Encoding utf8NoBOM

    # The first tab of a fresh native window has id 1.
    Open-CoreBrowser -First
    Visit 1 1
    Act (Await 'save the personal fixture tab as a bookmark' { Find -id bookmarkToggle -name 'Добавить закладку' -kind Button })
    $null = Await 'the personal bookmark on the bookmarks bar' { Find-PanelRow 'bookmarksBar' 'bookmark-' 1 }
    $initialBookmark = Read-PersonalBookmark
    Open-AiPanel
    if (Get-AiTab 1) { throw 'The AI panel lists a tab before the agent has run' }
    Close-Panel 'closeAI' 'aiPanel'
    Confirm-PersonalState 'Before starting the agent'
    Pass 'A fresh browser has its own first tab and bookmark and the AI panel has no tab'

    $script:stage = 'Open the separate Agent tab with the same numeric ID as the personal tab'
    $agentStarted = $true
    $agentTab = ReadAgentJson (InvokeAgent 'review' @('open', ($baseUrl + '2')))
    if ($agentTab.id -ne 1 -or $agentTab.url -cne ($baseUrl + '2')) { throw 'Agent open did not return tab 1 on fixture page 2' }
    Confirm-PersonalState 'After opening Agent tab 1'
    Open-AiPanel
    $null = Await 'Agent tab 1 under session review in the AI panel' {
        (Get-AiTab 1) -and (Get-AiStop)
    }
    Snapshot '01-ai-tab-in-separate-panel'
    Pass 'Opening Agent tab 1 leaves the existing personal tab and bookmark intact and lists the Agent tab in the AI panel'

    Act (Get-AiTab 1)
    $preview = Await 'separate visible agent window with the correct document' {
        $worker = Get-Process -Name 'axiom-lightning' -ErrorAction SilentlyContinue |
            Where-Object { $_.Path -eq $exe -and $_.MainWindowTitle -ceq 'Lightning · ИИ · review' } |
            Select-Object -First 1
        if ($worker -and $worker.Id -ne $script:main.Id) {
            $node = [System.Windows.Automation.AutomationElement]::FromHandle($worker.MainWindowHandle)
            if (Find -within $node -name 'Lightning test 2' -kind Document) { return $worker }
        }
    }
    $previewHandle = $preview.MainWindowHandle
    if (!$preview.CloseMainWindow()) { throw 'Unable to hide the agent preview' }
    $null = Await 'a hidden but running worker' {
        ![LightningWindow]::IsWindowVisible($previewHandle) -and !(Test-ReviewWorkerStopped)
    }
    Confirm-PersonalState 'After hiding the preview'
    Open-AiPanel
    $null = Await 'the agent tab after hiding the preview' { Get-AiTab 1 }
    Pass 'Preview opens in its own window and hiding it preserves both tabs'

    $aiClose = Await 'the AI tab 1 close command' { Find -id 'aiClose-0-1' -kind Button }
    Act $aiClose
    $null = Await 'the AI panel remains open with Agent tab 1 removed' {
        (Find -id aiPanel) -and !(Get-AiTab 1)
    }
    $script:stage = 'Verify that closing via UI removed the live Agent tab'
    $listed = ReadAgentJson (InvokeAgent 'review' @('tabs', 'list'))
    if (!$listed.Contains('tabs') -or @($listed.tabs).Count -ne 0) { throw 'Agent tab 1 remained open after UI close' }
    Close-Panel 'closeAI' 'aiPanel'
    Confirm-PersonalState 'After closing Agent tab 1'
    Pass 'Closing Agent tab 1 through the AI panel leaves the personal tab and bookmark intact'

    $script:stage = 'Open another tab before stopping review'
    $secondTab = ReadAgentJson (InvokeAgent 'review' @('open', ($baseUrl + '3')))
    if (!$secondTab.id -or $secondTab.url -cne ($baseUrl + '3')) { throw 'The review session could not open its next fixture tab' }
    Open-AiPanel
    $null = Await 'the live Agent tab before stopping the session' { Get-AiTab $secondTab.id }
    Act (Await 'the Stop control for the review session' { Get-AiStop })
    $null = Await 'the review session and its AI tab are absent from the panel' {
        (Find -id aiPanel) -and !(Get-AiStop) -and !(Get-AiTab $secondTab.id)
    }
    $null = Await 'the review worker has received a stop request' {
        Test-Path -LiteralPath "$profile/agents/session-review/stop"
    }
    $null = Await 'the review worker released its session lock' { Test-ReviewWorkerStopped }
    Close-Panel 'closeAI' 'aiPanel'
    Confirm-PersonalState 'After stopping the review session'
    Pass 'Stopping review removes its live Agent tab and keeps the personal tab and bookmark intact'

    Close-CoreBrowser
    $script:stage = 'Verify the persisted personal session after closing the browser'
    $saved = Get-Content -Raw -LiteralPath "$profile/session.json" | ConvertFrom-Json
    if (@($saved.tabs).Count -ne 1 -or $saved.tabs[0].url -cne ($baseUrl + '1') -or
        @($saved.windows).Count -ne 1 -or $saved.windows[0].active -ne 0 -or $saved.windows[0].tabs -ne 1) {
        throw 'The personal session does not contain exactly the original active tab'
    }
    if ((Read-PersonalBookmark) -cne $initialBookmark) { throw 'The original personal bookmark changed on disk' }
    Pass 'The persisted personal session and bookmark contain only the original fixture page'
    $result.status = 'passed'
} catch {
    $result.status = 'failed'
    $result.failure = "$($script:stage): $_"
    if ($script:browser -and !$script:browser.HasExited -and $script:handle -ne [IntPtr]::Zero) {
        try { Snapshot 'failure' } catch { Write-Warning "Screenshot failed: $_" }
    }
    throw
} finally {
    if ($agentStarted) {
        try { ConfirmAgentStop 'review' } catch { Write-Warning "Agent fixture cleanup failed: $_" }
    }
    if ($script:main -and !$script:main.HasExited) {
        try {
            $null = $script:main.CloseMainWindow()
            if (!$script:main.WaitForExit(3000)) { $script:main.Kill($true) }
        } catch { Write-Warning "Browser fixture cleanup failed: $_" }
    }
    if ($fixture) { $fixture.Dispose() }
    $result | ConvertTo-Json -Depth 6 | Set-Content -LiteralPath "$resultDirectory/result.json" -Encoding utf8NoBOM
}
