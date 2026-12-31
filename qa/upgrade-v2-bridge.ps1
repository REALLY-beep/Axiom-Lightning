#requires -Version 7.2
<#
True beta.1 source-to-v2 legacy EXE bridge. Neither binary uses the publisher
key or the real GitHub transport. The old source is an exact historic commit;
its only source modification is the local HTTP fixture. Both test builds are
compiled with one ephemeral in-memory test public key. No MSI is installed.

Prepare in a stable source checkout (isolated Cargo target, no UI):
  pwsh -File qa/upgrade-v2-bridge.ps1 -Prepare
Run with an exclusive native QA slot, using the printed fixture directory:
  pwsh -STA -File qa/upgrade-v2-bridge.ps1 -RunPrepared <path>
#>
[CmdletBinding(DefaultParameterSetName='Prepare')]
param(
    [Parameter(ParameterSetName='Prepare')][switch]$Prepare,
    [Parameter(ParameterSetName='Prepare')][switch]$WaitForCandidate,
    [Parameter(ParameterSetName='Prepare')][string]$ReuseBuildCache,
    [Parameter(Mandatory,ParameterSetName='Run')][string]$RunPrepared
)
$ErrorActionPreference='Stop'
$repo=(Get-Item -LiteralPath (Split-Path -Parent $PSScriptRoot)).FullName
$target=(Get-Item -LiteralPath "$repo/target").FullName
$oldCommit='657323ce74c450d25e5320a92092f4358bcbe23e'
$oldVersion='0.3.0-beta.1'
$newVersion='0.3.0-beta.2'
$oldZip="$repo/dist/$oldVersion/Axiom-Lightning-Core-$oldVersion-win-x64.zip"
function Hash([string]$Path) { (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash.ToLowerInvariant() }
function SaveJson([string]$Path,$Object) {
    [IO.File]::WriteAllText($Path, ($Object|ConvertTo-Json -Depth 12), [Text.UTF8Encoding]::new($false))
}
function ConfirmFixture([string]$Path) {
    $dir=(Get-Item -LiteralPath $Path).FullName
    if (![IO.Directory]::Exists($dir) -or
        !([IO.Path]::GetDirectoryName($dir).Equals($target,[StringComparison]::OrdinalIgnoreCase)) -or
        ([IO.Path]::GetFileName($dir) -cnotmatch '^bridge-v2-[0-9a-f]{32}$') -or
        ((Get-Item -LiteralPath $dir).Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        throw 'Not a disposable bridge fixture under this checkout target/'
    }
    $dir
}
function NewHttpAdapter([string]$Source) {
    $file=Join-Path $Source 'src/updates/http.rs'
    $before=Hash $file
    $adapter=@"
pub(super) fn get(path: &str, limit: usize, api: bool) -> anyhow::Result<Option<Vec<u8>>> {
    use std::io::Write as _;
    let dir = std::env::current_exe()?.parent().unwrap().join("assets");
    let name = if api {
        anyhow::ensure!(path == "/repos/REALLY-beep/Axiom-Lightning/releases?per_page=30", "Unexpected local release API");
        "release.json"
    } else {
        let prefix = "/REALLY-beep/Axiom-Lightning/releases/download/v$newVersion/";
        let name = path.strip_prefix(prefix).ok_or_else(|| anyhow::anyhow!("Unexpected local asset tag"))?;
        anyhow::ensure!(!name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.'|b'-'|b'_')), "Unexpected local asset name");
        name
    };
    let mut log = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("requests.log"))?;
    writeln!(log, "{path}")?;
    let bytes = match std::fs::read(dir.join(name)) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            if api { return Ok(None); }
            anyhow::bail!("GitHub HTTP 404");
        }
        Err(e) => return Err(e.into()),
    };
    anyhow::ensure!(bytes.len() <= limit, "Local fixture response exceeds bound");
    Ok(Some(bytes))
}
"@
    [IO.File]::WriteAllText($file,$adapter+[Environment]::NewLine,[Text.UTF8Encoding]::new($false))
    @{before=$before;after=(Hash $file)}
}
function BuildFixture([string]$Source,[string]$BuildTarget,[string]$PublicKey) {
    $previous=$env:LIGHTNING_UPDATE_PUBLIC_KEY
    $oldJobs=$env:CARGO_BUILD_JOBS
    Push-Location -LiteralPath $Source
    try {
        $env:LIGHTNING_UPDATE_PUBLIC_KEY=$PublicKey
        $env:CARGO_BUILD_JOBS='2'
        cargo build --release --locked --offline --features adblock --target-dir $BuildTarget | Out-Host
        if ($LASTEXITCODE) {throw 'Isolated fixture compile failed'}
    } finally {
        $env:LIGHTNING_UPDATE_PUBLIC_KEY=$previous
        $env:CARGO_BUILD_JOBS=$oldJobs
        Pop-Location
    }
    Get-Item -LiteralPath "$BuildTarget/release/axiom-lightning.exe"
}
function SignFixtureAsset([Security.Cryptography.ECDsa]$Key,[string]$Path,[string]$Domain) {
    $hash=[Security.Cryptography.IncrementalHash]::CreateHash([Security.Cryptography.HashAlgorithmName]::SHA256)
    try {
        $hash.AppendData([Text.Encoding]::ASCII.GetBytes("Axiom Lightning/windows-x64/$Domain`0$newVersion`0"))
        $hash.AppendData([IO.File]::ReadAllBytes($Path))
        $digest=$hash.GetHashAndReset()
    } finally { $hash.Dispose() }
    $format=[Security.Cryptography.DSASignatureFormat]::IeeeP1363FixedFieldConcatenation
    $sig=$Key.SignHash($digest,$format)
    if ($sig.Length -ne 64 -or !$Key.VerifyHash($digest,$sig,$format)) {throw 'Ephemeral signature self-check failed'}
    $out=[IO.File]::Open($Path+'.sig',[IO.FileMode]::CreateNew,[IO.FileAccess]::Write,[IO.FileShare]::None)
    try { $out.Write($sig); $out.Flush($true) } finally { $out.Dispose() }
}
function CopyCandidate([string]$newSource) {
    # Copy only build inputs, docs and packaging scripts; ignore personal data,
    # outputs, repository metadata, signing keys and intermediate QA results.
    foreach ($item in '.cargo','Cargo.toml','Cargo.lock','build.rs','src','ui','sdk','plugins','tests','installer','LICENSE','README.md','AGENT.md','THIRD_PARTY.md','SECURITY.md','TOOLS.md','ADBLOCK.md','DEPENDENCIES.md','QA.md','CONTRACT.md','UPDATES.md','ROADMAP.md','BUGS.md','sign-release.ps1','package.ps1','install-local.ps1','.gitignore') {
        Copy-Item -LiteralPath "$repo/$item" -Destination $newSource -Recurse
    }
    foreach ($folder in 'qa','bench') {
        $null=New-Item -ItemType Directory -Path "$newSource/$folder"
        Get-ChildItem -LiteralPath "$repo/$folder" -File | Where-Object Extension -In '.cs','.ps1','.py','.md','.js' | Copy-Item -Destination "$newSource/$folder"
    }
    if ((Get-Content -LiteralPath "$newSource/Cargo.toml" -TotalCount 5) -cnotcontains "version = `"$newVersion`"") {throw 'Wrong new beta version'}
    NewHttpAdapter $newSource

}
if ($PSCmdlet.ParameterSetName -eq 'Prepare') {
    $fixture=ConfirmFixture ((New-Item -ItemType Directory -Path "$target/bridge-v2-$([Guid]::NewGuid().ToString('N'))").FullName)
    Write-Host "Preparing fixture: $fixture"
    $oldSource="$fixture/old-source"; $newSource="$fixture/new-source"
    $null=New-Item -ItemType Directory -Path $oldSource,$newSource
    $safe="safe.directory=$($repo.Replace('\','/'))"
    $commit=(& git -c $safe -C $repo rev-parse $oldCommit).Trim()
    if ($LASTEXITCODE -or $commit -cne $oldCommit) {throw 'Historical checkpoint unavailable'}
    $archive="$fixture/old-source.zip"
    & git -c $safe -C $repo archive --format=zip "--output=$archive" $oldCommit
    if ($LASTEXITCODE) {throw 'Cannot archive the exact historical checkpoint'}
    [IO.Compression.ZipFile]::ExtractToDirectory($archive,$oldSource)
    if ((Get-Content -LiteralPath "$oldSource/Cargo.toml" -TotalCount 5) -cnotcontains "version = `"$oldVersion`"") {throw 'Wrong old checkpoint version'}
    $oldAdapter=NewHttpAdapter $oldSource
    if (!$WaitForCandidate) { $newAdapter=CopyCandidate $newSource }
    $oldAssembly=$null
    $key=[Security.Cryptography.ECDsa]::Create([Security.Cryptography.ECCurve+NamedCurves]::nistP256)
    try {
        # Private key is never exported, persisted, or loaded from disk.
        $public=$key.ExportParameters($false)
        $publicKey=[Convert]::ToHexString([byte[]]($public.Q.X+$public.Q.Y))
        $build="$fixture/build"
        if ($ReuseBuildCache) {
            # Only a previous disposable fixture's Cargo artifact directory.
            # Its built release/legacy EXE, profile, install and journal are
            # distinct copies and remain untouched by the new Cargo build.
            $cacheRoot=ConfirmFixture $ReuseBuildCache
            $cache=Get-Item -LiteralPath "$cacheRoot/build" -Force
            if (!$cache.PSIsContainer -or ($cache.Attributes -band [IO.FileAttributes]::ReparsePoint) -or $cache.LinkType) {
                throw 'Reuse only an ordinary private Cargo cache directory'
            }
            if (!(Test-Path -LiteralPath "$cacheRoot/prepared.json") -or !(Test-Path -LiteralPath "$cacheRoot/bridge-failure-evidence.json")) {
                throw 'Previous fixture evidence must be retained before cache reuse'
            }
            $build=$cache.FullName
            Write-Host "Reusing only private build artifacts: $build"
        }
        $oldAssembly=BuildFixture $oldSource $build $publicKey
        $legacy="$fixture/legacy-exe"
        $null=New-Item -ItemType Directory -Path $legacy
        Copy-Item -LiteralPath $oldAssembly.FullName -Destination "$legacy/axiom-lightning.exe"
        if ($WaitForCandidate) {
            # Hold the one-use key only in this process until the coordinated
            # candidate freeze; do not serialize even a temporary private key.
            Write-Host "Historical host ready; waiting for candidate.ready in $fixture"
            $deadline=[DateTime]::UtcNow.AddMinutes(20)
            $marker="$fixture/candidate.ready"
            while (!(Test-Path -LiteralPath $marker)) {
                if ([DateTime]::UtcNow -ge $deadline){throw 'Candidate freeze was not signaled in time'}
                Start-Sleep -Seconds 2
            }
            if ((Get-Content -Raw -LiteralPath $marker).Trim() -cne 'candidate-frozen'){throw 'Invalid candidate freeze marker'}
        }
        if ($WaitForCandidate) { $newAdapter=CopyCandidate $newSource }
        $newAssembly=BuildFixture $newSource $build $publicKey
        $null=New-Item -ItemType Directory -Path "$newSource/target/release"
        Copy-Item -LiteralPath $newAssembly.FullName -Destination "$newSource/target/release/axiom-lightning.exe"
        $out="$fixture/release"
        pwsh -NoProfile -File "$newSource/package.ps1" -Destination $out | Out-Host
        if ($LASTEXITCODE) {throw 'Test portable bundle packaging failed'}
        # Build a genuine descriptor and MSI artifact, but never serve or
        # install MSI from this portable-only fixture.
        pwsh -NoProfile -File "$newSource/installer/build.ps1" -Destination $out | Out-Host
        if ($LASTEXITCODE) {throw 'Test descriptor packaging failed'}
        $exe="$out/axiom-lightning.exe"
        $lpkg="$out/Axiom-Lightning-Update-$newVersion-x64.lpkg"
        $descriptor="$out/Axiom-Lightning-Update-$newVersion-x64.manifest.json"
        SignFixtureAsset $key $exe 'update-v1'
        SignFixtureAsset $key $lpkg 'lpkg-v2'
        SignFixtureAsset $key $descriptor 'manifest-v2'
    } finally { $key.Dispose() }

    . "$newSource/installer/package-format.ps1"
    $parsed=Read-LightningPortablePackage $lpkg $newVersion
    $expected=$parsed.Manifest
    [IO.File]::WriteAllBytes("$fixture/expected-install-manifest.json",$parsed.Bytes)
    $exeHash=Hash $exe
    if (($expected.files | Where-Object path -CEQ 'axiom-lightning.exe').sha256 -cne $exeHash) {throw 'Legacy EXE and new package executable differ'}
    [IO.Compression.ZipFile]::ExtractToDirectory($oldZip,"$fixture/old-install")
    $install="$fixture/old-install/Axiom-Lightning"
    Copy-Item -LiteralPath "$legacy/axiom-lightning.exe" -Destination "$install/axiom-lightning.exe" -Force
    $assets=(New-Item -ItemType Directory -Path "$install/assets").FullName
    foreach ($artifact in $exe,($exe+'.sig'),$lpkg,($lpkg+'.sig'),$descriptor,($descriptor+'.sig')) {
        Copy-Item -LiteralPath $artifact -Destination $assets
    }
    $items=@(Get-ChildItem -LiteralPath $assets -File | ForEach-Object {[ordered]@{name=$_.Name;state='uploaded';size=$_.Length}})
    $release=[ordered]@{tag_name="v$newVersion";draft=$false;prerelease=$true;assets=$items}
    [IO.File]::WriteAllText("$assets/release.json", ('['+($release|ConvertTo-Json -Depth 6 -Compress)+']'),[Text.UTF8Encoding]::new($false))
    $profile=(New-Item -ItemType Directory -Path "$fixture/profile").FullName
    SaveJson "$profile/session.json" @{auto_updates=$false;channel='beta'}
    [IO.File]::WriteAllText("$profile/user-test.txt","fixture-$([Guid]::NewGuid())")
    $null=New-Item -ItemType Directory -Path "$profile/plugins"
    Copy-Item -LiteralPath "$newSource/sdk/tab-counter.json" -Destination "$profile/plugins/bridge-custom.json"
    # Force stale/missing companions so the v1 EXE step cannot look complete.
    [IO.File]::WriteAllText("$install/README.md",'OLD TEST README')
    Remove-Item -LiteralPath "$install/sdk/README.md"
    [IO.File]::WriteAllText("$install/local-not-managed.txt",'unrelated fixture file')
    $meta=[ordered]@{
        old_commit=$oldCommit;old_version=$oldVersion;new_version=$newVersion
        old_source_archive_sha256=(Hash $archive);old_http_adapter=$oldAdapter;new_http_adapter=$newAdapter
        reused_build_cache=if ($ReuseBuildCache) { $build } else { $null }
        old_exe_sha256=(Hash "$install/axiom-lightning.exe");new_exe_sha256=$exeHash
        install_manifest_sha256=(Hash "$fixture/expected-install-manifest.json")
        profile_sentinel_sha256=(Hash "$profile/user-test.txt");profile_plugin_sha256=(Hash "$profile/plugins/bridge-custom.json")
        unrelated_sha256=(Hash "$install/local-not-managed.txt");stale_readme_sha256=(Hash "$install/README.md")
    }
    SaveJson "$fixture/prepared.json" $meta
    Write-Output "Prepared true source bridge fixture (only HTTP adapter/test public key differ): $fixture"
    exit 0
}

$fixture=ConfirmFixture $RunPrepared
$meta=Get-Content -Raw -LiteralPath "$fixture/prepared.json"|ConvertFrom-Json
if ($meta.old_commit -cne $oldCommit -or $meta.old_version -cne $oldVersion -or $meta.new_version -cne $newVersion) {throw 'Fixture identity mismatch'}
$install="$fixture/old-install/Axiom-Lightning"; $exe=[IO.Path]::GetFullPath("$install/axiom-lightning.exe"); $profile="$fixture/profile"
foreach ($item in "$fixture/old-install",$install,$profile,"$install/assets",$exe,"$fixture/prepared.json","$fixture/expected-install-manifest.json") {
    $entry=Get-Item -LiteralPath $item -Force
    if (($entry.Attributes -band [IO.FileAttributes]::ReparsePoint) -or $entry.LinkType) {
        throw "Bridge fixture may not contain linked paths: $item"
    }
}
if ((Hash $exe) -cne $meta.old_exe_sha256 -or (Hash "$fixture/expected-install-manifest.json") -cne $meta.install_manifest_sha256 -or
    (Test-Path -LiteralPath "$install/release-manifest.json")) {throw 'Not a fresh original fixture; prepare again'}
Add-Type -AssemblyName UIAutomationClient,UIAutomationTypes
Add-Type -Path "$PSScriptRoot/UiHarness.cs"
$scope=[System.Windows.Automation.TreeScope]::Descendants
$invoke=[System.Windows.Automation.InvokePattern]::Pattern
$toggle=[System.Windows.Automation.TogglePattern]::Pattern
$expand=[System.Windows.Automation.ExpandCollapsePattern]::Pattern
$value=[System.Windows.Automation.ValuePattern]::Pattern
$textPattern=[System.Windows.Automation.TextPattern]::Pattern
$script:proc=$null; $script:window=$null
$result=[ordered]@{old_commit=$oldCommit;old_version=$oldVersion;new_version=$newVersion;old_exe_sha256=$meta.old_exe_sha256;new_exe_sha256=$meta.new_exe_sha256;steps=[Collections.Generic.List[string]]::new();status='running'}
function Pass([string]$Message) {$result.steps.Add($Message); Write-Host "PASS $Message"}
function WaitFor([string]$Description,[scriptblock]$Test,[int]$Seconds=45) {
    $timer=[Diagnostics.Stopwatch]::StartNew()
    do {
        try {$match=&$Test; if ($match) {return $match}} catch [System.Windows.Automation.ElementNotAvailableException] {}
        Start-Sleep -Milliseconds 150
    } while ($timer.Elapsed.TotalSeconds -lt $Seconds)
    throw "Timeout: $Description"
}
function Find([string]$Id,[string]$Name,[string]$Kind,$Within=$script:window) {
    $type=[System.Windows.Automation.AutomationElement]
    $properties=@(
        if ($Id){[System.Windows.Automation.PropertyCondition]::new($type::AutomationIdProperty,$Id)}
        if ($Name){[System.Windows.Automation.PropertyCondition]::new($type::NameProperty,$Name)}
        if ($Kind){[System.Windows.Automation.PropertyCondition]::new($type::ControlTypeProperty,[System.Windows.Automation.ControlType]::$Kind)}
    )
    $condition=if ($properties.Count -gt 1){[System.Windows.Automation.AndCondition]::new([System.Windows.Automation.Condition[]]$properties)}else{$properties[0]}
    $Within.FindFirst($scope,$condition)
}
function Act($Node) {
    if (!$Node -or !$Node.Current.IsEnabled) {throw 'Owned test UI control unavailable'}
    $pattern=$null
    if ($Node.TryGetCurrentPattern($invoke,[ref]$pattern)) {$pattern.Invoke();return}
    if ($Node.TryGetCurrentPattern($expand,[ref]$pattern)) {$pattern.Expand();return}
    if ($Node.TryGetCurrentPattern($toggle,[ref]$pattern)) {$pattern.Toggle();return}
    throw "Cannot invoke control $($Node.Current.Name)"
}
function Status {
    $node=Find -Id updateStatus
    if (!$node){return ''}
    $pattern=$null
    if ($node.TryGetCurrentPattern($textPattern,[ref]$pattern)){return $pattern.DocumentRange.GetText(-1)}
    @($node.Current.Name;foreach ($child in $node.FindAll($scope,[System.Windows.Automation.Condition]::TrueCondition)){$child.Current.Name}) -join ' '
}
function IsOwned([Diagnostics.Process]$Process) {
    try {$Process.Path -and $Process.Path.Equals($exe,[StringComparison]::OrdinalIgnoreCase)}catch{$false}
}
function AttachReady([int]$Previous=0) {
    $script:proc=WaitFor 'ready fixture process' {
        if (Test-Path -LiteralPath "$profile/instance.json") {
            $info=try {Get-Content -Raw -LiteralPath "$profile/instance.json"|ConvertFrom-Json}catch{return}
            if ($info.ready -and $info.pid -ne $Previous) {
                $p=Get-Process -Id $info.pid -ErrorAction SilentlyContinue
                if ($p -and (IsOwned $p) -and $p.MainWindowHandle -ne [IntPtr]::Zero) {return $p}
            }
        }
    } 120
    $null=$script:proc.Handle
    $script:window=[System.Windows.Automation.AutomationElement]::FromHandle($script:proc.MainWindowHandle)
    [LightningQaInput]::Focus($script:proc.MainWindowHandle,$script:proc.Id)
    $null=WaitFor 'fixture toolbar' {Find -Id address -Kind Edit}
}
function OpenFixture {
    $start=[Diagnostics.ProcessStartInfo]::new($exe)
    $start.WorkingDirectory=$install;$start.UseShellExecute=$false
    foreach ($key in @($start.Environment.Keys)){if ($key -match '^(WEBVIEW2|LIGHTNING|AXIOM)_'){$null=$start.Environment.Remove($key)}}
    $start.Environment['LIGHTNING_PROFILE']=$profile
    $start.ArgumentList.Add('--profile-default')
    $null=[Diagnostics.Process]::Start($start)
    AttachReady
}
function OpenUpdates {
    if (!(Find -Id autoUpdates -Kind CheckBox)) {
        if (!(Find -Name 'Обновления' -Kind Button)) {
            Act (Find -Id menuButton -Kind Button)
            $menu=WaitFor 'fixture menu' {Find -Id menu}
            Act (WaitFor 'settings' {Find -Name 'Настройки' -Kind Button -Within $menu})
        }
        Act (WaitFor 'updates section' {Find -Name 'Обновления' -Kind Button})
    }
    $checkbox=WaitFor 'automatic checkbox' {Find -Id autoUpdates -Kind CheckBox}
    if ($checkbox.GetCurrentPattern($toggle).Current.ToggleState -ne 'Off') {throw 'Fixture automatic updates unexpectedly enabled'}
}
function CheckUpdate {
    Act (WaitFor 'manual check enabled' {$b=Find -Id checkUpdates -Kind Button;if ($b -and $b.Current.IsEnabled){$b}})
    $null=WaitFor 'verified update ready' {Find -Id installUpdate -Kind Button} 90
}
function Reply([bool]$Allow) {
    if (!(IsOwned $script:proc) -or $script:proc.HasExited){throw 'Not the owned fixture process'}
    Act (Find -Id installUpdate -Kind Button)
    $null=WaitFor 'owned update confirmation' {[LightningQaInput]::ReplyToFixture($script:proc.Id,$Allow)}
}
function CheckSentinels {
    if ((Hash "$profile/user-test.txt") -cne $meta.profile_sentinel_sha256 -or (Hash "$profile/plugins/bridge-custom.json") -cne $meta.profile_plugin_sha256 -or
        (Hash "$install/local-not-managed.txt") -cne $meta.unrelated_sha256) {throw 'User sentinel or unrelated local file changed'}
}
function CheckRestart([int]$Previous) {
    if (!$script:proc.WaitForExit(30000) -or $script:proc.ExitCode -ne 0){throw 'Host did not exit normally for confirmation'}
    AttachReady $Previous
    if ((Hash $exe) -cne $meta.new_exe_sha256){throw 'Replacement EXE hash differs from the exact v2 candidate'}
}
try {
    OpenFixture;OpenUpdates;CheckUpdate
    $log=Get-Content -LiteralPath "$install/assets/requests.log"
    if (!($log -match '/axiom-lightning\.exe$') -or !($log -match '/axiom-lightning\.exe\.sig$') -or ($log -match '\.lpkg|manifest\.json')){throw 'Historical client did not select only the v1 EXE pair'}
    Pass 'Exact historical beta.1 source selected and verified only the legacy EXE/signature pair'
    $previous=$script:proc.Id;Reply $true;CheckRestart $previous
    if ((Hash "$exe.previous-$oldVersion.exe") -cne $meta.old_exe_sha256 -or
        (Test-Path -LiteralPath "$install/release-manifest.json") -or (Hash "$install/README.md") -cne $meta.stale_readme_sha256 -or (Test-Path -LiteralPath "$install/sdk/README.md")){
        throw 'Legacy step did not preserve the expected incomplete companion state'
    }
    CheckSentinels
    Pass 'Legacy confirmed upgrade restarted exact beta.2 EXE; original EXE backup, profile and incomplete companion state preserved'
    OpenUpdates
    $null=WaitFor 'visible same-version repair requirement' {(Status) -match 'комплект|восстанов'}
    if (Find -Id installUpdate -Kind Button){throw 'Full repair unexpectedly pre-authorized'}
    CheckUpdate
    $log=Get-Content -LiteralPath "$install/assets/requests.log"
    foreach ($name in "Axiom-Lightning-Update-$newVersion-x64.lpkg","Axiom-Lightning-Update-$newVersion-x64.lpkg.sig","Axiom-Lightning-Update-$newVersion-x64.manifest.json","Axiom-Lightning-Update-$newVersion-x64.manifest.json.sig"){
        if (!($log|Where-Object { $_.EndsWith("/$name",[StringComparison]::Ordinal) })){throw "Full repair did not request $name"}
    }
    Reply $false
    $null=WaitFor 'declined repair dialog closes without changes' {!$script:proc.HasExited -and ![LightningQaInput]::UpdatePromptVisible($script:proc.Id) -and (Find -Id installUpdate -Kind Button)}
    if ((Hash $exe) -cne $meta.new_exe_sha256 -or (Hash "$install/README.md") -cne $meta.stale_readme_sha256 -or (Test-Path -LiteralPath "$install/release-manifest.json")){throw 'Declined repair changed files'}
    CheckSentinels
    Pass 'New client downloaded a signed same-version full package; declining left the incomplete install untouched'
    $previous=$script:proc.Id;Reply $true;CheckRestart $previous
    $installed="$install/release-manifest.json"
    if ((Hash $installed) -cne $meta.install_manifest_sha256){throw 'Install manifest hash differs'}
    $inventory=Get-Content -Raw -LiteralPath "$fixture/expected-install-manifest.json"|ConvertFrom-Json
    foreach ($item in $inventory.files){
        $relative=$item.path.Replace('/','\')
        $file=Join-Path $install $relative
        if ((Get-Item -LiteralPath $file).Length -ne $item.size -or (Hash $file) -cne $item.sha256){throw "Restored file differs: $($item.path)"}
    }
    CheckSentinels
    if (Test-Path -LiteralPath "$install/.lightning-update-transaction"){throw 'Active transaction remained after successful restart'}
    $archives=@(Get-ChildItem -LiteralPath $install -Force -Directory | Where-Object Name -CMatch '^\.lightning-update-backup-[0-9a-f]{32}$')
    if ($archives.Count -ne 1){throw 'Expected exactly one committed full-package backup archive'}
    $archive=$archives[0].FullName
    $owner=Get-Content -Raw -LiteralPath "$archive/owner"
    $healthy=Get-Content -Raw -LiteralPath "$archive/health-ok"
    if ($owner -cnotmatch '^[0-9a-f]{32}$' -or $healthy -cne $owner -or !(Test-Path -LiteralPath "$archive/journal.json")){throw 'No durable isolated health success marker'}
    $result['committed_backup']=$archives[0].Name
    $result['health_probe_residue']=@(Get-ChildItem -LiteralPath $install -Force -Directory | Where-Object Name -CMatch '^\.lightning-health-probe-[0-9a-f]{32}$' | Select-Object -ExpandProperty Name)
    Pass "Explicit same-version repair restored all $($inventory.files.Count) files incl. docs/SDK, manifest and identical executable; profile/custom file hashes unchanged; durable health marker and backup verified"
    Act (Find -Name 'Закрыть окно' -Kind Button)
    if (!$script:proc.WaitForExit(15000) -or $script:proc.ExitCode -ne 0){throw 'Final fixture did not close normally'}
    $session=Get-Content -Raw -LiteralPath "$profile/session.json"|ConvertFrom-Json
    if ($session.repair_needed -eq $true -or $session.auto_updates -ne $false){throw 'Repair flag or user setting not restored'}
    $result.files=$inventory.files.Count
    $result.status='passed'
} catch {
    $result.status='failed';$result.error=$_.ToString()
    try { if ($script:window) { $result.last_update_status=Status } } catch {}
    if (Test-Path -LiteralPath "$install/assets/requests.log") { $result.requests=@(Get-Content -LiteralPath "$install/assets/requests.log") }
    throw
} finally {
    SaveJson "$fixture/result.json" $result
    # Preserve all evidence. Close only a still-running exact fixture EXE;
    # never enumerate or stop unrelated installed browser instances.
    if ($script:proc -and !$script:proc.HasExited -and (IsOwned $script:proc)) {
        $null=$script:proc.CloseMainWindow()
        if (!$script:proc.WaitForExit(5000)) {$script:proc.Kill()}
    }
}
