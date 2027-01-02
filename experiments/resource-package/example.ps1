#requires -Version 7.2
param([Parameter(Mandatory)][string]$Destination)
$ErrorActionPreference = 'Stop'
if (Test-Path -LiteralPath $Destination) { throw 'Choose a new directory.' }
$root = (New-Item -ItemType Directory -Path $Destination).FullName
$null = New-Item -ItemType Directory -Path "$root/styles", "$root/images"
[IO.File]::WriteAllText("$root/styles/main.css", 'body { color: #123456; }', [Text.UTF8Encoding]::new($false))
[IO.File]::WriteAllBytes("$root/images/icon.png", [Convert]::FromBase64String('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+ip1sAAAAASUVORK5CYII='))
$manifest = [ordered]@{
    format_version = 1
    stylesheet = @{path='styles/main.css'; sha256=(Get-FileHash -LiteralPath "$root/styles/main.css").Hash.ToLowerInvariant()}
    assets = @(@{id='icon'; path='images/icon.png'; sha256=(Get-FileHash -LiteralPath "$root/images/icon.png").Hash.ToLowerInvariant(); media_type='image/png'})
}
[IO.File]::WriteAllText("$root/manifest.json", ($manifest | ConvertTo-Json -Depth 5), [Text.UTF8Encoding]::new($false))
Write-Output $root
