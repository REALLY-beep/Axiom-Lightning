# Exact, data-only AdBlock distribution inventory. Shared by package.ps1 and
# the developer's local installer (PowerShell 5.1 compatible).
$script:LightningAdBlockResourceNames = @(
    'easylist-lightning.txt','easyprivacy-lightning.txt','NOTICE.md',
    'CC-BY-SA-3.0.html','sources.json'
)
$script:LightningAdBlockResourcePath = 'resources/adblock'

function Confirm-LightningResourceNoLink($Item) {
    $link = $Item.PSObject.Properties['LinkType']
    if (($Item.Attributes -band [IO.FileAttributes]::ReparsePoint) -or ($link -and $link.Value)) {
        throw "Links are not valid AdBlock resources: $($Item.FullName)"
    }
}
function Get-LightningAdBlockResources([string]$Root,[string]$BinaryText) {
    $parent = Get-Item -LiteralPath (Join-Path $Root 'resources') -Force
    $dir = Get-Item -LiteralPath (Join-Path $Root $script:LightningAdBlockResourcePath) -Force
    foreach ($folder in $parent,$dir) {
        Confirm-LightningResourceNoLink $folder
        if (!$folder.PSIsContainer) { throw 'Missing AdBlock resource directory' }
    }
    $actual = @(Get-ChildItem -LiteralPath $dir.FullName -Force)
    if ($actual.Count -ne $script:LightningAdBlockResourceNames.Count) { throw 'Unexpected AdBlock resource inventory' }
    $records = @{}
    foreach ($name in $script:LightningAdBlockResourceNames) {
        $file = Get-Item -LiteralPath (Join-Path $dir.FullName $name) -Force
        Confirm-LightningResourceNoLink $file
        if ($file.PSIsContainer -or $file.Name -cne $name -or !$file.Length -or $file.Length -gt 32MB) {
            throw "Invalid AdBlock resource: $name"
        }
        $records[$name] = [pscustomobject]@{
            RelativePath = "$script:LightningAdBlockResourcePath/$name"
            FullName = $file.FullName
            Size = [long]$file.Length
            Sha256 = (Get-FileHash -LiteralPath $file.FullName -Algorithm SHA256).Hash.ToLowerInvariant()
        }
    }
    $metadata = Get-Content -LiteralPath $records['sources.json'].FullName -Raw -Encoding UTF8 | ConvertFrom-Json
    if ($metadata.schema -ne 1 -or $metadata.compiler_version -ne 1 -or
        $metadata.license -cne 'CC-BY-SA-3.0' -or $metadata.license_file -cne 'CC-BY-SA-3.0.html' -or
        $metadata.license_sha256 -cne $records['CC-BY-SA-3.0.html'].Sha256 -or @($metadata.sources).Count -ne 2) {
        throw 'Invalid AdBlock list provenance or license metadata'
    }
    $qa = Get-Item -LiteralPath (Join-Path $Root 'qa') -Force
    Confirm-LightningResourceNoLink $qa
    $compiler = Get-Item -LiteralPath (Join-Path $Root 'qa/build-safe-adblock-lists.cjs') -Force
    Confirm-LightningResourceNoLink $compiler
    if ($compiler.PSIsContainer -or $metadata.compiler_sha256 -cne (Get-FileHash -LiteralPath $compiler.FullName).Hash.ToLowerInvariant()) {
        throw 'AdBlock source compiler differs from pinned provenance'
    }
    $upstream = [ordered]@{
        'easylist-lightning.txt' = @('EasyList','https://easylist.to/easylist/easylist.txt')
        'easyprivacy-lightning.txt' = @('EasyPrivacy','https://easylist.to/easylist/easyprivacy.txt')
    }
    foreach ($name in $upstream.Keys) {
        $item = @($metadata.sources | Where-Object { $_.file -ceq $name })
        $expected = $upstream[$name]
        if ($item.Count -ne 1 -or $item[0].title -cne $expected[0] -or $item[0].upstream_url -cne $expected[1] -or
            $item[0].upstream_commit -cnotmatch '\A[0-9a-f]{40}\z' -or $item[0].upstream_sha256 -cnotmatch '\A[0-9a-f]{64}\z' -or
            !$item[0].upstream_version -or $item[0].upstream_bytes -lt 1 -or $item[0].retained -lt 1 -or
            $item[0].sha256 -cne $records[$name].Sha256 -or [long]$item[0].bytes -ne $records[$name].Size) {
            throw "Data list differs from pinned source metadata: $name"
        }
    }
    # The executable authenticates exactly the two separately shipped text
    # lists and their provenance JSON. The remaining legal notices are bound
    # by the full signed release manifest. This is a development/package check,
    # never a substitute for the updater's signature verification.
    if ($BinaryText) {
        foreach ($name in 'easylist-lightning.txt','easyprivacy-lightning.txt','sources.json') {
            if (!$BinaryText.Contains($records[$name].Sha256)) {
                throw "AdBlock data differs from compiled digest ($name). Rebuild before packaging or installing."
            }
        }
    }
    foreach ($name in $script:LightningAdBlockResourceNames) { $records[$name] }
}

function Copy-LightningAdBlockResources([object[]]$Records,[string]$Destination) {
    foreach ($record in $Records) {
        $out = Join-Path $Destination $record.RelativePath
        $null = New-Item -ItemType Directory -Force -Path (Split-Path -Parent $out)
        Copy-Item -LiteralPath $record.FullName -Destination $out
        $copied = Get-Item -LiteralPath $out -Force
        Confirm-LightningResourceNoLink $copied
        if ($copied.Length -ne $record.Size -or (Get-FileHash -LiteralPath $out).Hash.ToLowerInvariant() -cne $record.Sha256) {
            throw "AdBlock resource changed during copy: $($record.RelativePath)"
        }
    }
}
