#requires -Version 7.2
# Run from the source tree after the Windows acceptance checks.
[CmdletBinding()]
param(
    [string]$Destination = (Join-Path $PSScriptRoot 'dist'),
    [string]$Binary = (Join-Path $PSScriptRoot 'target/release/axiom-lightning.exe')
)
$ErrorActionPreference = 'Stop'
Set-Location -LiteralPath $PSScriptRoot
. "$PSScriptRoot/installer/package-format.ps1"
. "$PSScriptRoot/installer/adblock-resources.ps1"
. "$PSScriptRoot/installer/adblock-dnr-resources.ps1"
$exe = Get-Item -LiteralPath $Binary
# Cargo may hardlink target/release to a build artifact. Snapshot its bytes; never ship a link.
if (($exe.Attributes -band [IO.FileAttributes]::ReparsePoint) -or ($exe.LinkType -and $exe.LinkType -ne 'HardLink')) { throw 'Invalid build executable' }
$cargo = Get-Content -LiteralPath 'Cargo.toml' -TotalCount 8
$match = @($cargo | Select-String -Pattern '^version = "([0-9]+\.[0-9]+\.[0-9]+(?:-[0-9A-Za-z.-]+)?)"$')
if ($match.Count -ne 1) { throw 'Cannot read the package version from Cargo.toml' }
$version = $match[0].Matches[0].Groups[1].Value
if ($exe.VersionInfo.ProductVersion -notin @($version, "$version.0") -or $exe.VersionInfo.ProductName -ne 'Axiom Lightning') {
    throw "Unexpected product or release version ($($exe.VersionInfo.ProductVersion)); expected $version"
}
$exeBytes = [IO.File]::ReadAllBytes($exe.FullName)
$payload = [Text.Encoding]::ASCII.GetString($exeBytes)
$withAdblock = $payload.Contains('plugins/lightning-adblock.json')
$rules = 'plugins/lightning-adblock.json'
if (!$withAdblock) { throw 'The full release/update requires the official AdBlock-enabled build' }
Confirm-LightningNoLink (Get-Item -LiteralPath $rules)
if (!$payload.Contains((Get-FileHash -LiteralPath $rules).Hash.ToLowerInvariant())) {
    throw 'AdBlock rules differ from the build. Rebuild before packaging.'
}
foreach ($old in @('axiom-agent.axiom-browser.workers.dev','179-254-172-240.sslip.io','github.com/mylifeitsbest/axiom/releases','AxiomPersonal','AXIOM_PROFILE')) {
    if ($payload.Contains($old)) { throw "Unexpected legacy integration in binary: $old" }
}
foreach ($required in @('lightning.localhost','LIGHTNING_PROFILE','tabs.count_changed','ui.toolbar')) {
    if (!$payload.Contains($required)) { throw "Missing release marker: $required" }
}
function Get-LightningWindowsCrates([string[]]$Features) {
    $tree = cargo tree @Features --locked --offline --target x86_64-pc-windows-msvc --edges normal,build --prefix none --format '{p}|{l}'
    if ($LASTEXITCODE) { throw 'Cannot inspect Windows dependency tree' }
    $tree | Where-Object { $_ -notmatch '^axiom-lightning ' } | ForEach-Object { $_ -replace ' \(\*\)$','' } | Sort-Object -Unique
}
# Core must remain independent of the optional engine; distribution licenses
# and notices must cover the actual full-feature build, not the Core tree.
$coreCrates = @(Get-LightningWindowsCrates @('--no-default-features'))
if ($coreCrates -match '^(adblock|argon2|aes|rusqlite|zip|ring) v') { throw 'Optional dependencies found in Core' }
$crates = @(Get-LightningWindowsCrates @('--features','adblock'))
$engine = @($crates | Where-Object { $_ -match '^adblock v' })
$hasData = Test-Path -LiteralPath "$PSScriptRoot/resources/adblock"
$dataResources = @()
if ($engine.Count -or $hasData) {
    if ($engine.Count -ne 1 -or $engine[0] -cne 'adblock v0.14.0|MPL-2.0') {
        throw 'Review the optional AdBlock engine version and license before packaging'
    }
    $dataResources = @(Get-LightningAdBlockResources $PSScriptRoot $payload)
}
$dnrResources = @()
if ($version -eq '0.3.0-beta.5' -or (Test-LightningDnrResourceRequirement $PSScriptRoot $payload)) {
    if (!$dataResources.Count -or !$engine.Count) { throw 'DNR requires the optional full AdBlock engine' }
    $dnrResources = @(Get-LightningDnrResources $PSScriptRoot $payload)
}
$stage = Join-Path $PSScriptRoot "target/package-$([Guid]::NewGuid().ToString('N'))"
$bundle = New-Item -ItemType Directory -Path "$stage/Axiom-Lightning"
$null = New-Item -ItemType Directory -Path "$bundle/licenses"
$rootDocs = @('LICENSE','README.md','AGENT.md','THIRD_PARTY.md','SECURITY.md','TOOLS.md',
    'ADBLOCK.md','DEPENDENCIES.md','QA.md','CONTRACT.md','UPDATES.md','ROADMAP.md','BUGS.md')
foreach ($doc in $rootDocs) { Confirm-LightningNoLink (Get-Item -LiteralPath $doc -Force) }
[IO.File]::WriteAllBytes("$bundle/axiom-lightning.exe",$exeBytes)
$snapshot=Get-Item -LiteralPath "$bundle/axiom-lightning.exe"
Confirm-LightningNoLink $snapshot
if ($snapshot.VersionInfo.ProductVersion -notin @($version,"$version.0") -or $snapshot.VersionInfo.ProductName -ne 'Axiom Lightning') { throw 'Build snapshot version changed' }
Copy-Item -LiteralPath $rootDocs -Destination $bundle
$null = New-Item -ItemType Directory -Path "$bundle/plugins"
Copy-Item -LiteralPath $rules -Destination "$bundle/plugins"
# Explicit payload inventory prevents accidental bundling of unrelated local SDK files.
Confirm-LightningTree 'sdk'
foreach ($path in $script:LightningRequiredFiles | Where-Object { $_.StartsWith('sdk/',[StringComparison]::Ordinal) }) {
    $null = New-Item -ItemType Directory -Force -Path (Split-Path -Parent "$bundle/$path")
    Copy-Item -LiteralPath $path -Destination "$bundle/$path"
}
if ($dataResources.Count) {
    Copy-LightningAdBlockResources $dataResources $bundle.FullName
    # Keep the CC BY-SA data attribution and full license in the independently
    # downloadable Notices ZIP as well as in the resource directory.
    Copy-Item -LiteralPath "$bundle/resources/adblock/NOTICE.md" -Destination "$bundle/licenses/EasyList-EasyPrivacy-NOTICE.md"
    Copy-Item -LiteralPath "$bundle/resources/adblock/CC-BY-SA-3.0.html" -Destination "$bundle/licenses/EasyList-EasyPrivacy-CC-BY-SA-3.0.html"
    Copy-Item -LiteralPath "$bundle/resources/adblock/sources.json" -Destination "$bundle/licenses/EasyList-EasyPrivacy-sources.json"
}
if ($dnrResources.Count) {
    # Optional data-only distribution, never installed/activated as a browser
    # extension by packaging or MSI. The host controls opt-in at runtime.
    Copy-LightningAdBlockResources $dnrResources $bundle.FullName
    foreach ($name in 'NOTICE.md','CC-BY-SA-3.0.html','metadata.json') {
        Copy-Item -LiteralPath "$bundle/resources/adblock-dnr/$name" -Destination "$bundle/licenses/DNR-EasyList-EasyPrivacy-$name"
    }
}
$crates | Set-Content -LiteralPath "$bundle/licenses/DEPENDENCIES.txt" -Encoding utf8NoBOM
$coreCrates | Set-Content -LiteralPath "$bundle/licenses/CORE-DEPENDENCIES.txt" -Encoding utf8NoBOM
$cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $HOME '.cargo' }
# Exact fallback notices for registry archives that omit their legal text.
# Do not silently apply an old fallback to a newer crate or different license.
$fallback = @{
    'flatbuffers-25.12.19' = @('Apache-2.0','cfc7749b96f63bd31c3c42b5c471bf756814053e847c10f3eb003417bc523d30')
    'seahash-4.1.0' = @('MIT','23f18e03dc49df91622fe2a76176497404e46ced8a715d9d2b67a7446571cca3')
    'selectors-0.32.0' = @('MPL-2.0','3f3d9e0024b1921b067d6f7f88deb4a60cbe7a78e76c64e3f1d7fc3b779b9d04')
}
$usedFallback = $false
$lock = Get-Content -LiteralPath 'Cargo.lock' -Raw
$mpl = [Collections.Generic.List[string]]::new()
foreach ($crate in $crates) {
    if ($crate -notmatch '^([a-zA-Z_0-9-]+) v([a-zA-Z0-9_.+-]+)(?: \(proc-macro\))?\|(.+)$') {throw "Unparsed package $crate"}
    $name = $Matches[1]
    $crateVersion = $Matches[2]
    $spdx = $Matches[3]
    $dir = "$name-$crateVersion"
    if ($spdx -match '\bMPL-2\.0\b') {
        # Link the corresponding unmodified MPL source crate, not merely a
        # project home page or a possibly different latest version.
        $pattern = '(?m)^name = "'+[regex]::Escape($name)+'"\r?\nversion = "'+[regex]::Escape($crateVersion)+'"\r?\nsource = "registry\+https://github\.com/rust-lang/crates\.io-index"\r?\nchecksum = "([0-9a-f]{64})"'
        $locked = [regex]::Matches($lock,$pattern)
        if ($locked.Count -ne 1) { throw "No exact registry checksum for MPL source: $dir" }
        $mpl.Add("$name $crateVersion ($spdx)")
        $mpl.Add("https://crates.io/api/v1/crates/$name/$crateVersion/download")
        $mpl.Add("Registry source SHA-256: $($locked[0].Groups[1].Value)")
        $mpl.Add('')
    }
    $license = @(Get-ChildItem -Path "$cargoHome/registry/src/*/$dir/*" -File | Where-Object Name -Match '^(COPYING|LICENSE|LICENCE|NOTICE|UNLICENSE)')
    if (!$license -and $name -match '^webview2-com') {
        (Get-Content -Raw -LiteralPath 'LICENSE').Replace('2026 Axiom contributors','2021 Bill Avery') | Set-Content -LiteralPath "$bundle/licenses/$dir-MIT" -Encoding utf8NoBOM
    } elseif (!$license -and $fallback.ContainsKey($dir) -and $fallback[$dir][0] -ceq $spdx) {
        $notice = Get-Item -LiteralPath "$PSScriptRoot/installer/notices/$dir-LICENSE" -Force
        Confirm-LightningNoLink $notice
        if ((Get-FileHash -LiteralPath $notice.FullName).Hash.ToLowerInvariant() -cne $fallback[$dir][1]) {
            throw "Pinned fallback license changed: $dir"
        }
        Copy-Item -LiteralPath $notice.FullName -Destination "$bundle/licenses/$dir-LICENSE"
        $usedFallback = $true
    } elseif (!$license) { throw "Missing notices for $dir" }
    foreach ($notice in $license) {
        Confirm-LightningNoLink $notice
        $destinationNotice = "$bundle/licenses/$dir-" + $notice.Name
        if (Test-Path -LiteralPath $destinationNotice) {
            if ((Get-FileHash -LiteralPath $destinationNotice).Hash -cne (Get-FileHash -LiteralPath $notice.FullName).Hash) {
                throw "Conflicting notice copies for $dir"
            }
        } else { Copy-Item -LiteralPath $notice.FullName -Destination $destinationNotice }
    }
}
if ($usedFallback) {
    $fallbackSources = Get-Item -LiteralPath "$PSScriptRoot/installer/notices/SOURCES.md" -Force
    Confirm-LightningNoLink $fallbackSources
    Copy-Item -LiteralPath $fallbackSources.FullName -Destination "$bundle/licenses/CRATE-NOTICE-SOURCES.md"
}
if ($mpl.Count) {
    @('Corresponding MPL-2.0 source code for unmodified registry dependencies.',
      'These exact-version source archives are publicly available under their own licenses.',
      'Cargo.lock checksum identifies each source archive; all other code keeps its declared license.',
      '') + $mpl.ToArray() | Set-Content -LiteralPath "$bundle/licenses/MPL-SOURCES.txt" -Encoding utf8NoBOM
}
$null = New-LightningInstallManifest $bundle.FullName $version
$destinationDirectory = New-Item -ItemType Directory -Path $Destination -Force
Confirm-LightningNoLink $destinationDirectory
$Destination = $destinationDirectory.FullName
$stem = "Axiom-Lightning-Core-$version"
$archive = Join-Path $Destination "$stem-win-x64.zip"
$source = Join-Path $Destination "$stem-source.zip"
$portable = Join-Path $Destination "Axiom-Lightning-Update-$version-x64.lpkg"
$descriptor = Join-Path $Destination "Axiom-Lightning-Update-$version-x64.manifest.json"
$msi = Join-Path $Destination "Axiom-Lightning-Setup-$version-x64.msi"
foreach ($path in $archive,$source,$portable,$descriptor,$msi,(Join-Path $Destination 'axiom-lightning.exe'),(Join-Path $Destination 'SHA256SUMS.txt')) {
    if ((Test-Path -LiteralPath $path) -or (Test-Path -LiteralPath ($path+'.sig'))) {
        throw "Use a new release destination; artifact already exists: $path"
    }
}
$pluginDirectory = New-Item -ItemType Directory -Path "$Destination/plugins" -Force
Confirm-LightningNoLink $pluginDirectory
Copy-Item -LiteralPath $rules -Destination "$Destination/plugins"
Copy-Item -LiteralPath "$bundle/axiom-lightning.exe" -Destination $Destination
$null = New-LightningPortablePackage $bundle.FullName $version $portable
[IO.Compression.ZipFile]::CreateFromDirectory($bundle.FullName, "$stage/app.zip", [IO.Compression.CompressionLevel]::Optimal, $true)
Copy-Item -LiteralPath "$stage/app.zip" -Destination $archive
$src = New-Item -ItemType Directory -Path "$stage/lightning"
$null = New-Item -ItemType Directory -Path "$src/plugins"
Copy-Item -LiteralPath $rules -Destination "$src/plugins"
if ($dataResources.Count) { Copy-LightningAdBlockResources $dataResources $src.FullName }
if ($dnrResources.Count) { Copy-LightningAdBlockResources $dnrResources $src.FullName }
if (Test-Path -LiteralPath '.gitattributes') {
    Confirm-LightningNoLink (Get-Item -LiteralPath '.gitattributes' -Force)
    Copy-Item -LiteralPath '.gitattributes' -Destination $src
}
foreach ($item in '.cargo','Cargo.toml','Cargo.lock','build.rs','src','sdk','ui','tests','installer','LICENSE','README.md','AGENT.md','THIRD_PARTY.md','SECURITY.md','CONTRACT.md','UPDATES.md','ROADMAP.md','BUGS.md','sign-release.ps1','package.ps1','install-local.ps1','TOOLS.md','ADBLOCK.md','DEPENDENCIES.md','QA.md','.gitignore') {
    $entry = Get-Item -LiteralPath $item -Force
    if ($entry.PSIsContainer) { Confirm-LightningTree $entry.FullName } else { Confirm-LightningNoLink $entry }
    Copy-Item -LiteralPath $item -Destination $src -Recurse
}
foreach ($folder in 'qa','bench') {
    $null = New-Item -ItemType Directory -Path "$src/$folder"
    Get-ChildItem -LiteralPath $folder -File | Where-Object Extension -In '.cs','.ps1','.py','.md','.js','.cjs' |
        ForEach-Object { Confirm-LightningNoLink $_; $_ } |
        Copy-Item -Destination "$src/$folder"
}
[IO.Compression.ZipFile]::CreateFromDirectory($src.FullName, "$stage/source.zip", [IO.Compression.CompressionLevel]::Optimal, $true)
Copy-Item -LiteralPath "$stage/source.zip" -Destination $source -Force
Get-FileHash -Algorithm SHA256 -LiteralPath $archive,$source,$portable,(Join-Path $Destination 'axiom-lightning.exe') | ForEach-Object {
    $_.Hash.ToLowerInvariant() + '  ' + (Split-Path -Leaf $_.Path)
} | Set-Content -LiteralPath "$Destination/SHA256SUMS.txt" -Encoding utf8NoBOM
if ($withAdblock) {
    (Get-FileHash -LiteralPath $rules).Hash.ToLowerInvariant() + '  ' + $rules |
        Add-Content -LiteralPath "$Destination/SHA256SUMS.txt" -Encoding utf8NoBOM
}
Get-Content -LiteralPath "$Destination/SHA256SUMS.txt"
