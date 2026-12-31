#requires -Version 7.2
<#
Run in PowerShell on Windows. Keep the publisher file outside source and release
directories. Only the public X || Y hex string belongs in the build environment.

  $env:LIGHTNING_UPDATE_PUBLIC_KEY = ./sign-release.ps1 -Initialize   # once
  $env:LIGHTNING_UPDATE_PUBLIC_KEY = ./sign-release.ps1 -PublicKey    # subsequent builds
  cargo build --release --locked

Sign the versioned EXE, MSI, full portable update and release descriptor.
-Exe also accepts an array (alias -Msi or -Asset). Legacy single-file signing
continues to work. For a disposable fixture, -TestOnly -Exe @($exe,$msi,$lpkg,$descriptor)
signs the entire set with one in-memory, one-use key and returns only its
public key. The private key is discarded on exit.
#>
using namespace System.Security.Cryptography

[CmdletBinding(DefaultParameterSetName = 'Sign')]
param(
    [Parameter(Mandatory, ParameterSetName = 'Initialize')] [switch]$Initialize,
    [Parameter(Mandatory, ParameterSetName = 'PublicKey')] [switch]$PublicKey,
    [Parameter(Mandatory, ParameterSetName = 'Test')] [switch]$TestOnly,
    [Parameter(ParameterSetName = 'Sign')]
    [Parameter(ParameterSetName = 'Initialize')]
    [Parameter(ParameterSetName = 'PublicKey')]
    [string]$KeyPath = (Join-Path $env:LOCALAPPDATA 'AxiomLightning/Publisher/update-p256.dpapi'),
    [Parameter(Mandatory, ParameterSetName = 'Sign')]
    [Parameter(Mandatory, ParameterSetName = 'Test')]
    [Alias('Msi','Asset')][string[]]$Exe,
    [Parameter(Mandatory, ParameterSetName = 'Sign')]
    [Parameter(Mandatory, ParameterSetName = 'Test')]
    # Full SemVer, including the optional prerelease label.
    [ValidatePattern('\A(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)(?:-(?:0|[1-9][0-9]*|[0-9]*[A-Za-z-][0-9A-Za-z-]*)(?:\.(?:0|[1-9][0-9]*|[0-9]*[A-Za-z-][0-9A-Za-z-]*))*)?\z')]
    [string]$Version
)
$ErrorActionPreference = 'Stop'
if (!$IsWindows) { throw 'Windows is required.' }
. "$PSScriptRoot/installer/package-format.ps1"
$productVersion = ($Version -split '-', 2)[0]

function Confirm-LightningExeForSigning($Artifact,[byte[]]$Bytes) {
    $info=$Artifact.VersionInfo
    if ($Artifact.Name -cne 'axiom-lightning.exe' -or $info.ProductName -cne 'Axiom Lightning' -or
        $info.ProductVersion -notin @($Version, "$Version.0") -or $Bytes.Length -lt 64) {
        throw 'Product or version mismatch.'
    }
    $pe = [BitConverter]::ToUInt32($Bytes, 0x3c)
    if ($pe -gt $Bytes.Length-26 -or [BitConverter]::ToUInt16($Bytes, 0) -ne 0x5a4d -or
        [BitConverter]::ToUInt32($Bytes, [int]$pe) -ne 0x4550 -or
        [BitConverter]::ToUInt16($Bytes, [int]$pe + 4) -ne 0x8664 -or
        [BitConverter]::ToUInt16($Bytes, [int]$pe + 24) -ne 0x20b) {
        throw 'Expected a Windows x64 executable.'
    }
}
function Confirm-LightningMsiForSigning($Artifact) {
    $engine = New-Object -ComObject WindowsInstaller.Installer
    $db = $engine.OpenDatabase($Artifact.FullName,0)
    $summary = $db.SummaryInformation(0)
    $view=$null
    try {
        $view = $db.OpenView('SELECT * FROM Property')
        $null = $view.Execute()
        $props = @{}
        while ($row = $view.Fetch()) { $props[$row.StringData(1)] = $row.StringData(2) }
        $null = $view.Close()
        if ($props.ProductName -cne 'Axiom Lightning' -or $props.ProductVersion -cne $productVersion -or
            $props.FullVersion -cne $Version -or
            $props.UpgradeCode -ne '{52C0F4B2-ADCE-43EF-98FE-C90BE69F0194}' -or
            $summary.Property(7) -notlike 'x64;*') {
            throw 'Unexpected MSI product, platform, channel or version.'
        }
    } finally {
        foreach ($obj in $view,$summary,$db,$engine) {
            if ($obj) { $null=[Runtime.InteropServices.Marshal]::FinalReleaseComObject($obj) }
        }
    }
}
function Confirm-LightningPortableExe($Package,$Directory) {
    $standalone=Get-Item -LiteralPath (Join-Path $Directory 'axiom-lightning.exe') -Force
    Confirm-LightningNoLink $standalone
    Confirm-LightningSize ([long]$standalone.Length) $script:LightningFileLimit 'standalone EXE'
    $bytes=[IO.File]::ReadAllBytes($standalone.FullName)
    Confirm-LightningExeForSigning $standalone $bytes
    $entry=@($Package.Manifest.files|Where-Object path -ceq 'axiom-lightning.exe')
    if ($entry.Count -ne 1 -or $entry[0].size -ne $bytes.Length -or
        $entry[0].sha256 -cne (Get-LightningBytesHash $bytes)) {
        throw 'Standalone executable differs from portable package'
    }
}
function Get-LightningSigningInput([string]$Path) {
    $artifact=Get-Item -LiteralPath $Path -Force
    Confirm-LightningNoLink $artifact
    switch -CaseSensitive ($artifact.Name) {
        'axiom-lightning.exe' {$domain='update-v1';$limit=$script:LightningFileLimit;break}
        "Axiom-Lightning-Setup-$Version-x64.msi" {$domain='msi-v1';$limit=$script:LightningFileLimit;break}
        "Axiom-Lightning-Update-$Version-x64.lpkg" {$domain='lpkg-v2';$limit=$script:LightningBundleLimit;break}
        "Axiom-Lightning-Update-$Version-x64.manifest.json" {$domain='manifest-v2';$limit=$script:LightningManifestLimit;break}
        default {throw 'Unexpected asset name.'}
    }
    Confirm-LightningSize ([long]$artifact.Length) $limit $artifact.Name
    $outputPath=$artifact.FullName+'.sig'
    if (Test-Path -LiteralPath $outputPath) { throw "Signature already exists: $outputPath" }
    # Hold a read-only handle so the bytes cannot be replaced between metadata
    # checks and hashing. The signature is over the raw artifact bytes.
    $inputFile=[IO.File]::Open($artifact.FullName,[IO.FileMode]::Open,[IO.FileAccess]::Read,[IO.FileShare]::Read)
    try {
        $bytes=Read-LightningExact $inputFile ([int]$inputFile.Length)
        switch ($domain) {
            'update-v1' { Confirm-LightningExeForSigning $artifact $bytes }
            'msi-v1' { Confirm-LightningMsiForSigning $artifact }
            'lpkg-v2' {
                $package=Read-LightningPortablePackage $artifact.FullName $Version
                Confirm-LightningPortableExe $package $artifact.DirectoryName
            }
            'manifest-v2' {
                $descriptor=Confirm-LightningReleaseDescriptor $artifact.FullName $Version
                Confirm-LightningPortableExe $descriptor.Portable $artifact.DirectoryName
                Confirm-LightningMsiForSigning (Get-Item -LiteralPath (Join-Path $artifact.DirectoryName $descriptor.Descriptor.artifacts.msi.name))
            }
        }
        $hash=[IncrementalHash]::CreateHash([HashAlgorithmName]::SHA256)
        try {
            $prefix='Axiom Lightning/windows-x64/'+$domain+[char]0+$Version+[char]0
            $hash.AppendData([Text.Encoding]::ASCII.GetBytes($prefix))
            $hash.AppendData($bytes)
            $digest=$hash.GetHashAndReset()
        } finally { $hash.Dispose() }
        return @{Output=$outputPath;Digest=$digest}
    } finally { $inputFile.Dispose() }
}

$inputs=[Collections.Generic.List[object]]::new()
if (!$Initialize -and !$PublicKey) {
    $seen=[Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
    foreach ($path in $Exe) {
        $input=Get-LightningSigningInput $path
        if (!$seen.Add($input.Output)) { throw 'Duplicate signing asset' }
        $inputs.Add($input)
    }
    if (!$inputs.Count) { throw 'No signing assets' }
}
if (!$TestOnly) {
    $KeyPath = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($KeyPath)
    $root = if (Test-Path -LiteralPath "$PSScriptRoot/../Cargo.toml") {
        Split-Path -Parent $PSScriptRoot
    } else { $PSScriptRoot }
    if ($KeyPath.StartsWith("$root\", [StringComparison]::OrdinalIgnoreCase)) {
        throw 'Select a key path outside the source tree.'
    }
}
$key = [ECDsa]::Create([ECCurve+NamedCurves]::nistP256)
try {
    $scope = [DataProtectionScope]::CurrentUser
    if ($Initialize) {
        $secret = $key.ExportPkcs8PrivateKey()
        try { $protected = [ProtectedData]::Protect($secret, $null, $scope) }
        finally { [Array]::Clear($secret, 0, $secret.Length) }
        $null = [IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($KeyPath))
        $file = [IO.File]::Open($KeyPath, [IO.FileMode]::CreateNew, [IO.FileAccess]::Write, [IO.FileShare]::None)
        try { $file.Write($protected, 0, $protected.Length) }
        finally { $file.Dispose() }
    } elseif (!$TestOnly) {
        $secret = [ProtectedData]::Unprotect([IO.File]::ReadAllBytes($KeyPath), $null, $scope)
        try {
            $read = 0
            $key.ImportPkcs8PrivateKey($secret, [ref]$read)
            if ($read -ne $secret.Length) { throw 'Invalid publisher file.' }
        } finally { [Array]::Clear($secret, 0, $secret.Length) }
    }
    $public = $key.ExportParameters($false)
    if ($public.Curve.Oid.Value -ne [ECCurve+NamedCurves]::nistP256.Oid.Value) {
        throw 'A P-256 key is required.'
    }
    $hex = [Convert]::ToHexString([byte[]]($public.Q.X + $public.Q.Y))
    if ($Initialize -or $PublicKey) { return $hex }
    if (!$TestOnly -and $env:LIGHTNING_UPDATE_PUBLIC_KEY -ne $hex) {
        throw 'Set LIGHTNING_UPDATE_PUBLIC_KEY from -PublicKey before building and signing.'
    }
    $format=[DSASignatureFormat]::IeeeP1363FixedFieldConcatenation
    foreach ($input in $inputs) {
        $signature=$key.SignHash($input.Digest,$format)
        if ($signature.Length -ne 64 -or !$key.VerifyHash($input.Digest,$signature,$format)) {
            throw 'Signature self-check failed.'
        }
        $outputFile=[IO.File]::Open($input.Output,[IO.FileMode]::CreateNew,[IO.FileAccess]::Write,[IO.FileShare]::None)
        try { $outputFile.Write($signature,0,$signature.Length) } finally { $outputFile.Dispose() }
        if (!$TestOnly) { Write-Output $input.Output }
    }
    if ($TestOnly) { return $hex }
} finally { $key.Dispose() }
