#requires -Version 7.2
# Prepare the explicit upload set after building, testing and signing all four
# release artifacts. No network or upload action occurs in this script.
param([Parameter(Mandatory)][string]$Destination)
$ErrorActionPreference='Stop'
$root = Split-Path -Parent $PSScriptRoot
. "$PSScriptRoot/package-format.ps1"
$target = Get-Item -LiteralPath $Destination
Confirm-LightningNoLink $target
$dest = $target.FullName
$exe = Get-Item -LiteralPath "$dest/axiom-lightning.exe"
$version = (Get-Content -LiteralPath "$root/Cargo.toml" -TotalCount 8 | Select-String -Pattern '^version = "([0-9]+\.[0-9]+\.[0-9]+(?:-[0-9A-Za-z.-]+)?)"$' | Select-Object -First 1).Matches[0].Groups[1].Value
if (!$version -or $exe.VersionInfo.ProductVersion -notin @($version,"$version.0")) {throw 'Wrong release version'}
$msi = "Axiom-Lightning-Setup-$version-x64.msi"
$portable = "Axiom-Lightning-Update-$version-x64.lpkg"
$descriptor = "Axiom-Lightning-Update-$version-x64.manifest.json"
$release = Confirm-LightningReleaseDescriptor (Join-Path $dest $descriptor) $version

# Verify signatures using the same public key embedded in the release build.
# No private key is loaded here. The documented signing workflow exports only
# LIGHTNING_UPDATE_PUBLIC_KEY; disposable QA supplies its ephemeral public key.
$hex = $env:LIGHTNING_UPDATE_PUBLIC_KEY
if ($hex -notmatch '\A[0-9A-Fa-f]{128}\z') { throw 'Set LIGHTNING_UPDATE_PUBLIC_KEY before preparing signed release assets' }
$pointBytes = [Convert]::FromHexString($hex)
$point = [Security.Cryptography.ECPoint]::new()
$point.X = $pointBytes[0..31]; $point.Y = $pointBytes[32..63]
$params = [Security.Cryptography.ECParameters]::new()
$params.Curve = [Security.Cryptography.ECCurve+NamedCurves]::nistP256
$params.Q = $point
$key = [Security.Cryptography.ECDsa]::Create($params)
try {
    $domains = [ordered]@{'axiom-lightning.exe'='update-v1';$msi='msi-v1';$portable='lpkg-v2';$descriptor='manifest-v2'}
    foreach ($name in $domains.Keys) {
        $asset = Get-Item -LiteralPath "$dest/$name"
        $signature = Get-Item -LiteralPath "$dest/$name.sig"
        Confirm-LightningNoLink $asset
        Confirm-LightningNoLink $signature
        if ($signature.Length -ne 64) { throw "Invalid signature size: $name" }
        $hash = [Security.Cryptography.IncrementalHash]::CreateHash([Security.Cryptography.HashAlgorithmName]::SHA256)
        $input = [IO.File]::Open($asset.FullName,[IO.FileMode]::Open,[IO.FileAccess]::Read,[IO.FileShare]::Read)
        try {
            $hash.AppendData([Text.Encoding]::ASCII.GetBytes('Axiom Lightning/windows-x64/'+$domains[$name]+[char]0+$version+[char]0))
            $buffer=[byte[]]::new(1MB)
            while (($n=$input.Read($buffer,0,$buffer.Length)) -gt 0) { $hash.AppendData($buffer,0,$n) }
            $digest=$hash.GetHashAndReset()
            if (!$key.VerifyHash($digest,[IO.File]::ReadAllBytes($signature.FullName),[Security.Cryptography.DSASignatureFormat]::IeeeP1363FixedFieldConcatenation)) {
                throw "Signature does not match publisher public key: $name"
            }
        } finally { $input.Dispose(); $hash.Dispose() }
    }
} finally { $key.Dispose() }

$names = @(
    $msi,"$msi.sig",$portable,"$portable.sig",$descriptor,"$descriptor.sig",
    "Axiom-Lightning-Core-$version-win-x64.zip","Axiom-Lightning-Core-$version-source.zip",
    'axiom-lightning.exe','axiom-lightning.exe.sig',
    'PLUGIN_AGENT_GUIDE.md','plugin-template.json','rhythm.json','manifest.schema.json',
    'hide-youtube-shorts.json','watch-takeover.json',
    'lightning-adblock.json','LICENSE','THIRD_PARTY.md',"Axiom-Lightning-Notices-$version.zip"
)
$stage=(New-Item -ItemType Directory -Path "$root/target/notices-$([guid]::NewGuid().ToString('N'))").FullName
[IO.Compression.ZipFile]::ExtractToDirectory("$dest/Axiom-Lightning-Core-$version-win-x64.zip",$stage)
$payload=Join-Path $stage 'Axiom-Lightning'
$meta=Confirm-LightningBundle $payload $version
Confirm-LightningSameBytes $meta.Bytes $release.Portable.Bytes 'Portable ZIP and update package install manifest'
if ((Get-FileHash -LiteralPath "$payload/axiom-lightning.exe").Hash -ne (Get-FileHash -LiteralPath $exe.FullName).Hash) {
    throw 'Portable ZIP differs from standalone executable'
}
# New full-engine packages must carry the exact data and reproducible compiler
# in the source archive as well as the signed payload. No separate unsigned
# filter downloads are published. The data legal files are also in Notices.
$binaryText=[Text.Encoding]::ASCII.GetString([IO.File]::ReadAllBytes($exe.FullName))
if ($version -eq '0.3.0-beta.5' -or $binaryText.Contains('easylist-lightning.txt') -or (Test-Path -LiteralPath "$payload/resources/adblock")) {
    . "$PSScriptRoot/adblock-resources.ps1"
    [IO.Compression.ZipFile]::ExtractToDirectory("$dest/Axiom-Lightning-Core-$version-source.zip","$stage/source")
    $listResources=@(Get-LightningAdBlockResources "$stage/source/lightning" $binaryText)
    foreach ($record in $listResources) {
        $file=Get-Item -LiteralPath (Join-Path $payload $record.RelativePath) -Force
        Confirm-LightningNoLink $file
        if ($file.Length -ne $record.Size -or (Get-FileHash -LiteralPath $file.FullName).Hash.ToLowerInvariant() -cne $record.Sha256) {
            throw "AdBlock source and packaged data differ: $($record.RelativePath)"
        }
    }
    foreach ($name in 'NOTICE.md','CC-BY-SA-3.0.html','sources.json') {
        if ((Get-FileHash -LiteralPath "$payload/resources/adblock/$name").Hash -cne
            (Get-FileHash -LiteralPath "$payload/licenses/EasyList-EasyPrivacy-$name").Hash) {
            throw "AdBlock data notice differs: $name"
        }
    }
    . "$PSScriptRoot/adblock-dnr-resources.ps1"
    if ($version -eq '0.3.0-beta.5' -or (Test-LightningDnrResourceRequirement "$stage/source/lightning" $binaryText)) {
        $dnrResources=@(Get-LightningDnrResources "$stage/source/lightning" $binaryText)
        $dnrFiles=@(Get-ChildItem -LiteralPath "$payload/resources/adblock-dnr" -File -Recurse -Force)
        if ($dnrFiles.Count -ne $dnrResources.Count) { throw 'Unexpected packaged DNR resource inventory' }
        foreach ($record in $dnrResources) {
            $file=Get-Item -LiteralPath (Join-Path $payload $record.RelativePath) -Force
            Confirm-LightningNoLink $file
            if ($file.Length -ne $record.Size -or (Get-FileHash -LiteralPath $file.FullName).Hash.ToLowerInvariant() -cne $record.Sha256) {
                throw "DNR source and packaged data differ: $($record.RelativePath)"
            }
        }
        foreach ($name in 'NOTICE.md','CC-BY-SA-3.0.html','metadata.json') {
            if ((Get-FileHash -LiteralPath "$payload/resources/adblock-dnr/$name").Hash -cne
                (Get-FileHash -LiteralPath "$payload/licenses/DNR-EasyList-EasyPrivacy-$name").Hash) {
                throw "DNR data notice differs: $name"
            }
        }
    }
}
foreach ($file in 'sdk/PLUGIN_AGENT_GUIDE.md','sdk/plugin-template.json','sdk/rhythm.json','sdk/manifest.schema.json',
    'sdk/examples/hide-youtube-shorts.json','sdk/examples/watch-takeover.json','LICENSE','THIRD_PARTY.md','plugins/lightning-adblock.json') {
    $output=Join-Path $dest (Split-Path -Leaf $file)
    if (Test-Path -LiteralPath $output) { Confirm-LightningNoLink (Get-Item -LiteralPath $output -Force) }
    # Publish the exact companion bytes from the verified package rather than a
    # mutable checkout which may have changed since compilation.
    Copy-Item -LiteralPath "$payload/$file" -Destination $output -Force
    if ((Get-FileHash -LiteralPath "$payload/$file").Hash -ne (Get-FileHash -LiteralPath $output).Hash) {
        throw "Portable ZIP differs from release file $file"
    }
}
$notices=Join-Path $dest "Axiom-Lightning-Notices-$version.zip"
if (Test-Path -LiteralPath $notices) { Confirm-LightningNoLink (Get-Item -LiteralPath $notices -Force) }
[IO.Compression.ZipFile]::CreateFromDirectory("$payload/licenses","$stage/notices.zip")
Copy-Item -LiteralPath "$stage/notices.zip" -Destination $notices -Force
if (Test-Path -LiteralPath "$dest/SHA256SUMS.txt") { Confirm-LightningNoLink (Get-Item -LiteralPath "$dest/SHA256SUMS.txt" -Force) }
$names | ForEach-Object {
    $file=Get-Item -LiteralPath "$dest/$_"
    Confirm-LightningNoLink $file
    if (!$file.Length) {throw "Invalid asset $_"}
    (Get-FileHash -LiteralPath $file.FullName).Hash.ToLowerInvariant()+'  '+$file.Name
} | Set-Content -LiteralPath "$dest/SHA256SUMS.txt" -Encoding utf8NoBOM
Write-Output "Prepared $($names.Count) signed/verified release files and SHA256SUMS.txt. No upload performed."
