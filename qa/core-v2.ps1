#requires -Version 7.2
param(
    [ValidatePattern('^[a-zA-Z0-9_-]+$')][string]$Run = 'core-v2',
    [string]$Binary
)

$ErrorActionPreference = 'Stop'
$lightning = Split-Path -Parent $PSScriptRoot
if (!$Binary) { $Binary = Join-Path $lightning 'target/release/axiom-lightning.exe' }
$exe = (Get-Item -LiteralPath $Binary).FullName
$testRoot = (New-Item -ItemType Directory -Path "$lightning/target/core-qa-$([guid]::NewGuid().ToString('N'))").FullName
$profile = Join-Path $testRoot 'profile'
$resultDirectory = (New-Item -ItemType Directory -Force -Path "$PSScriptRoot/$Run").FullName

Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes, System.Windows.Forms, System.Drawing.Common
Add-Type -Path "$PSScriptRoot/Window.cs", "$PSScriptRoot/UiHarness.cs", "$lightning/bench/Fixture.cs"
. "$PSScriptRoot/menu.ps1"

# smoke.ps1 is an executable scenario. Import the shared function declarations only.
$parseErrors = $null
$smoke = [System.Management.Automation.Language.Parser]::ParseFile("$PSScriptRoot/smoke.ps1", [ref]$null, [ref]$parseErrors)
if ($parseErrors) { throw "Cannot parse smoke.ps1: $parseErrors" }
$helperNames = 'Await', 'Find', 'Act', 'ReadText', 'Address', 'Navigate', 'Visit', 'Snapshot', 'Pass'
$shared = @($smoke.EndBlock.Statements | Where-Object {
    $_ -is [System.Management.Automation.Language.FunctionDefinitionAst] -and $_.Name -in $helperNames
})
if ($shared.Count -ne $helperNames.Count) { throw 'A required smoke UI Automation helper is missing' }
. ([scriptblock]::Create(($shared.Extent.Text -join "`n")))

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
    automation = 'Windows UI Automation'
    steps = [Collections.Generic.List[string]]::new()
}

function Set-BrowserWindow([Diagnostics.Process]$process, [IntPtr]$windowHandle) {
    $script:browser = $process
    $script:handle = $windowHandle
    $script:window = [System.Windows.Automation.AutomationElement]::FromHandle($windowHandle)
}

function Open-CoreBrowser([switch]$First) {
    $launch = [Diagnostics.ProcessStartInfo]::new($exe)
    $launch.WorkingDirectory = $testRoot
    $launch.UseShellExecute = $false
    foreach ($key in @($launch.Environment.Keys)) {
        if ($key -match '^(WEBVIEW2|LIGHTNING|AXIOM)_') { $null = $launch.Environment.Remove($key) }
    }
    $launch.Environment['LIGHTNING_PROFILE'] = $profile
    $launch.Environment['LIGHTNING_NO_UPDATES'] = '1'
    if ($First) { $launch.ArgumentList.Add($baseUrl + '1') }
    $script:main = [Diagnostics.Process]::Start($launch)
    $script:mainHandle = Await 'the isolated browser window' {
        $script:main.Refresh()
        if ($script:main.HasExited) { throw "Browser exited with code $($script:main.ExitCode)" }
        $candidate = $script:main.MainWindowHandle
        if ($candidate -ne [IntPtr]::Zero) {
            $element = [System.Windows.Automation.AutomationElement]::FromHandle($candidate)
            if (Find -id address -kind Edit -within $element) { $candidate }
        }
    }
    Set-BrowserWindow $script:main $script:mainHandle
}

function Close-CoreBrowser {
    $script:stage = 'Gracefully close the selected test window'
    if (Find -id menu) {
        if (!$script:browser.CloseMainWindow()) { throw 'Cannot close the selected test window' }
    } else {
        Act (Find -name 'Закрыть окно' -kind Button)
    }
    if (!$script:browser.WaitForExit(10000) -or ($null -ne $script:browser.ExitCode -and $script:browser.ExitCode -ne 0)) {
        throw "Test browser PID $($script:browser.Id) did not exit successfully code=$($script:browser.ExitCode)"
    }
}

function Get-TestChildren {
    if (!$script:main -or $script:main.HasExited) { return }
    $children = Get-CimInstance Win32_Process -Filter "ParentProcessId = $($script:main.Id)" |
        Where-Object { $_.ExecutablePath -ieq $exe -and $_.CreationDate -ge $script:main.StartTime }
    foreach ($child in $children) {
        if ($child.CommandLine -match '(?:^|\s)"?--launch-private"?(?:\s|$)') {
            Get-CimInstance Win32_Process -Filter "ParentProcessId = $($child.ProcessId)" |
                Where-Object { $_.ExecutablePath -ieq $exe -and $_.CreationDate -ge $child.CreationDate }
        }
        $child
    }
}

function Find-ChildWindow([string]$buttonName, [switch]$Private) {
    foreach ($child in Get-TestChildren) {
        if ($Private.IsPresent -ne ($child.CommandLine -match '(?:^|\s)"?--private"?(?:\s|$)')) { continue }
        $process = Get-Process -Id $child.ProcessId -ErrorAction SilentlyContinue
        if (!$process -or $process.HasExited) { continue }
        foreach ($candidate in [LightningQaInput]::ProcessWindows($process.Id)) {
            $element = [System.Windows.Automation.AutomationElement]::FromHandle($candidate)
            if (Find -id profileButton -name $buttonName -kind Button -within $element) {
                return @{ process = $process; handle = $candidate }
            }
        }
    }
}

function Submit-TestPage([int]$page) {
    $inputField = Await 'the new-tab search field' { Find -id query -kind Edit }
    $inputField.GetCurrentPattern($value).SetValue($baseUrl + $page)
    Act (Await 'the new-tab search button' { Find -name 'Найти' -kind Button })
}

function Choose-MenuEntry([string]$entryId) {
    Act (Await 'browser menu button' { Find -id menuButton -kind Button })
    $menu = Await 'browser menu' { Find -id menu }
    Act (Await "menu entry $entryId" { Find -id $entryId -kind Button -within $menu })
}

function Open-Panel([string]$panelId) {
    $null = Await "the $panelId panel" { Find -id $panelId }
}

function Close-Panel([string]$buttonId, [string]$panelId) {
    Act (Await "close button for $panelId" { Find -id $buttonId -kind Button })
    $null = Await "$panelId closes" { !(Find -id $panelId) }
}

function Find-PanelRow([string]$panelId, [string]$rowPrefix, [int]$page) {
    $panel = Find -id $panelId
    if (!$panel) { return }
    $expected = '*' + [WildcardPattern]::Escape($baseUrl + $page) + '*'
    foreach ($row in $panel.FindAll($scope, $all)) {
        $properties = $row.Current
        if ($properties.AutomationId -like "$rowPrefix*" -and (
            $properties.Name -eq "Lightning test $page" -or $properties.Name -like $expected -or
            $properties.HelpText -like $expected -or (ReadText $row) -like $expected)) { return $row }
    }
}

try {
    $fixture = [LightningTestSite]::new()
    $fixture.CheckCookieIsolation = $true
    $baseUrl = "http://127.0.0.1:$($fixture.Port)/page/"
    $null=New-Item -ItemType Directory -Path $profile
    '{"history":["Lightning QA search"]}' | Set-Content -LiteralPath "$profile/library.json" -Encoding utf8NoBOM
    Open-CoreBrowser -First
    Visit 1 1
    Act (Await 'bookmark toolbar button' { Find -id bookmarkToggle -kind Button })
    Choose-MenuEntry 'bookmarksButton'
    Open-Panel 'bookmarksPanel'
    $null = Await 'page 1 in the bookmarks panel' { Find-PanelRow 'bookmarksPanel' 'saved-' 1 }
    $barToggle=Await 'bookmarks bar checkbox' { Find -id bookmarkBarToggle -kind CheckBox }
    if($barToggle.GetCurrentPattern($toggle).Current.ToggleState -ne 'On'){Act $barToggle}
    Close-Panel 'closeBookmarks' 'bookmarksPanel'
    $null = Await 'page 1 on the bookmarks bar' { Find-PanelRow 'bookmarksBar' 'bookmark-' 1 }
    Pass 'Create a bookmark and show it on the bookmarks bar'

    Act (Find -name 'Новая вкладка' -kind Button)
    Submit-TestPage 2
    Visit 2 2
    if (!$fixture.ReceivedNormalCookie[2]) { throw 'Normal control request did not include the fixture cookie' }
    Close-CoreBrowser
    Open-CoreBrowser
    Visit 2 2
    Act (Await 'restored bookmark for page 1 after restart' { Find-PanelRow 'bookmarksBar' 'bookmark-' 1 })
    Visit 1 2
    Pass 'Restore the bookmark and open its page after a full restart'

    Choose-MenuEntry 'historyButton'
    Open-Panel 'historyPanel'
    $null=Await 'the pre-restart search query' { Find -name 'Lightning QA search' -kind Button }
    if(Find -id history-1){throw 'Ordinary navigations leaked into search history'}
    Close-Panel 'closeHistory' 'historyPanel'
    Pass 'Restore search history after restart without logging ordinary navigation'

    Act (Await 'downloads toolbar button' { Find -id downloadsButton -kind Button })
    Open-Panel 'downloadsPanel'
    $null = Await 'the open-downloads-folder control' { Find -id openDownloads -kind Button }
    Close-Panel 'closeDownloads' 'downloadsPanel'
    Pass 'Open and close the downloads panel without leaving the test window'

    $newName = 'Core QA profile'
    $newButton = "Профиль · $newName"
    Act (Await 'the current profile button' { Find -id profileButton -kind Button })
    Open-Panel 'profilesPanel'
    $nameInput = Await 'the profile name input' { Find -id profileName -kind Edit }
    $nameInput.GetCurrentPattern($value).SetValue($newName)
    Act (Await 'the create profile button' {
        $button = Find -id createProfile -kind Button
        if ($button -and $button.Current.IsEnabled) { $button }
    })
    $newProfile = Await 'the new profile in another process or in the profile list' {
        $childWindow = Find-ChildWindow $newButton
        if ($childWindow) { return $childWindow }
        $listed = Find -id 'profile-1' -kind Button
        if ($listed -and $listed.Current.Name -like "*$newName*") { return @{ listed = $listed } }
    }
    if ($newProfile.listed) {
        Act $newProfile.listed
        $newProfile = Await 'the selected profile in its own process' { Find-ChildWindow $newButton }
    }
    Set-BrowserWindow $newProfile.process $newProfile.handle
    $null = Await 'the new profile start page' { Find -id query -kind Edit }
    Choose-MenuEntry 'bookmarksButton'
    Open-Panel 'bookmarksPanel'
    if (Find-PanelRow 'bookmarksPanel' 'saved-' 1) { throw 'The new profile can see the main profile bookmark' }
    Close-Panel 'closeBookmarks' 'bookmarksPanel'
    Close-CoreBrowser
    Set-BrowserWindow $script:main $script:mainHandle
    if (Find -id profilesPanel) { Close-Panel 'closeProfiles' 'profilesPanel' }
    $null = Await 'the main profile bookmark is still present' { Find-PanelRow 'bookmarksBar' 'bookmark-' 1 }
    Pass 'Create and select a separate profile with independent bookmarks'

    Choose-MenuEntry 'incognitoButton'
    $privateWindow = Await 'the incognito window in its own process' { Find-ChildWindow 'Инкогнито' -Private }
    Set-BrowserWindow $privateWindow.process $privateWindow.handle
    $null = Await 'the incognito start page' { Find -id query -kind Edit }
    if (Find -id bookmarksBar) { throw 'The incognito window displays the bookmarks bar' }
    $privateBookmark = Find -id bookmarkToggle -kind Button
    if ($privateBookmark -and $privateBookmark.Current.IsEnabled) { throw 'Bookmarking is enabled in incognito' }
    Submit-TestPage 3
    Start-Sleep -Milliseconds 1000
    Snapshot 'incognito'
    Visit 3 3
    if (!$fixture.ReceivedNormalCookie.ContainsKey(3) -or $fixture.ReceivedNormalCookie[3]) { throw 'Cookie isolation failed' }
    Pass 'Normal requests share the fixture cookie while InPrivate does not receive it'
    Act (Await 'the incognito browser menu button' { Find -id menuButton -kind Button })
    $privateMenu = Await 'the incognito browser menu' { Find -id menu }
    $privateHistory = Find -id historyButton -kind Button -within $privateMenu
    if ($privateHistory -and $privateHistory.Current.IsEnabled) { throw 'History is enabled in incognito' }
    $privateRoots = Join-Path $profile 'private'
    if (Test-Path -LiteralPath $privateRoots) {
        $privateData = Get-ChildItem -LiteralPath $privateRoots -Recurse -File |
            Where-Object { $_.Name -in @('library.json', 'session.json') } | Select-Object -First 1
        if ($privateData) { throw "Incognito stored $($privateData.Name)" }
    }
    # A modal menu hides its opener from the UI Automation tree.
    Close-CoreBrowser
    $null=Await 'temporary profile cleanup' {!(Get-ChildItem -LiteralPath $privateRoots -Force)}
    Set-BrowserWindow $script:main $script:mainHandle
    Choose-MenuEntry 'historyButton'
    Open-Panel 'historyPanel'
    $null = Await 'search still exists in main history' { Find -name 'Lightning QA search' -kind Button }
    if (Find-PanelRow 'historyPanel' 'history-' 3) { throw 'The incognito visit was added to main history' }
    Close-Panel 'closeHistory' 'historyPanel'
    Pass 'Launch incognito, load a loopback page and verify the visit stays out of normal history'
    Close-CoreBrowser
    $result.status = 'passed'
} catch {
    $result.status = 'failed'
    $result.failure = "$($script:stage): $_"
    if ($script:browser -and !$script:browser.HasExited -and $script:handle -ne [IntPtr]::Zero) {
        try { Snapshot 'failure' } catch { Write-Warning "Screenshot failed: $_" }
    }
    throw
} finally {
    if ($script:main -and !$script:main.HasExited) {
        try {
            foreach ($child in Get-TestChildren) {
                $process = Get-Process -Id $child.ProcessId -ErrorAction SilentlyContinue
                if ($process -and !$process.HasExited) {
                    $null = $process.CloseMainWindow()
                    if (!$process.WaitForExit(3000)) { $process.Kill($true) }
                }
            }
        } catch { Write-Warning "Child process cleanup failed: $_" }
        try {
            $null = $script:main.CloseMainWindow()
            if (!$script:main.WaitForExit(3000)) { $script:main.Kill($true) }
        } catch { Write-Warning "Main test process cleanup failed: $_" }
    }
    if ($fixture) { $fixture.Dispose() }
    $result | ConvertTo-Json -Depth 6 | Set-Content -Encoding utf8NoBOM -LiteralPath (Join-Path $resultDirectory 'result.json')
}
