#requires -Version 7.2
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Destination,
    # Official builds derive a unique ProductCode from the UpgradeCode and full
    # release version. QA may pass a disposable code in an isolated fixture.
    [ValidatePattern('^\{[0-9A-F]{8}-[0-9A-F]{4}-[0-9A-F]{4}-[0-9A-F]{4}-[0-9A-F]{12}\}$')]
    [string]$ProductCode,
    # Historical, disposable 0.2.1 QA only; never use for a shipping package.
    [switch]$LegacyFixture
)

$ErrorActionPreference = 'Stop'
if (![IO.Path]::IsPathFullyQualified($Destination)) { throw '-Destination must be an absolute path' }
$destinationPath = (Get-Item -LiteralPath $Destination).FullName
$root = Split-Path -Parent $PSScriptRoot
. "$PSScriptRoot/package-format.ps1"
$cargo = Get-Content -LiteralPath (Join-Path $root 'Cargo.toml') -TotalCount 8
$match = @($cargo | Select-String -Pattern '^version = "([0-9]+\.[0-9]+\.[0-9]+(?:-[0-9A-Za-z.-]+)?)"$')
if ($match.Count -ne 1) { throw 'Cannot read the release version from Cargo.toml' }
$version = $match[0].Matches[0].Groups[1].Value
if ($LegacyFixture -and (!$ProductCode -or $version -ne '0.2.1' -or
    $root -notmatch '[\\/]target[\\/](?:qa-|beta2-)[^\\/]+[\\/]')) {
    throw 'Legacy MSI format is permitted only for the disposable 0.2.1 QA fixture.'
}
# Windows Installer compares only numeric major.minor.build fields. The full
# SemVer (with a pre-release suffix) is kept in filenames, FullVersion and the
# update signature; ProductVersion gets the numeric core (e.g. 0.3.0).
if ($version -notmatch '^(?<core>[0-9]+\.[0-9]+\.[0-9]+)(?:-[0-9A-Za-z.-]+)?$') {
    throw "Unsupported release version: $version"
}
$productVersion = $Matches['core']
$inputZip = Join-Path $destinationPath "Axiom-Lightning-Core-$version-win-x64.zip"
$outputMsi = Join-Path $destinationPath "Axiom-Lightning-Setup-$version-x64.msi"
$descriptor = Join-Path $destinationPath "Axiom-Lightning-Update-$version-x64.manifest.json"
Confirm-LightningNoLink (Get-Item -LiteralPath $inputZip)
foreach ($path in $outputMsi,$descriptor) {
    if ((Test-Path -LiteralPath $path) -or (Test-Path -LiteralPath ($path+'.sig'))) {
        throw "Use a fresh MSI/descriptor destination: $path"
    }
}
$stage = (New-Item -ItemType Directory -Path "$PSScriptRoot/../target/msi-$([Guid]::NewGuid().ToString('N'))").FullName
$msi = Join-Path $stage 'setup.msi'

Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class LightningMsi {
    [DllImport("msi.dll", CharSet=CharSet.Unicode)] public static extern uint MsiOpenDatabase(string path, IntPtr mode, out uint database);
    [DllImport("msi.dll", CharSet=CharSet.Unicode)] public static extern uint MsiDatabaseImport(uint database, string folder, string file);
    [DllImport("msi.dll", CharSet=CharSet.Unicode)] public static extern uint MsiDatabaseOpenView(uint database, string query, out uint view);
    [DllImport("msi.dll")] public static extern uint MsiCreateRecord(uint fields);
    [DllImport("msi.dll", CharSet=CharSet.Unicode)] public static extern uint MsiRecordSetString(uint record, uint field, string value);
    [DllImport("msi.dll", CharSet=CharSet.Unicode)] public static extern uint MsiRecordSetStream(uint record, uint field, string path);
    [DllImport("msi.dll")] public static extern uint MsiViewExecute(uint view, uint record);
    [DllImport("msi.dll", CharSet=CharSet.Unicode)] public static extern uint MsiGetSummaryInformation(uint database, string path, uint count, out uint summary);
    [DllImport("msi.dll", CharSet=CharSet.Unicode)] public static extern uint MsiSummaryInfoSetProperty(uint summary, uint property, uint type, int number, IntPtr time, string value);
    [DllImport("msi.dll")] public static extern uint MsiSummaryInfoPersist(uint summary);
    [DllImport("msi.dll")] public static extern uint MsiDatabaseCommit(uint database);
    [DllImport("msi.dll")] public static extern uint MsiCloseHandle(uint handle);
}
'@

function Confirm-Msi([uint32]$status, [string]$operation) {
    if ($status) { throw "$operation failed (Windows Installer error $status)" }
}

function Add-MsiTable([string]$name, [string]$columns, [string]$types, [string]$keys, [string[]]$rows) {
    $idt = Join-Path $stage "$name.idt"
    $lines = @($columns, $types, "$name|$keys") + $rows
    $codepage = [Text.Encoding]::GetEncoding(1251, [Text.EncoderFallback]::ExceptionFallback, [Text.DecoderFallback]::ExceptionFallback)
    if ($lines -match '[^\x00-\x7F]') { $lines[2] = '1251|' + $lines[2] }
    [IO.File]::WriteAllLines($idt, ($lines | ForEach-Object { $_.Replace('|', "`t").Replace('¦','|') }), $codepage)
    Confirm-Msi ([LightningMsi]::MsiDatabaseImport($database, $stage, "$name.idt")) "Import $name"
}

function New-ComponentGuid([string]$relativeDirectory) {
    # The component identity stays constant across versions for each install directory.
    $identity = 'AxiomLightning.MSI.52C0F4B2.ADCE.43EF.98FE.C90BE69F0194/' + $relativeDirectory.ToLowerInvariant()
    $digest = [Security.Cryptography.SHA256]::HashData([Text.Encoding]::UTF8.GetBytes($identity))
    $digest[7] = ($digest[7] -band 0x0F) -bor 0x80
    $digest[8] = ($digest[8] -band 0x3F) -bor 0x80
    [Guid]::new([byte[]]$digest[0..15]).ToString('B').ToUpperInvariant()
}

[IO.Compression.ZipFile]::ExtractToDirectory($inputZip, (Join-Path $stage 'zip'))
$bundle = Join-Path $stage 'zip/Axiom-Lightning'
$exe = Get-Item -LiteralPath "$bundle/axiom-lightning.exe"
if ($exe.VersionInfo.ProductName -cne 'Axiom Lightning' -or
    $exe.VersionInfo.ProductVersion -notin @($version, "$version.0")) {
    throw "Release executable version does not match Cargo.toml ($version): $($exe.VersionInfo.ProductVersion)"
}
foreach ($required in 'LICENSE', 'README.md', 'THIRD_PARTY.md', 'licenses') {
    if (!(Test-Path -LiteralPath "$bundle/$required")) { throw "Missing release contents: $required" }
}
$rule = Join-Path $bundle 'plugins/lightning-adblock.json'
$adjacentRule = Join-Path $destinationPath 'plugins/lightning-adblock.json'
if (!(Test-Path -LiteralPath $rule -PathType Leaf)) {
    if (!$LegacyFixture) { throw 'Missing official AdBlock payload' }
    $null = New-Item -ItemType Directory -Force -Path "$bundle/plugins"
    Copy-Item -LiteralPath $adjacentRule -Destination $rule
} elseif ((Test-Path -LiteralPath $adjacentRule -PathType Leaf) -and
    (Get-FileHash -LiteralPath $adjacentRule).Hash -ne (Get-FileHash -LiteralPath $rule).Hash) {
    throw 'The standalone and bundled AdBlock manifests differ'
}
if (!$LegacyFixture) {
    $bundleMeta = Confirm-LightningBundle $bundle $version
    $portable = Read-LightningPortablePackage (Join-Path $destinationPath "Axiom-Lightning-Update-$version-x64.lpkg") $version
    Confirm-LightningSameBytes $portable.Bytes $bundleMeta.Bytes 'MSI input ZIP and portable package install manifest'
}

$directories = [Collections.Generic.List[string]]::new()
$components = [Collections.Generic.List[string]]::new()
$featureComponents = [Collections.Generic.List[string]]::new()
$registry = [Collections.Generic.List[string]]::new()
$files = [Collections.Generic.List[string]]::new()
$directoryIds = @{ '' = 'INSTALLDIR' }
$componentIds = @{}
foreach ($row in 'TARGETDIR||SourceDir', 'LocalAppDataFolder|TARGETDIR|LocalAppData',
    'Programs|LocalAppDataFolder|Programs', 'INSTALLDIR|Programs|Axiom Lightning',
    'ProgramMenuFolder|TARGETDIR|ProgramsMenu', 'DesktopFolder|TARGETDIR|Desktop') { $directories.Add($row) }

$payload = @(Get-ChildItem -LiteralPath $bundle -Recurse -File | Sort-Object FullName)
$cabInput = New-Item -ItemType Directory -Path "$stage/cabinput"
$ddf = [Collections.Generic.List[string]]::new()
foreach ($line in '.OPTION EXPLICIT', '.Set CabinetNameTemplate=payload.cab', '.Set DiskDirectoryTemplate=.',
    '.Set Cabinet=ON', '.Set Compress=ON', '.Set CompressionType=LZX', '.Set MaxDiskSize=0') { $ddf.Add($line) }

$exeId = $null
foreach ($file in $payload) {
    $relative = [IO.Path]::GetRelativePath($bundle, $file.FullName)
    if ($relative -match '[^\x20-\x7E]|[|\t]') { throw "Unsupported MSI payload path: $relative" }
    $segments = $relative.Split('\')
    $subdir = ''
    $directoryId = 'INSTALLDIR'
    foreach ($segment in ($segments | Select-Object -SkipLast 1)) {
        $parentId = $directoryId
        $subdir += "/$segment"
        if (!$directoryIds.ContainsKey($subdir)) {
            $newId = 'D' + $directoryIds.Count
            $directoryIds[$subdir] = $newId
            $directories.Add("$newId|$parentId|$segment")
        }
        $directoryId = $directoryIds[$subdir]
    }
    if (!$componentIds.ContainsKey($subdir)) {
        $componentId = 'C' + $componentIds.Count
        $componentIds[$subdir] = $componentId
        $registryId = "R$componentId"
        $componentGuid = New-ComponentGuid $subdir
        $components.Add("$componentId|$componentGuid|$directoryId|260||$registryId")
        $registry.Add("$registryId|1|Software\Axiom Lightning\Installer|$componentGuid|1|$componentId")
        $featureComponents.Add("Core|$componentId")
    }
    $sequence = $files.Count + 1
    $fileId = "F$sequence"
    $fileVersion = ''
    if ($file.FullName -eq $exe.FullName) {
        $exeId = $fileId
        $fileVersion = '{0}.{1}.{2}.{3}' -f $file.VersionInfo.FileMajorPart, $file.VersionInfo.FileMinorPart,
            $file.VersionInfo.FileBuildPart, $file.VersionInfo.FilePrivatePart
    }
    $files.Add("$fileId|$($componentIds[$subdir])|$($file.Name)|$($file.Length)|$fileVersion||0|$sequence")
    $stagedFile = Join-Path $cabInput.FullName $fileId
    Copy-Item -LiteralPath $file.FullName -Destination $stagedFile
    # A ZIP can encode a date at the DOS epoch that MakeCAB cannot convert in every time zone.
    [IO.File]::SetLastWriteTime($stagedFile, [DateTime]::new(2000, 1, 1, 12, 0, 0))
    $ddf.Add("cabinput\$fileId $fileId")
}
if (!$exeId) { throw 'The browser executable is missing from the payload' }
[IO.File]::WriteAllLines((Join-Path $stage 'payload.ddf'), $ddf, [Text.Encoding]::ASCII)
Push-Location -LiteralPath $stage
try {
    $cabinetLog = & "$env:SystemRoot/System32/makecab.exe" /V0 /F payload.ddf
    if ($LASTEXITCODE -or !(Test-Path -LiteralPath './payload.cab')) { throw "makecab failed: $cabinetLog" }
} finally { Pop-Location }

[uint32]$database = 0
Confirm-Msi ([LightningMsi]::MsiOpenDatabase($msi, [IntPtr]3, [ref]$database)) 'Create MSI database'
# This MSI uses a major upgrade: UpgradeCode stays stable across releases and
# each full release version gets its own deterministic ProductCode. A separate
# code per build is required for a major upgrade even when two pre-releases
# share the same numeric ProductVersion.
$upgrade = '{52C0F4B2-ADCE-43EF-98FE-C90BE69F0194}'
function New-ProductCode([string]$upgradeCode, [string]$release) {
    $identity = 'AxiomLightning.MSI.ProductCode/' + $upgradeCode.ToUpperInvariant() + '/' + $release
    $digest = [Security.Cryptography.SHA256]::HashData([Text.Encoding]::UTF8.GetBytes($identity))
    $digest[7] = ($digest[7] -band 0x0F) -bor 0x80
    $digest[8] = ($digest[8] -band 0x3F) -bor 0x80
    [Guid]::new([byte[]]$digest[0..15]).ToString('B').ToUpperInvariant()
}
$product = if ($ProductCode) { $ProductCode } else { New-ProductCode $upgrade $version }
Add-MsiTable Property 'Property|Value' 's72|l0' 'Property' @(
    "ProductCode|$product", "UpgradeCode|$upgrade", "ProductVersion|$productVersion", "FullVersion|$version",
    'ProductLanguage|1049', 'DefaultUIFont|Body',
    'ProductName|Axiom Lightning', 'Manufacturer|Axiom', 'SecureCustomProperties|OLDERFOUND;NEWERFOUND;INSTALLDIR'
)
Add-MsiTable Directory 'Directory|Directory_Parent|DefaultDir' 's72|S72|l255' 'Directory' $directories
Add-MsiTable Component 'Component|ComponentId|Directory_|Attributes|Condition|KeyPath' 's72|S38|s72|i2|S255|S72' 'Component' $components
Add-MsiTable Feature 'Feature|Feature_Parent|Title|Description|Display|Level|Directory_|Attributes' 's38|S38|L64|L255|I2|i2|S72|i2' 'Feature' @(
    'Core||Axiom Lightning|Axiom Lightning browser, optional AdBlock manifest and documentation|1|1|INSTALLDIR|0'
)
Add-MsiTable FeatureComponents 'Feature_|Component_' 's38|s72' 'Feature_|Component_' $featureComponents
Add-MsiTable File 'File|Component_|FileName|FileSize|Version|Language|Attributes|Sequence' 's72|s72|l255|i4|S72|S20|I2|i2' 'File' $files
Add-MsiTable Media 'DiskId|LastSequence|DiskPrompt|Cabinet|VolumeLabel|Source' 'i2|i2|L64|S255|S32|S72' 'DiskId' @("1|$($files.Count)||#payload.cab||")
# Retain the per-user location through major upgrades and maintenance.
# A command-line INSTALLDIR or the explicit UI selection has priority.
$registry.Add("InstallLocation|1|Software\Axiom Lightning\Installer|InstallLocation|[INSTALLDIR]|$($componentIds[''])")
# AppSearch queries Signature even for registry-only locators. Keep the table
# empty so PriorLocation stays a raw registry value, not a file search.
# https://learn.microsoft.com/windows/win32/msi/appsearch-action
Add-MsiTable Signature 'Signature|FileName|MinVersion|MaxVersion|MinSize|MaxSize|MinDate|MaxDate|Languages' 's72|s255|S20|S20|I4|I4|I4|I4|S255' 'Signature' @()
Add-MsiTable RegLocator 'Signature_|Root|Key|Name|Type' 's72|i2|s255|S255|I2' 'Signature_' @(
    'PriorLocation|1|Software\Axiom Lightning\Installer|InstallLocation|18'
)
Add-MsiTable AppSearch 'Property|Signature_' 's72|s72' 'Property|Signature_' @('PRIORFOLDER|PriorLocation')
Add-MsiTable CustomAction 'Action|Type|Source|Target' 's72|i2|S72|S0' 'Action' @(
    'UsePriorFolder|51|INSTALLDIR|[PRIORFOLDER]',
    'RecordFolder|51|ARPINSTALLLOCATION|[INSTALLDIR]'
)
Add-MsiTable Registry 'Registry|Root|Key|Name|Value|Component_' 's72|i2|l255|L255|L0|s72' 'Registry' $registry
Add-MsiTable Shortcut 'Shortcut|Directory_|Name|Component_|Target|Arguments|Description|Hotkey|Icon_|IconIndex|ShowCmd|WkDir' 's72|s72|l128|s72|s72|S255|L255|I2|S72|I2|I2|S72' 'Shortcut' @(
    "StartMenu|ProgramMenuFolder|Axiom Lightning|$($componentIds[''])|[#$exeId]||Open Axiom Lightning||||1|INSTALLDIR",
    "Desktop|DesktopFolder|Axiom Lightning|$($componentIds[''])|[#$exeId]||Open Axiom Lightning||||1|INSTALLDIR"
)
# Windows Installer cannot order pre-release labels, so builds sharing a numeric
# ProductVersion (0.3.0-beta.2 -> 0.3.0 or 0.2.2 -> 0.2.2-beta.1) are treated as
# the same version: the older/equal related product is replaced, while a strictly
# greater ProductVersion is still rejected by LaunchCondition below.
Add-MsiTable Upgrade 'UpgradeCode|VersionMin|VersionMax|Language|Attributes|Remove|ActionProperty' 's38|S20|S20|S255|i4|S255|s72' 'UpgradeCode|VersionMin|VersionMax|Language|Attributes' @(
    "$upgrade||$productVersion||512||OLDERFOUND", "$upgrade|$productVersion|||2||NEWERFOUND"
)
Add-MsiTable LaunchCondition 'Condition|Description' 's255|l255' 'Condition' @(
    'VersionNT64 AND NOT ALLUSERS|Axiom Lightning requires 64-bit Windows and installs per user.',
    'Installed OR NOT NEWERFOUND|A newer version of Axiom Lightning is already installed.'
)
$executeColumns = 'Action|Condition|Sequence'
$executeTypes = 's72|S255|I2'
. "$PSScriptRoot/ui.ps1"
Add-MsiTable InstallExecuteSequence $executeColumns $executeTypes 'Action' @(
    'FindRelatedProducts||25', 'AppSearch||50', 'LaunchConditions||100', 'ValidateProductID||700',
    'UsePriorFolder|NOT INSTALLDIR AND PRIORFOLDER|750', 'RecordFolder||1050',
    'CostInitialize||800', 'FileCost||900', 'CostFinalize||1000',
    'InstallValidate||1400', 'InstallInitialize||1500', 'RemoveExistingProducts||1501',
    'ProcessComponents||1600', 'UnpublishFeatures||1800', 'RemoveRegistryValues||2600',
    'RemoveShortcuts||3200', 'RemoveFiles||3500', 'InstallFiles||4000', 'CreateShortcuts||4500',
    'WriteRegistryValues||5000', 'RegisterUser||6000', 'RegisterProduct||6100',
    'PublishFeatures||6300', 'PublishProduct||6400', 'InstallFinalize||6600'
)
Add-MsiTable AdminExecuteSequence $executeColumns $executeTypes 'Action' @(
    'CostInitialize||800', 'FileCost||900', 'CostFinalize||1000', 'InstallValidate||1400',
    'InstallInitialize||1500', 'InstallAdminPackage||3900', 'InstallFiles||4000', 'InstallFinalize||6600'
)

$record = [LightningMsi]::MsiCreateRecord(2)
[uint32]$view = 0
[uint32]$summary = 0
try {
    Confirm-Msi ([LightningMsi]::MsiRecordSetString($record, 1, 'payload.cab')) 'Set cabinet stream name'
    Confirm-Msi ([LightningMsi]::MsiRecordSetStream($record, 2, (Join-Path $stage 'payload.cab'))) 'Attach cabinet'
    $insertCabinet = 'INSERT INTO `_Streams` (`Name`,`Data`) VALUES (?,?)'
    Confirm-Msi ([LightningMsi]::MsiDatabaseOpenView($database, $insertCabinet, [ref]$view)) 'Open cabinet stream table'
    Confirm-Msi ([LightningMsi]::MsiViewExecute($view, $record)) 'Embed cabinet'
    Confirm-Msi ([LightningMsi]::MsiGetSummaryInformation($database, $null, 8, [ref]$summary)) 'Open package metadata'
    foreach ($entry in @{1 = 1251; 14 = 500; 15 = 10}.GetEnumerator()) {
        $type = if ($entry.Key -eq 1) { 2 } else { 3 }
        Confirm-Msi ([LightningMsi]::MsiSummaryInfoSetProperty($summary, $entry.Key, $type, $entry.Value, [IntPtr]::Zero, $null)) 'Set numeric package metadata'
    }
    $packageGuid = [Guid]::NewGuid().ToString('B').ToUpperInvariant()
    foreach ($entry in @{2 = 'Installation Database'; 3 = 'Axiom Lightning'; 4 = 'Axiom'; 7 = 'x64;1049'; 9 = $packageGuid}.GetEnumerator()) {
        Confirm-Msi ([LightningMsi]::MsiSummaryInfoSetProperty($summary, $entry.Key, 30, 0, [IntPtr]::Zero, $entry.Value)) 'Set package metadata'
    }
    Confirm-Msi ([LightningMsi]::MsiSummaryInfoPersist($summary)) 'Save package metadata'
    Confirm-Msi ([LightningMsi]::MsiDatabaseCommit($database)) 'Commit MSI database'
} finally {
    foreach ($handle in $summary, $view, $record, $database) {
        if ($handle) { [void][LightningMsi]::MsiCloseHandle($handle) }
    }
}
Copy-Item -LiteralPath $msi -Destination $outputMsi
Write-Output $outputMsi
if (!$LegacyFixture) {
    $descriptor = New-LightningReleaseDescriptor $destinationPath $version
    $null = Confirm-LightningReleaseDescriptor $descriptor $version
    $sums = Join-Path $destinationPath 'SHA256SUMS.txt'
    if (Test-Path -LiteralPath $sums) { Confirm-LightningNoLink (Get-Item -LiteralPath $sums -Force) }
    foreach ($asset in $outputMsi,$descriptor) {
        (Get-FileHash -LiteralPath $asset).Hash.ToLowerInvariant()+'  '+(Split-Path -Leaf $asset) |
            Add-Content -LiteralPath $sums -Encoding utf8NoBOM
    }
    Write-Output $descriptor
}
