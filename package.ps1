#requires -Version 7.2
# Run from the source tree after the Windows acceptance checks.
[CmdletBinding()]
param([string]$Destination = (Join-Path $PSScriptRoot 'dist'))
$ErrorActionPreference = 'Stop'
Set-Location -LiteralPath $PSScriptRoot
$exe = Get-Item -LiteralPath 'target/release/axiom-lightning.exe'
$cargo = Get-Content -LiteralPath 'Cargo.toml' -TotalCount 8
$match = @($cargo | Select-String -Pattern '^version = "([0-9]+\.[0-9]+\.[0-9]+(?:-[0-9A-Za-z.-]+)?)"$')
if ($match.Count -ne 1) { throw 'Cannot read the package version from Cargo.toml' }
$version = $match[0].Matches[0].Groups[1].Value
if ($exe.VersionInfo.ProductVersion -notin @($version, "$version.0") -or $exe.VersionInfo.ProductName -ne 'Axiom Lightning') {
    throw "Unexpected product or release version ($($exe.VersionInfo.ProductVersion)); expected $version"
}
$payload = [Text.Encoding]::ASCII.GetString([IO.File]::ReadAllBytes($exe.FullName))
$withAdblock = $payload.Contains('plugins/lightning-adblock.json')
$rules = 'plugins/lightning-adblock.json'
if ($withAdblock -and !$payload.Contains((Get-FileHash -LiteralPath $rules).Hash.ToLowerInvariant())) {
    throw 'AdBlock rules differ from the build. Rebuild before packaging.'
}
foreach ($old in @('axiom-agent.axiom-browser.workers.dev','179-254-172-240.sslip.io','github.com/mylifeitsbest/axiom/releases','AxiomPersonal','AXIOM_PROFILE')) {
    if ($payload.Contains($old)) { throw "Unexpected legacy integration in binary: $old" }
}
foreach ($required in @('lightning.localhost','LIGHTNING_PROFILE','tabs.count_changed','ui.toolbar')) {
    if (!$payload.Contains($required)) { throw "Missing release marker: $required" }
}
$tree = cargo tree --features adblock --locked --offline --target x86_64-pc-windows-msvc --edges normal,build --prefix none --format '{p}|{l}'
if ($LASTEXITCODE) { throw 'Cannot inspect Windows dependency tree' }
$crates = @($tree | Where-Object { $_ -notmatch '^axiom-lightning ' } | ForEach-Object { $_ -replace ' \(\*\)$','' } | Sort-Object -Unique)
if ($crates -match '^(adblock|argon2|aes|rusqlite|zip|ring) v') { throw 'Optional dependencies found in Core' }
$stage = Join-Path $PSScriptRoot "target/package-$([Guid]::NewGuid().ToString('N'))"
$bundle = New-Item -ItemType Directory -Path "$stage/Axiom-Lightning"
$null = New-Item -ItemType Directory -Path "$bundle/licenses"
Copy-Item -LiteralPath $exe.FullName,'LICENSE','README.md','AGENT.md','THIRD_PARTY.md','SECURITY.md','TOOLS.md','ADBLOCK.md','DEPENDENCIES.md','QA.md','CONTRACT.md','UPDATES.md','ROADMAP.md','BUGS.md' -Destination $bundle
if ($withAdblock) {
    $null = New-Item -ItemType Directory -Path "$bundle/plugins"
    Copy-Item -LiteralPath $rules -Destination "$bundle/plugins"
}
Copy-Item -LiteralPath 'sdk' -Destination $bundle -Recurse
$crates | Set-Content -LiteralPath "$bundle/licenses/DEPENDENCIES.txt" -Encoding utf8NoBOM
$cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $HOME '.cargo' }
foreach ($crate in $crates) {
    if ($crate -notmatch '^([a-zA-Z_0-9-]+) v([a-zA-Z0-9_.+-]+)') {throw "Unparsed package $crate"}
    $name = $Matches[1]
    $dir = $name + '-' + $Matches[2]
    $license = @(Get-ChildItem -Path "$cargoHome/registry/src/*/$dir/*" -File | Where-Object Name -Match '^(COPYING|LICENSE|LICENCE|NOTICE|UNLICENSE)')
    if (!$license -and $name -match '^webview2-com') {
        (Get-Content -Raw -LiteralPath 'LICENSE').Replace('2026 Axiom contributors','2021 Bill Avery') | Set-Content -LiteralPath "$bundle/licenses/$dir-MIT" -Encoding utf8NoBOM
    } elseif (!$license) { throw "Missing notices for $dir" }
    foreach ($notice in $license) {
        Copy-Item -LiteralPath $notice.FullName -Destination ("$bundle/licenses/$dir-" + $notice.Name)
    }
}
$null = New-Item -ItemType Directory -Path $Destination -Force
$stem = "Axiom-Lightning-Core-$version"
if ($withAdblock) {
    $null = New-Item -ItemType Directory -Path "$Destination/plugins" -Force
    Copy-Item -LiteralPath $rules -Destination "$Destination/plugins" -Force
}
$archive = Join-Path $Destination "$stem-win-x64.zip"
$source = Join-Path $Destination "$stem-source.zip"
Copy-Item -LiteralPath $exe.FullName -Destination $Destination -Force
[IO.Compression.ZipFile]::CreateFromDirectory($bundle.FullName, "$stage/app.zip", [IO.Compression.CompressionLevel]::Optimal, $true)
Copy-Item -LiteralPath "$stage/app.zip" -Destination $archive -Force
$src = New-Item -ItemType Directory -Path "$stage/lightning"
$null = New-Item -ItemType Directory -Path "$src/plugins"
Copy-Item -LiteralPath $rules -Destination "$src/plugins"
foreach ($item in '.cargo','Cargo.toml','Cargo.lock','build.rs','src','sdk','ui','tests','installer','LICENSE','README.md','AGENT.md','THIRD_PARTY.md','SECURITY.md','CONTRACT.md','UPDATES.md','ROADMAP.md','BUGS.md','sign-release.ps1','package.ps1','install-local.ps1','TOOLS.md','ADBLOCK.md','DEPENDENCIES.md','QA.md','.gitignore') {
    Copy-Item -LiteralPath $item -Destination $src -Recurse
}
foreach ($folder in 'qa','bench') {
    $null = New-Item -ItemType Directory -Path "$src/$folder"
    Get-ChildItem -LiteralPath $folder -File | Where-Object Extension -In '.cs','.ps1','.py','.md','.js' |
        Copy-Item -Destination "$src/$folder"
}
[IO.Compression.ZipFile]::CreateFromDirectory($src.FullName, "$stage/source.zip", [IO.Compression.CompressionLevel]::Optimal, $true)
Copy-Item -LiteralPath "$stage/source.zip" -Destination $source -Force
Get-FileHash -Algorithm SHA256 -LiteralPath $archive,$source,$exe.FullName | ForEach-Object {
    $_.Hash.ToLowerInvariant() + '  ' + (Split-Path -Leaf $_.Path)
} | Set-Content -LiteralPath "$Destination/SHA256SUMS.txt" -Encoding utf8NoBOM
if ($withAdblock) {
    (Get-FileHash -LiteralPath $rules).Hash.ToLowerInvariant() + '  ' + $rules |
        Add-Content -LiteralPath "$Destination/SHA256SUMS.txt" -Encoding utf8NoBOM
}
Get-Content -LiteralPath "$Destination/SHA256SUMS.txt"
