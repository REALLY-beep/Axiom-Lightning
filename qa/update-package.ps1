#requires -Version 7.2
# Acceptance of the real unsigned build and an isolated one-use signed copy.
# Never registers an MSI, reads the publisher private key, or uploads a file.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Destination,
    [switch]$SkipMsiAdmin,
    [switch]$TestSignatures
)
$ErrorActionPreference='Stop'
$root=Split-Path -Parent $PSScriptRoot
. "$root/installer/package-format.ps1"
$version=@(Get-Content -LiteralPath "$root/Cargo.toml" -TotalCount 8|Select-String -Pattern '^version = "([0-9]+\.[0-9]+\.[0-9]+(?:-[0-9A-Za-z.-]+)?)"$')[0].Matches[0].Groups[1].Value
Confirm-LightningVersion $version
$dest=(Get-Item -LiteralPath $Destination).FullName
$stage=(New-Item -ItemType Directory -Path "$root/target/beta2-format-qa-$([guid]::NewGuid().ToString('N'))").FullName
$steps=[Collections.Generic.List[string]]::new()
$result=[ordered]@{version=$version;status='running';steps=$steps}
function Pass([string]$Message) { $steps.Add($Message); Write-Output "PASS $Message" }
function Expect-Rejected([string]$Label,[scriptblock]$Action) {
    $failed=$false
    try { $null=& $Action }
    catch { $failed=$true }
    if (!$failed) { throw "Expected rejection: $Label" }
    Pass $Label
}
function Write-And-Reject([string]$Label,[string]$Name,[byte[]]$Bytes) {
    $path=Join-Path $stage $Name
    [IO.File]::WriteAllBytes($path,$Bytes)
    Expect-Rejected $Label { Read-LightningPortablePackage $path $version }
}
$portableName="Axiom-Lightning-Update-$version-x64.lpkg"
$descriptorName="Axiom-Lightning-Update-$version-x64.manifest.json"
$msiName="Axiom-Lightning-Setup-$version-x64.msi"
$zipName="Axiom-Lightning-Core-$version-win-x64.zip"
$sourceName="Axiom-Lightning-Core-$version-source.zip"
try {
    $descriptor=Confirm-LightningReleaseDescriptor "$dest/$descriptorName" $version
    $result.binary_sha256=($descriptor.Portable.Manifest.files|Where-Object path -ceq 'axiom-lightning.exe').sha256
    [IO.Compression.ZipFile]::ExtractToDirectory("$dest/$zipName","$stage/zip")
    $bundle=Confirm-LightningBundle "$stage/zip/Axiom-Lightning" $version
    Confirm-LightningSameBytes $bundle.Bytes $descriptor.Portable.Bytes 'ZIP manifest and portable update'
    $repeat=Get-LightningBundleManifest "$stage/zip/Axiom-Lightning" $version
    Confirm-LightningSameBytes $repeat.Bytes $bundle.Bytes 'Reproducible install manifest'
    $result.files=$bundle.Manifest.files.Count
    Pass "Descriptor binds exact portable and MSI; ZIP and reproducible install manifest match ($($result.files) payload files)"
    if (!$SkipMsiAdmin) {
        & "$PSScriptRoot/installer.ps1" -Destination $dest
        Pass 'MSI administrative extraction matches ZIP, including release-manifest.json'
    }
    foreach ($path in '../escape','/absolute','C:/outside','sdk//file','sdk/CON.txt','sdk/COM0','licenses/sub/notice','sdk/trailing.','sdk/é') {
        Expect-Rejected "Reject unsafe path $path" { Confirm-LightningPath $path }
    }
    $raw=$descriptor.Portable.Bytes
    $duplicateText='{"format":2,'+$script:LightningUtf8.GetString($raw).Substring(1)
    Expect-Rejected 'Reject repeated JSON field even if duplicate has same value' {
        ConvertFrom-LightningInstallManifest ($script:LightningUtf8.GetBytes($duplicateText)) $version
    }
    $manifest=$script:LightningUtf8.GetString($raw)|ConvertFrom-Json -AsHashtable
    $manifest.files[0],$manifest.files[1]=$manifest.files[1],$manifest.files[0]
    Expect-Rejected 'Reject unsorted payload records' {
        ConvertFrom-LightningInstallManifest (Get-LightningJsonBytes $manifest) $version
    }
    $manifest=$script:LightningUtf8.GetString($raw)|ConvertFrom-Json -AsHashtable
    $manifest.files[0].size=33MB
    Expect-Rejected 'Reject oversized file entry' {
        ConvertFrom-LightningInstallManifest (Get-LightningJsonBytes $manifest) $version
    }
    $manifest=$script:LightningUtf8.GetString($raw)|ConvertFrom-Json -AsHashtable
    $manifest.files=@($manifest.files|Where-Object path -cne 'sdk/plugin-template.json')
    Expect-Rejected 'Reject missing mandatory SDK file' {
        ConvertFrom-LightningInstallManifest (Get-LightningJsonBytes $manifest) $version
    }
    $bytes=[IO.File]::ReadAllBytes("$dest/$portableName")
    $damaged=[byte[]]$bytes.Clone()
    $damaged[0]=$damaged[0] -bxor 1
    Write-And-Reject 'Reject wrong magic' 'bad-magic.lpkg' $damaged
    $damaged=[byte[]]$bytes.Clone()
    [Array]::Copy([BitConverter]::GetBytes([uint32](257KB)),0,$damaged,8,4)
    Write-And-Reject 'Reject oversized manifest header' 'bad-length.lpkg' $damaged
    $damaged=[byte[]]$bytes.Clone()
    $damaged[$damaged.Length-1]=$damaged[$damaged.Length-1] -bxor 1
    Write-And-Reject 'Reject altered payload byte' 'bad-payload.lpkg' $damaged
    $damaged=[byte[]]$bytes[0..($bytes.Length-2)]
    Write-And-Reject 'Reject truncated package' 'truncated.lpkg' $damaged
    $damaged=[byte[]]($bytes+[byte]0)
    Write-And-Reject 'Reject trailing package byte' 'extra.lpkg' $damaged
    $hard=Join-Path $stage 'hardlink.txt'
    $sentinel=Join-Path $stage 'sentinel.txt'
    [IO.File]::WriteAllText($sentinel,'isolated')
    $null=New-Item -ItemType HardLink -Path $hard -Target $sentinel
    Expect-Rejected 'Reject link to another file' { Confirm-LightningNoLink (Get-Item -LiteralPath $hard -Force) }
    $copy=(New-Item -ItemType Directory -Path "$stage/artifacts").FullName
    foreach ($name in $portableName,$descriptorName,$msiName,$zipName,$sourceName,'axiom-lightning.exe') {
        Copy-Item -LiteralPath "$dest/$name" -Destination "$copy/$name"
    }
    $changed=[byte[]][IO.File]::ReadAllBytes("$copy/$descriptorName")
    $json=$script:LightningUtf8.GetString($changed)|ConvertFrom-Json -AsHashtable
    $json.artifacts.msi.sha256='0'*64
    [IO.File]::WriteAllBytes("$copy/$descriptorName",(Get-LightningJsonBytes $json))
    Expect-Rejected 'Reject descriptor with a different MSI hash' {
        Confirm-LightningReleaseDescriptor "$copy/$descriptorName" $version
    }
    [IO.File]::WriteAllBytes("$copy/$descriptorName",$changed)
    if ($TestSignatures) {
        $assets=@("$copy/axiom-lightning.exe","$copy/$msiName","$copy/$portableName","$copy/$descriptorName")
        $key=& "$root/sign-release.ps1" -TestOnly -Exe $assets -Version $version
        if ($key -notmatch '\A[0-9A-Fa-f]{128}\z') { throw 'Missing one-use test public key' }
        $previous=$env:LIGHTNING_UPDATE_PUBLIC_KEY
        try {
            $env:LIGHTNING_UPDATE_PUBLIC_KEY=$key
            & "$root/installer/assets.ps1" -Destination $copy
            Pass 'One-use public key verifies all four signatures and release upload set without accessing production key'
            $sigPath="$copy/$descriptorName.sig"
            $sig=[IO.File]::ReadAllBytes($sigPath)
            $damaged=[byte[]]$sig.Clone()
            $damaged[0]=$damaged[0] -bxor 1
            [IO.File]::WriteAllBytes($sigPath,$damaged)
            Expect-Rejected 'Reject altered descriptor signature before preparing assets' {
                & "$root/installer/assets.ps1" -Destination $copy
            }
            [IO.File]::WriteAllBytes($sigPath,$sig)
        } finally { $env:LIGHTNING_UPDATE_PUBLIC_KEY=$previous }
    }
    $result.status='passed'
} catch {
    $result.status='failed';$result.error=$_.Exception.Message
    throw
} finally {
    $result | ConvertTo-Json -Depth 8 | Set-Content -LiteralPath "$stage/result.json" -Encoding utf8NoBOM
    Write-Output "Artifacts: $stage"
}
