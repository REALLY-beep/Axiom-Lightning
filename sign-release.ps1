#requires -Version 7.2
<#
Run in PowerShell on Windows. Keep the publisher file outside source and release
directories. Only the public X || Y hex string belongs in the build environment.

  $env:LIGHTNING_UPDATE_PUBLIC_KEY = ./sign-release.ps1 -Initialize   # once
  $env:LIGHTNING_UPDATE_PUBLIC_KEY = ./sign-release.ps1 -PublicKey    # subsequent builds
  cargo build --release --locked
  ./sign-release.ps1 -Exe ./target/release/axiom-lightning.exe -Version 0.1.2

For local tests, use a disposable copy of the EXE. This returns a one-time public
key and writes only the adjacent .sig. The private key is discarded on exit.

  ./sign-release.ps1 -TestOnly -Exe ./target/test/axiom-lightning.exe -Version 0.1.2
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
    [Alias('Msi')][string]$Exe,
    [Parameter(Mandatory, ParameterSetName = 'Sign')]
    [Parameter(Mandatory, ParameterSetName = 'Test')]
    # Full SemVer release version (for example 0.3.0-beta.1). MSI ProductVersion
    # uses the numeric core while the signature covers this full string.
    [ValidatePattern('\A(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)(?:-(?:0|[1-9][0-9]*|[0-9]*[A-Za-z-][0-9A-Za-z-]*)(?:\.(?:0|[1-9][0-9]*|[0-9]*[A-Za-z-][0-9A-Za-z-]*))*)?\z')]
    [string]$Version
)
$ErrorActionPreference = 'Stop'
$productVersion = ($Version -split '-', 2)[0]
if (!$IsWindows) { throw 'Windows is required.' }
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

    $artifact = Get-Item -LiteralPath $Exe
    $isSetup = $artifact.Name -ceq "Axiom-Lightning-Setup-$Version-x64.msi"
    if (!$isSetup -and $artifact.Name -cne 'axiom-lightning.exe') { throw 'Unexpected asset name.' }
    if ($artifact.LinkType -or $artifact.Length -gt 32MB) { throw 'Unexpected asset type or size.' }
    $inputFile = [IO.File]::OpenRead($artifact.FullName)
    try {
        $bytes = [IO.File]::ReadAllBytes($artifact.FullName)
        if ($isSetup) {
            $engine = New-Object -ComObject WindowsInstaller.Installer
            $db = $engine.OpenDatabase($artifact.FullName,0)
            $summary = $db.SummaryInformation(0)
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
            $domain = 'msi-v1'
        } else {
            $domain = 'update-v1'
            $info = $artifact.VersionInfo
            if ($info.ProductName -cne 'Axiom Lightning' -or $info.ProductVersion -notin @($Version, "$Version.0")) {
                throw 'Product or version mismatch.'
            }
            $pe = [BitConverter]::ToUInt32($bytes, 0x3c)
            if ([BitConverter]::ToUInt16($bytes, 0) -ne 0x5a4d -or
                [BitConverter]::ToUInt32($bytes, $pe) -ne 0x4550 -or
                [BitConverter]::ToUInt16($bytes, $pe + 4) -ne 0x8664 -or
                [BitConverter]::ToUInt16($bytes, $pe + 24) -ne 0x20b) {
                throw 'Expected a Windows x64 executable.'
            }
        }
        # Keep this domain and field order in sync with src/updates/signature.rs.
        $hash = [IncrementalHash]::CreateHash([HashAlgorithmName]::SHA256)
        try {
            $hash.AppendData([Text.Encoding]::ASCII.GetBytes("Axiom Lightning/windows-x64/$domain`0$Version`0"))
            $hash.AppendData($bytes)
            $digest = $hash.GetHashAndReset()
        } finally { $hash.Dispose() }
        $format = [DSASignatureFormat]::IeeeP1363FixedFieldConcatenation
        $signature = $key.SignHash($digest, $format)
        if ($signature.Length -ne 64 -or !$key.VerifyHash($digest, $signature, $format)) {
            throw 'Signature self-check failed.'
        }
        $outputPath = $artifact.FullName + '.sig'
        $outputFile = [IO.File]::Open($outputPath, [IO.FileMode]::CreateNew, [IO.FileAccess]::Write, [IO.FileShare]::None)
        try { $outputFile.Write($signature, 0, $signature.Length) }
        finally { $outputFile.Dispose() }
        if ($TestOnly) { return $hex }
        return $outputPath
    } finally { $inputFile.Dispose() }
} finally { $key.Dispose() }
