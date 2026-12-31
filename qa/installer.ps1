#requires -Version 7.2
# Windows Installer administrative image only. No registration or shortcuts.
param([Parameter(Mandatory)][string]$Destination)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$dest = (Get-Item -LiteralPath $Destination).FullName
$version = @(Get-Content -LiteralPath "$root/Cargo.toml" -TotalCount 8 |
    Select-String -Pattern '^version = "([0-9]+\.[0-9]+\.[0-9]+(?:-[0-9A-Za-z.-]+)?)"$')[0].Matches[0].Groups[1].Value
if (!$version) { throw 'Cannot read the release version from Cargo.toml' }
$msi = (Get-Item -LiteralPath "$dest/Axiom-Lightning-Setup-$version-x64.msi").FullName
$zip = (Get-Item -LiteralPath "$dest/Axiom-Lightning-Core-$version-win-x64.zip").FullName
# Administrative extraction bypasses AppSearch. Exercise it on the unmodified
# package without registering the product or executing an install transaction.
$engine = New-Object -ComObject WindowsInstaller.Installer
$engine.UILevel = 2
$session = $engine.OpenPackage($msi, 1)
$status = $session.DoAction('AppSearch')
if ($status -ne 1) { throw "AppSearch failed ($status). Check Signature and RegLocator before shipping." }
Write-Output 'PASS Windows Installer AppSearch before folder selection'
$stage = (New-Item -ItemType Directory -Path "$root/target/test-msi-$([guid]::NewGuid().ToString('N'))").FullName
$admin = Join-Path $stage 'image'
$arguments = '/a "{0}" /qn /norestart TARGETDIR="{1}" /L*v "{2}"' -f $msi,$admin,"$stage/test.log"
$process = Start-Process -FilePath "$env:SystemRoot/System32/msiexec.exe" -ArgumentList $arguments -WindowStyle Hidden -Wait -PassThru
if ($process.ExitCode) { throw "Administrative image failed ($($process.ExitCode)). See $stage/test.log" }
$apps = @(Get-ChildItem -LiteralPath $admin -Recurse -File -Filter axiom-lightning.exe)
if ($apps.Count -ne 1) { throw 'Missing or duplicate installed EXE' }
$bundle = $apps[0].Directory.FullName
$archive = [IO.Compression.ZipFile]::OpenRead($zip)
$checked = 0
try {
    foreach ($file in $archive.Entries) {
        if (!$file.Name) { continue }
        if (!$file.FullName.StartsWith('Axiom-Lightning/')) { throw 'Unexpected archive layout' }
        $path = [IO.Path]::GetFullPath($file.FullName.Substring('Axiom-Lightning/'.Length),$bundle)
        if (!$path.StartsWith($bundle+'\',[StringComparison]::OrdinalIgnoreCase)) { throw 'Unexpected archive entry' }
        $stream = $file.Open()
        try {
            if ((Get-FileHash -InputStream $stream).Hash -ne (Get-FileHash -LiteralPath $path).Hash) {
                throw "Installer mismatch at $path"
            }
        } finally { $stream.Dispose() }
        $checked++
    }
} finally { $archive.Dispose() }
if ($checked -ne @(Get-ChildItem -LiteralPath $bundle -Recurse -File).Count) { throw 'Unexpected extra files' }
Write-Output "PASS MSI administrative extraction. Verified $checked files against the portable ZIP."
