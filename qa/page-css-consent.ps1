#requires -Version 7.4
<#
  pwsh -NoProfile -STA -File qa/page-css-consent.ps1 -Binary <exact-exe>
  The profile and the installed test manifest live only under a new target/
  directory. Test CSS and SPA navigation use the page-css.ps1 loopback fixture.
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Binary,
    [ValidatePattern('^[a-fA-F0-9]{64}$')][string]$ExpectedSha256
)
$ErrorActionPreference='Stop'
$lightning=Split-Path -Parent $PSScriptRoot
$binaryFile=Get-Item -LiteralPath $Binary
$exe=$binaryFile.FullName
if ($binaryFile.Name -ine 'axiom-lightning.exe' -or $binaryFile.VersionInfo.ProductName -cne 'Axiom Lightning') {
    throw 'Expected the Lightning Windows executable'
}
$hash=(Get-FileHash -LiteralPath $exe -Algorithm SHA256).Hash
if ($ExpectedSha256 -and $ExpectedSha256 -ine $hash) {throw 'Unexpected executable SHA-256'}
$key=[guid]::NewGuid().ToString('N')
$testRoot=(New-Item -ItemType Directory -Path "$lightning/target/qa-css-consent-$key").FullName
$profile=(New-Item -ItemType Directory -Path "$testRoot/profile").FullName
$resultDirectory=$testRoot
$result=[ordered]@{
    started=[DateTimeOffset]::Now.ToString('o'); binary_sha256=$hash
    version=$binaryFile.VersionInfo.ProductVersion; status='failed'
    steps=[Collections.Generic.List[string]]::new(); observations=[Collections.Generic.List[object]]::new()
}
Write-Host "Results: $testRoot"
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes, System.Drawing.Common
Add-Type -Path "$PSScriptRoot/Window.cs","$PSScriptRoot/UiHarness.cs"
# Reuse the same server and browser helpers without executing other suites.
foreach ($source in 'smoke.ps1','page-css.ps1') {
    $errors=$null
    $ast=[Management.Automation.Language.Parser]::ParseFile("$PSScriptRoot/$source",[ref]$null,[ref]$errors)
    if ($errors) {throw $errors}
    $functions=$ast.EndBlock.Statements | Where-Object {$_ -is [Management.Automation.Language.FunctionDefinitionAst]}
    if ($source -eq 'page-css.ps1') {
        $server=$ast.Find({param($node)
            $node -is [Management.Automation.Language.CommandAst] -and $node.GetCommandName() -eq 'Add-Type' -and
            $node.CommandElements[1].ParameterName -eq 'TypeDefinition' -and
            $node.CommandElements[2].Value.Contains('class CssQaFixture')
        },$false)
        Add-Type -TypeDefinition $server.CommandElements[2].Value
        $functions=$functions | Where-Object Name -in 'Read-State','Check-State','Disable-Plugin','Remove-Plugin'
    }
    . ([scriptblock]::Create(($functions.Extent.Text -join [Environment]::NewLine)))
}
$scope=[System.Windows.Automation.TreeScope]::Descendants
$all=[System.Windows.Automation.Condition]::TrueCondition
$invoke=[System.Windows.Automation.InvokePattern]::Pattern
$expand=[System.Windows.Automation.ExpandCollapsePattern]::Pattern
$toggle=[System.Windows.Automation.TogglePattern]::Pattern
$value=[System.Windows.Automation.ValuePattern]::Pattern
$textPattern=[System.Windows.Automation.TextPattern]::Pattern
$script:browser=$null
$script:stage='Start'
$pluginId="scope-$($key.Substring(0,10))"
$manifest=Join-Path $testRoot 'scope.json'
$installed=Join-Path $profile "plugins/plugin-$pluginId.json"
$index=Join-Path $profile 'plugins/index.json'
$raw=[ordered]@{
    api_version='0.2';id=$pluginId;name='Scope QA';version='1.0.0'
    permissions=@('page.css')
    page=@{css=@(
        @{domains=@('127.0.0.1');paths=@('/');css='#shelf { display:none !important; }'},
        @{domains=@('127.0.0.1');paths=@('/watch');css='#shortcard { display:none !important; }'},
        @{domains=@('*.OTHER.invalid');paths=@('/watch');css='#longcard { display:none !important; }'}
    )}
} | ConvertTo-Json -Depth 8 -Compress
$utf8=[Text.UTF8Encoding]::new($false)
[IO.File]::WriteAllText($manifest,$raw,$utf8)
$digest=(Get-FileHash -LiteralPath $manifest).Hash.ToLowerInvariant()
$result.manifest_sha256=$digest

function Assert-Index([bool]$expected) {
    $entries=Get-Content -LiteralPath $index -Raw | ConvertFrom-Json -NoEnumerate
    if ($entries.Count -ne 1 -or $entries[0].id -cne $pluginId -or $entries[0].digest -cne $digest -or
        (Get-FileHash -LiteralPath $installed).Hash -ine $digest) { throw 'Installed digest or identity changed' }
    $consent=$entries[0].consent
    if ($expected) {
        if ($consent.digest -cne $digest -or $consent.grants.Count -ne 1 -or $consent.grants[0] -cne 'page.css') {
            throw 'Consent is missing or bound to the wrong manifest or permission'
        }
        $result.approved_sha256=$consent.digest
    } elseif ($null -ne $consent) { throw 'Unexpected saved permission' }
}

function Open-ScopePrompt {
    Act (Await 'enable local CSS plugin' {Find -name 'Включить' -kind Button})
    $button=Await 'ready consent after loading manifest details' {
        $accept=Find -id accept -kind Button
        if ($accept -and $accept.Current.IsEnabled) {return $accept}
    }
    $dialog=Find -id confirm
    $details=ReadText $dialog
    $result.dialog=$details
    foreach ($line in @(
        'Включить «Scope QA»?',"$pluginId · v1.0.0",
        'Изменять оформление страниц на выбранных сайтах',
        'Сайты с поддоменами · 127.0.0.1 · все пути',
        'Сайты с поддоменами · 127.0.0.1 · /watch и вложенные страницы',
        'Сайты с поддоменами · other.invalid · /watch и вложенные страницы'
    )) {
        if (!$details.Contains($line)) { throw "Incomplete permission disclosure: $line" }
    }
    return $button
}
function Test-ScopeState([string]$label,[string]$path,[bool]$active,[bool]$nested) {
    $shelf=if ($active) {'none'} else {'block'}
    $short=if ($nested) {'none'} else {'block'}
    $null=Check-State $label {param($s)
        $s.path -ceq $path -and $s.nonce -ceq $doc -and $s.sheets -eq [int]$active -and
        $s.shelf -ceq $shelf -and $s.short -ceq $short -and $s.long -ceq 'block' -and $s.ordinary -ceq 'visible'
    }
    if ($fixture.Loads['normal'] -ne 1) {throw 'The original document reloaded'}
}

$fixture=[CssQaFixture]::new()
$baseUrl="http://127.0.0.1:$($fixture.Port)/home?key=normal&boot="
try {
    OpenBrowser -First
    $initial=Check-State 'Clean page has no plugin stylesheet' {param($s) $s.path -ceq '/home' -and $s.sheets -eq 0}
    $doc=$initial.nonce
    OpenPlugins
    SelectManifest
    $null=Await 'disabled local CSS plugin' {(Find -name 'Scope QA') -and (Find -name 'Отключён' -kind Text)}
    Assert-Index $false
    $null=Open-ScopePrompt
    Snapshot '01-scopes'
    Act (Find -name 'Отмена' -kind Button -within (Find -id confirm))
    $null=Await 'decline consent' {!(Find -id accept) -and (Find -name 'Отключён' -kind Text)}
    Assert-Index $false
    CloseSettingsTab
    $fixture.Commands['normal']='1|/watch|plain'
    Test-ScopeState 'Cancel leaves the matching route unstyled' '/watch' $false $false
    Snapshot '02-cancelled'

    # A changed payload after review must fail closed, even for the same id.
    OpenPlugins
    $button=Open-ScopePrompt
    $replacement=$raw.Replace('#shortcard','#longcard')
    if ($replacement -ceq $raw) {throw 'Stale manifest control was not changed'}
    try {
        [IO.File]::WriteAllText($installed,$replacement,$utf8)
        $result.replaced_sha256=(Get-FileHash -LiteralPath $installed).Hash.ToLowerInvariant()
        Act $button
        $null=Await 'refuse stale manifest' {
            (ReadText (Find -id feedback)) -match 'Манифест изменён или повреждён' -and (Find -name 'Отключён' -kind Text)
        }
        Snapshot '03-stale'
    } finally { [IO.File]::WriteAllText($installed,$raw,$utf8) }
    Assert-Index $false
    CloseSettingsTab
    $fixture.Commands['normal']='2|/watch/child|plain'
    Test-ScopeState 'Changed manifest receives no consent and no CSS' '/watch/child' $false $false

    OpenPlugins
    Act (Open-ScopePrompt)
    $null=Await 'active CSS plugin' {Find -name 'Активен' -kind Text}
    Assert-Index $true
    CloseSettingsTab
    Test-ScopeState 'Nested path matches both rules, foreign host rule is ignored' '/watch/child' $true $true
    Snapshot '04-active'
    $fixture.Commands['normal']='3|/watcher|plain'
    Test-ScopeState 'Sibling prefix only matches the root rule' '/watcher' $true $false
    Snapshot '05-sibling'
    $fixture.Commands['normal']='4|/|replace'
    Test-ScopeState 'Root path matches the all-path rule' '/' $true $false
    $fixture.Commands['normal']='5|/watch|plain'
    Test-ScopeState 'Exact path matches both rules, foreign host remains untouched' '/watch' $true $true
    Disable-Plugin
    Assert-Index $false
    Test-ScopeState 'Disable revokes consent and restores the original document' '/watch' $false $false
    Remove-Plugin
    CloseBrowser
    if ((Get-FileHash -LiteralPath $exe).Hash -cne $hash) {throw 'Executable changed during the test'}
    $result.status='passed'
} catch {
    $result.failure="$($script:stage): $_"
    $result.at=$_.ScriptStackTrace
    if ($script:browser -and !$script:browser.HasExited -and $script:window) {
        try {Snapshot 'diagnostic';$result.last_state=Read-State} catch {$result.diagnostic_error="$_"}
    }
    throw
} finally {
    if ($script:browser -and !$script:browser.HasExited) {
        try {CloseBrowser} catch {if (!$script:browser.HasExited) {$script:browser.Kill()}}
    }
    $fixture.Dispose()
    $result.finished=[DateTimeOffset]::Now.ToString('o')
    $result | ConvertTo-Json -Depth 8 | Set-Content -LiteralPath "$testRoot/result.json" -Encoding utf8NoBOM
}
