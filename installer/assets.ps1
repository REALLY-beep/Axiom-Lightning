#requires -Version 7.2
# Prepare the explicit upload set after building the MSI and signing the EXE.
param([Parameter(Mandatory)][string]$Destination)
$ErrorActionPreference='Stop'
$root = Split-Path -Parent $PSScriptRoot
$dest = (Get-Item -LiteralPath $Destination).FullName
$exe = Get-Item -LiteralPath "$dest/axiom-lightning.exe"
$version = (Get-Content -LiteralPath "$root/Cargo.toml" -TotalCount 8 | Select-String -Pattern '^version = "([0-9]+\.[0-9]+\.[0-9]+(?:-[0-9A-Za-z.-]+)?)"$' | Select-Object -First 1).Matches[0].Groups[1].Value
if (!$version -or $exe.VersionInfo.ProductVersion -notin @($version,"$version.0")) {throw 'Wrong release version'}
foreach ($signature in 'axiom-lightning.exe.sig',"Axiom-Lightning-Setup-$version-x64.msi.sig") {
    if ((Get-Item -LiteralPath "$dest/$signature").Length -ne 64) { throw "Missing signature $signature" }
}
$names = @(
    "Axiom-Lightning-Setup-$version-x64.msi","Axiom-Lightning-Setup-$version-x64.msi.sig","Axiom-Lightning-Core-$version-win-x64.zip",
    "Axiom-Lightning-Core-$version-source.zip",'axiom-lightning.exe','axiom-lightning.exe.sig',
    'PLUGIN_AGENT_GUIDE.md','plugin-template.json','rhythm.json','manifest.schema.json',
    'hide-youtube-shorts.json','watch-takeover.json',
    'lightning-adblock.json','LICENSE','THIRD_PARTY.md',"Axiom-Lightning-Notices-$version.zip"
)
foreach ($file in 'PLUGIN_AGENT_GUIDE.md','plugin-template.json','rhythm.json','manifest.schema.json',
    'examples/hide-youtube-shorts.json','examples/watch-takeover.json') {
    Copy-Item -LiteralPath "$root/sdk/$file" -Destination $dest -Force
}
foreach ($file in 'LICENSE','THIRD_PARTY.md','plugins/lightning-adblock.json') {
    Copy-Item -LiteralPath "$root/$file" -Destination $dest -Force
}
$stage=(New-Item -ItemType Directory -Path "$root/target/notices-$([guid]::NewGuid().ToString('N'))").FullName
[IO.Compression.ZipFile]::ExtractToDirectory("$dest/Axiom-Lightning-Core-$version-win-x64.zip",$stage)
$payload = Join-Path $stage 'Axiom-Lightning'
foreach ($file in 'axiom-lightning.exe','plugins/lightning-adblock.json','sdk/PLUGIN_AGENT_GUIDE.md','sdk/plugin-template.json','sdk/rhythm.json','sdk/manifest.schema.json','sdk/examples/hide-youtube-shorts.json','sdk/examples/watch-takeover.json','LICENSE','THIRD_PARTY.md') {
    if ((Get-FileHash -LiteralPath "$payload/$file").Hash -ne (Get-FileHash -LiteralPath (Join-Path $dest (Split-Path -Leaf $file))).Hash) {
        throw "Portable ZIP differs from release file $file"
    }
}
[IO.Compression.ZipFile]::CreateFromDirectory("$payload/licenses","$stage/notices.zip")
Copy-Item -LiteralPath "$stage/notices.zip" -Destination "$dest/Axiom-Lightning-Notices-$version.zip" -Force
$names | ForEach-Object {
    $file=Get-Item -LiteralPath "$dest/$_"
    if ($file.LinkType -or !$file.Length) {throw "Invalid asset $_"}
    (Get-FileHash -LiteralPath $file.FullName).Hash.ToLowerInvariant()+'  '+$file.Name
} | Set-Content -LiteralPath "$dest/SHA256SUMS.txt" -Encoding utf8NoBOM
Write-Output "Prepared $($names.Count) files and SHA256SUMS.txt. No upload performed."
