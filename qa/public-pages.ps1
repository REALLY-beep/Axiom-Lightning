#requires -Version 7.2
param(
    [ValidatePattern('^[a-zA-Z0-9_-]+$')][string]$Run = 'public-pages',
    [string]$Binary
)

$ErrorActionPreference = 'Stop'
$lightning = Split-Path -Parent $PSScriptRoot
if (!$Binary) { $Binary = Join-Path $lightning 'target/release/axiom-lightning.exe' }
$exe = (Get-Item -LiteralPath $Binary).FullName
$testRoot = (New-Item -ItemType Directory -Force -Path "$lightning/target/qa-security-ui-$([guid]::NewGuid().ToString('N'))").FullName
$profile = Join-Path $testRoot 'profile'
$resultDirectory = (New-Item -ItemType Directory -Force -Path "$PSScriptRoot/$Run").FullName

Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes, System.Drawing.Common
Add-Type -Path "$PSScriptRoot/Window.cs", "$lightning/bench/Fixture.cs"

$parseErrors = $null
$smoke = [System.Management.Automation.Language.Parser]::ParseFile("$PSScriptRoot/smoke.ps1", [ref]$null, [ref]$parseErrors)
if ($parseErrors) { throw "Cannot parse smoke.ps1: $parseErrors" }
$helperNames = 'Await', 'Find', 'Act', 'ReadText', 'Address', 'Visit', 'OpenBrowser', 'CloseBrowser', 'Snapshot', 'Pass'
$helpers = @($smoke.EndBlock.Statements | Where-Object {
    $_ -is [System.Management.Automation.Language.FunctionDefinitionAst] -and $_.Name -in $helperNames
})
if ($helpers.Count -ne $helperNames.Count) { throw 'A required smoke UI Automation helper is missing' }
. ([scriptblock]::Create(($helpers.Extent.Text -join "`n")))

$scope = [System.Windows.Automation.TreeScope]::Descendants
$all = [System.Windows.Automation.Condition]::TrueCondition
$invoke = [System.Windows.Automation.InvokePattern]::Pattern
$expand = [System.Windows.Automation.ExpandCollapsePattern]::Pattern
$toggle = [System.Windows.Automation.TogglePattern]::Pattern
$value = [System.Windows.Automation.ValuePattern]::Pattern
$textPattern = [System.Windows.Automation.TextPattern]::Pattern
$script:stage = 'Initialization'
$script:browser = $null
$script:window = $null
$script:handle = [IntPtr]::Zero
$UpdatesOnly = $false
$UpgradeFixture = $false
$result = [ordered]@{
    binary_sha256 = (Get-FileHash -LiteralPath $exe).Hash
    automation = 'Windows UI Automation'
    pages = @()
    steps = [Collections.Generic.List[string]]::new()
}


try {
    $root = $profile
    foreach ($url in 'https://example.org/', 'https://www.wikipedia.org/') {
        foreach ($enabled in $false,$true) {
            $name = ([uri]$url).Host + '-' + $enabled
            $profile = (New-Item -ItemType Directory -Path "$root/$name" -Force).FullName
            @{enabled=$enabled;exceptions=@()} | ConvertTo-Json | Set-Content -LiteralPath "$profile/adblock.json" -Encoding utf8NoBOM
            $baseUrl = $url + '#lightning-check-'
            OpenBrowser -First
            $doc = Await "first-party content on $url" {
                if ((Address) -notlike "$url*") {return}
                $documents = $script:window.FindAll($scope,[System.Windows.Automation.PropertyCondition]::new(
                    [System.Windows.Automation.AutomationElement]::ControlTypeProperty,[System.Windows.Automation.ControlType]::Document))
                foreach ($item in $documents) {
                    if ($item.Current.Name -match '^(Example Domain|Wikipedia|Википедия)') { return $item }
                }
            }
            $kind = if ($url -match 'wikipedia') { 'Edit' } else { 'Hyperlink' }
            $null = Await "primary $kind on $url" { Find -kind $kind -within $doc }
            Snapshot $name
            Act (Find -id protectionButton -kind Button)
            $null = Await 'actual site status' {
                $panel = Find -id protectionPanel
                if (!$panel) { return }
                $wanted = if ($enabled) {'Включён для сайта'} else {'Выключен'}
                ((ReadText $panel) -join ' ').Contains($wanted)
            }
            Snapshot "$name-status"
            Act (Find -id siteFilter -kind Button)
            $null = Await 'switch from site status to plugin settings' { Find -id adblockToggle -kind CheckBox }
            $result.pages += @{url=$url;filter=$enabled;control=$kind}
            Pass "$name shows expected site identity, filter status and $kind"
            CloseBrowser
        }
    }
    $result.status = 'passed'
} catch {
    $result.status = 'failed'
    $result.failure = "$($script:stage): $_"
    if ($script:browser -and !$script:browser.HasExited) { try {Snapshot 'failure'} catch {} }
    throw
} finally {
    if ($script:browser -and !$script:browser.HasExited) {
        $null = $script:browser.CloseMainWindow()
        if (!$script:browser.WaitForExit(6000)) { $script:browser.Kill($true) }
    }
    $result | ConvertTo-Json -Depth 6 | Set-Content -LiteralPath "$resultDirectory/result.json" -Encoding utf8NoBOM
}
