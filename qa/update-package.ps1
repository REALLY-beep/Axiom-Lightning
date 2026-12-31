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
    # Version-independent optional data acceptance; historical v2 tests still
    # accept their precise inventory without introducing new mandatory paths.
    $payloadRoot="$stage/zip/Axiom-Lightning"
    $binaryText=[Text.Encoding]::ASCII.GetString([IO.File]::ReadAllBytes("$payloadRoot/axiom-lightning.exe"))
    if ($version -eq '0.3.0-beta.5' -or $binaryText.Contains('easylist-lightning.txt') -or (Test-Path -LiteralPath "$payloadRoot/resources/adblock")) {
        . "$root/installer/adblock-resources.ps1"
        [IO.Compression.ZipFile]::ExtractToDirectory("$dest/$sourceName","$stage/source")
        $sourceRoot="$stage/source/lightning"
        $records=@(Get-LightningAdBlockResources $sourceRoot $binaryText)
        $dataEntries=@($bundle.Manifest.files | Where-Object { $_.path.StartsWith('resources/adblock/',[StringComparison]::Ordinal) })
        if ($dataEntries.Count -ne $records.Count) { throw 'Unexpected data payload inventory' }
        foreach ($record in $records) {
            $entry=@($dataEntries|Where-Object path -ceq $record.RelativePath)
            if ($entry.Count -ne 1 -or $entry[0].size -ne $record.Size -or $entry[0].sha256 -cne $record.Sha256) {
                throw "Data differs across source, ZIP and update manifest: $($record.RelativePath)"
            }
        }
        Pass 'Exact five data resources and compiler provenance match compiled hashes and full update, source/ZIP'
        foreach ($name in 'NOTICE.md','CC-BY-SA-3.0.html','sources.json') {
            if ((Get-FileHash -LiteralPath "$payloadRoot/resources/adblock/$name").Hash -cne
                (Get-FileHash -LiteralPath "$payloadRoot/licenses/EasyList-EasyPrivacy-$name").Hash) {
                throw "Data legal notice mismatch: $name"
            }
        }
        $full=Get-Content -LiteralPath "$payloadRoot/licenses/DEPENDENCIES.txt"
        $core=Get-Content -LiteralPath "$payloadRoot/licenses/CORE-DEPENDENCIES.txt"
        $mpl=Get-Content -LiteralPath "$payloadRoot/licenses/MPL-SOURCES.txt" -Raw
        if ('adblock v0.14.0|MPL-2.0' -cnotin $full -or ($core -match '^adblock v') -or
            !$mpl.Contains('https://crates.io/api/v1/crates/adblock/0.14.0/download') -or
            !(Test-Path -LiteralPath "$payloadRoot/licenses/adblock-0.14.0-LICENSE")) { throw 'Engine license or corresponding source record missing' }
        Pass 'Full engine dependency/license/source inventory, separate minimal core graph and exact data legal notices'
        $changedList=Join-Path $sourceRoot 'resources/adblock/easylist-lightning.txt'
        $originalList=[IO.File]::ReadAllBytes($changedList)
        $mutated=[byte[]]$originalList.Clone()
        $mutated[0]=$mutated[0] -bxor 1
        [IO.File]::WriteAllBytes($changedList,$mutated)
        try {
            Expect-Rejected 'Reject locally altered data list against provenance' { Get-LightningAdBlockResources $sourceRoot $binaryText }
            # Even if provenance is rewritten to describe these bytes, the
            # digest compiled into the accepted EXE must still reject them.
            $sourceManifest=Join-Path $sourceRoot 'resources/adblock/sources.json'
            $originalMeta=[IO.File]::ReadAllBytes($sourceManifest)
            $rewritten=Get-Content -LiteralPath $sourceManifest -Raw|ConvertFrom-Json
            $rewritten.sources[0].sha256=(Get-FileHash -LiteralPath $changedList).Hash.ToLowerInvariant()
            [IO.File]::WriteAllText($sourceManifest,($rewritten|ConvertTo-Json -Depth 16),[Text.UTF8Encoding]::new($false))
            try {
                Expect-Rejected 'Reject rewritten provenance against EXE compiled data hashes' { Get-LightningAdBlockResources $sourceRoot $binaryText }
            } finally { [IO.File]::WriteAllBytes($sourceManifest,$originalMeta) }
        } finally { [IO.File]::WriteAllBytes($changedList,$originalList) }
        $extra=Join-Path $sourceRoot 'resources/adblock/unexpected.txt'
        [IO.File]::WriteAllText($extra,'not in payload inventory')
        try {
            Expect-Rejected 'Reject unrelated extra file in AdBlock resource directory' { Get-LightningAdBlockResources $sourceRoot $binaryText }
        } finally { Remove-Item -LiteralPath $extra }
    }
    . "$root/installer/adblock-dnr-resources.ps1"
    if ($version -eq '0.3.0-beta.5' -or (Test-LightningDnrResourceRequirement $payloadRoot $binaryText)) {
        # Source archive was extracted by the base optional AdBlock check.
        if (!(Test-Path -LiteralPath $sourceRoot -PathType Container)) { throw 'DNR requires complete base AdBlock resources' }
        $dnr=@(Get-LightningDnrResources $sourceRoot $binaryText)
        $dnrEntries=@($bundle.Manifest.files|Where-Object { $_.path.StartsWith('resources/adblock-dnr/',[StringComparison]::Ordinal) })
        if ($dnrEntries.Count -ne $dnr.Count) { throw 'Unexpected DNR signed payload inventory' }
        foreach ($record in $dnr) {
            $entry=@($dnrEntries|Where-Object path -ceq $record.RelativePath)
            if ($entry.Count -ne 1 -or $record.Size -ne $entry[0].size -or $record.Sha256 -cne $entry[0].sha256) {
                throw "DNR data differs across source, ZIP and full update: $($record.RelativePath)"
            }
        }
        Pass 'Exact seven DNR resources: inert manifest/control, static rules, compiled hashes, source/compiler provenance and update inventory'
        foreach ($name in 'NOTICE.md','CC-BY-SA-3.0.html','metadata.json') {
            if ((Get-FileHash -LiteralPath "$payloadRoot/resources/adblock-dnr/$name").Hash -cne
                (Get-FileHash -LiteralPath "$payloadRoot/licenses/DNR-EasyList-EasyPrivacy-$name").Hash) { throw 'DNR legal notice mismatch' }
        }
        Pass 'DNR derivative license, attribution and provenance duplicated byte-exact in distributed Notices'

        $dnrRoot=Join-Path $sourceRoot 'resources/adblock-dnr'
        # Alter only a disposable, extracted source archive; never mutate the
        # tracked data or registered extension/profile.
        $manifestPath=Join-Path $dnrRoot 'extension/manifest.json'
        $manifestBytes=[IO.File]::ReadAllBytes($manifestPath)
        $bad=Get-Content -LiteralPath $manifestPath -Raw|ConvertFrom-Json
        $bad|Add-Member -NotePropertyName background -NotePropertyValue ([pscustomobject]@{service_worker='unexpected.js'})
        [IO.File]::WriteAllText($manifestPath,($bad|ConvertTo-Json -Depth 12))
        try {
            Expect-Rejected 'Reject executable background key in DNR manifest' { Get-LightningDnrResources $sourceRoot $binaryText }
        } finally { [IO.File]::WriteAllBytes($manifestPath,$manifestBytes) }

        $controlPath=Join-Path $dnrRoot 'extension/control.html'
        $controlBytes=[IO.File]::ReadAllBytes($controlPath)
        [IO.File]::WriteAllText($controlPath,'<!doctype html><script></script>')
        try {
            Expect-Rejected 'Reject active content in DNR control document' { Get-LightningDnrResources $sourceRoot $binaryText }
        } finally { [IO.File]::WriteAllBytes($controlPath,$controlBytes) }

        $blocksPath=Join-Path $dnrRoot 'extension/rules/blocks.json'
        $blocksBytes=[IO.File]::ReadAllBytes($blocksPath)
        $damaged=[byte[]]$blocksBytes.Clone()
        $damaged[$damaged.Length-1]=$damaged[$damaged.Length-1] -bxor 1
        [IO.File]::WriteAllBytes($blocksPath,$damaged)
        try {
            Expect-Rejected 'Reject altered DNR rules against extension provenance' { Get-LightningDnrResources $sourceRoot $binaryText }
        } finally { [IO.File]::WriteAllBytes($blocksPath,$blocksBytes) }

        $sample=@(Get-Content -LiteralPath $blocksPath -Raw|ConvertFrom-Json)[0]
        $sample.action.type='redirect'
        Expect-Rejected 'Reject non-block/allow action in DNR data semantics' {
            Confirm-LightningDnrRules @($sample) 'blocks' ([Collections.Generic.HashSet[int]]::new())
        }
        $sample.action.type='block'
        $sample.condition.resourceTypes=@('media')
        Expect-Rejected 'Reject media resource type in DNR data semantics' {
            Confirm-LightningDnrRules @($sample) 'blocks' ([Collections.Generic.HashSet[int]]::new())
        }

        $metadataPath=Join-Path $dnrRoot 'metadata.json'
        $metadataBytes=[IO.File]::ReadAllBytes($metadataPath)
        $meta=Get-Content -LiteralPath $metadataPath -Raw|ConvertFrom-Json
        $meta.attribution=[string]$meta.attribution+' (modified in disposable fixture)'
        [IO.File]::WriteAllText($metadataPath,($meta|ConvertTo-Json -Depth 24))
        try {
            Expect-Rejected 'Reject rewritten optional DNR metadata against embedded executable digest' { Get-LightningDnrResources $sourceRoot $binaryText }
        } finally { [IO.File]::WriteAllBytes($metadataPath,$metadataBytes) }

        $extraDnr=Join-Path $dnrRoot 'extension/unexpected.js'
        [IO.File]::WriteAllText($extraDnr,'// unexpected fixture file')
        try {
            Expect-Rejected 'Reject arbitrary extra DNR extension file' { Get-LightningDnrResources $sourceRoot $binaryText }
        } finally { Remove-Item -LiteralPath $extraDnr }
    }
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
    $damaged=[byte[]]::new($bytes.Length-1)
    [Array]::Copy($bytes,$damaged,$damaged.Length)
    Write-And-Reject 'Reject truncated package' 'truncated.lpkg' $damaged
    $damaged=[byte[]]::new($bytes.Length+1)
    [Array]::Copy($bytes,$damaged,$bytes.Length)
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
