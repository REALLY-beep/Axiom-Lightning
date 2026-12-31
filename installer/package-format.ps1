# Shared, dependency-free packaging contract for the Windows update-v2 format.
# Dot-source only: no I/O happens until a function is called.
$script:LightningManifestLimit = 256KB
$script:LightningFileLimit = 32MB
$script:LightningBundleLimit = 64MB
$script:LightningMaxFiles = 512
$script:LightningInstallManifest = 'release-manifest.json'
$script:LightningRequiredFiles = @(
    'axiom-lightning.exe','LICENSE','README.md','AGENT.md','THIRD_PARTY.md','SECURITY.md','TOOLS.md',
    'ADBLOCK.md','DEPENDENCIES.md','QA.md','CONTRACT.md','UPDATES.md','ROADMAP.md','BUGS.md',
    'plugins/lightning-adblock.json','sdk/manifest.schema.json','sdk/plugin-template.json',
    'sdk/PLUGIN_AGENT_GUIDE.md','sdk/README.md','sdk/rhythm.json','sdk/tab-counter.json',
    'sdk/examples/hide-youtube-shorts.json','sdk/examples/watch-takeover.json',
    'licenses/DEPENDENCIES.txt'
)
$script:LightningMagic = [byte[]](65,76,80,75,71,50,0,0) # ALPKG2 followed by two NULs.
$script:LightningUtf8 = [Text.UTF8Encoding]::new($false, $true)

function Confirm-LightningNoLink($Item) {
    if (($Item.Attributes -band [IO.FileAttributes]::ReparsePoint) -or $Item.LinkType) {
        throw "Links/reparse points cannot be packaged: $($Item.FullName)"
    }
}
function Confirm-LightningTree([string]$Root) {
    $item = Get-Item -LiteralPath $Root -Force
    Confirm-LightningNoLink $item
    if (!$item.PSIsContainer) { throw "Not a payload directory: $Root" }
    Get-ChildItem -LiteralPath $item.FullName -Force -Recurse | ForEach-Object { Confirm-LightningNoLink $_ }
}

function Confirm-LightningVersion([string]$Version) {
    if (!$Version -or $Version.Length -gt 64) { throw 'Invalid release version length' }
    $pieces=$Version.Split('-',2)
    foreach($part in $pieces[0].Split('.')){ $number=[uint32]0; if(![uint32]::TryParse($part,[ref]$number)){throw 'Invalid version number'} }
    if ($pieces.Count -eq 2) {
        $labels=$pieces[1].Split('.'); if($pieces[1].Length -gt 56 -or $labels.Count -gt 16 -or ($labels|Where-Object Length -gt 48)){throw 'Invalid prerelease length'}
    }
    if ($Version -cnotmatch '\A(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)(?:-(?:0|[1-9][0-9]*|[0-9]*[A-Za-z-][0-9A-Za-z-]*)(?:\.(?:0|[1-9][0-9]*|[0-9]*[A-Za-z-][0-9A-Za-z-]*))*)?\z') {
        throw "Invalid release version: $Version"
    }
}
function Confirm-LightningPath([string]$Path) {
    if (!$Path -or $Path.Length -gt 240 -or $Path -cnotmatch '\A[A-Za-z0-9._+\-/]+\z') {
        throw "Invalid update path: $Path"
    }
    $parts = $Path.Split('/')
    if ($parts.Count -gt 8) { throw "Update path is too deep: $Path" }
    foreach ($part in $parts) {
        if (!$part -or $part.Length -gt 127 -or $part -in '.', '..' -or $part.EndsWith('.') -or
            ($part.Split('.')[0] -match '^(CON|PRN|AUX|NUL|COM[0-9]|LPT[0-9])$')) {
            throw "Invalid Windows path component: $Path"
        }
    }
    if ($Path -cnotin $script:LightningRequiredFiles -and
        $Path -cnotmatch '\Alicenses/[A-Za-z0-9._+\-]+\z' -and
        !$Path.StartsWith('sdk/', [StringComparison]::Ordinal) -and !$Path.StartsWith('resources/', [StringComparison]::Ordinal)) {
        throw "Not a managed release path: $Path"
    }
}

function Get-LightningJsonBytes($Object) {
    ,($script:LightningUtf8.GetBytes(($Object | ConvertTo-Json -Depth 16 -Compress)))
}
function Get-LightningBytesHash([byte[]]$Bytes) {
    [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($Bytes)).ToLowerInvariant()
}
function Confirm-LightningSameBytes([byte[]]$Actual, [byte[]]$Expected, [string]$Label) {
    if ($Actual.Length -ne $Expected.Length -or [Convert]::ToHexString($Actual) -cne [Convert]::ToHexString($Expected)) {
        throw "$Label bytes differ"
    }
}
function Confirm-LightningObject($Object, [string[]]$Keys, [string]$Label) {
    if ($Object -isnot [Collections.IDictionary] -or $Object.Count -ne $Keys.Count) {
        throw "Invalid $Label object"
    }
    foreach ($key in $Keys) {
        if ($key -cnotin @($Object.Keys)) { throw "Missing $Label field $key" }
    }
}
function Confirm-LightningSize($Value, [long]$Limit, [string]$Label) {
    if (($Value -isnot [int] -and $Value -isnot [long]) -or $Value -lt 1 -or $Value -gt $Limit) {
        throw "Invalid $Label size"
    }
}

function ConvertFrom-LightningInstallManifest([byte[]]$Bytes, [string]$Version) {
    Confirm-LightningVersion $Version
    if (!$Bytes.Length -or $Bytes.Length -gt $script:LightningManifestLimit) { throw 'Invalid install manifest length' }
    $manifest = $script:LightningUtf8.GetString($Bytes) | ConvertFrom-Json -AsHashtable -Depth 16
    Confirm-LightningObject $manifest @('format','platform','version','files') 'install manifest'
    if (($manifest.format -isnot [int] -and $manifest.format -isnot [long]) -or $manifest.format -ne 2 -or
        $manifest.platform -cne 'windows-x64' -or $manifest.version -cne $Version -or
        $manifest.files -isnot [array] -or !$manifest.files.Count -or $manifest.files.Count -gt $script:LightningMaxFiles) {
        throw 'Invalid install manifest metadata'
    }
    $files = [Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
    $dirs = [Collections.Generic.Dictionary[string,string]]::new([StringComparer]::OrdinalIgnoreCase)
    $canonical = [Collections.Generic.List[object]]::new()
    $last = ''
    [long]$total = 12 + $Bytes.Length
    foreach ($entry in $manifest.files) {
        Confirm-LightningObject $entry @('path','size','sha256') 'file entry'
        if ($entry.path -isnot [string] -or $entry.sha256 -isnot [string] -or
            $entry.sha256 -cnotmatch '\A[0-9a-f]{64}\z') {
            throw 'Invalid file entry metadata'
        }
        Confirm-LightningPath $entry.path
        Confirm-LightningSize $entry.size $script:LightningFileLimit $entry.path
        if ([StringComparer]::Ordinal.Compare($last, $entry.path) -ge 0 -or !$files.Add($entry.path) -or
            $dirs.ContainsKey($entry.path)) { throw "Unsorted or duplicate/colliding path: $($entry.path)" }
        $last = $entry.path
        $parts = $entry.path.Split('/')
        for ($i = 1; $i -lt $parts.Count; $i++) {
            $dir = $parts[0..($i-1)] -join '/'
            if ($files.Contains($dir)) { throw "File/directory collision: $dir" }
            if ($dirs.ContainsKey($dir) -and $dirs[$dir] -cne $dir) { throw "Directory case collision: $dir" }
            $dirs[$dir] = $dir
        }
        $total += [long]$entry.size
        if ($total -gt $script:LightningBundleLimit) { throw 'Portable update exceeds the size limit' }
        $canonical.Add([ordered]@{ path=$entry.path; size=[long]$entry.size; sha256=$entry.sha256 })
    }
    foreach ($required in $script:LightningRequiredFiles) {
        if ($required -cnotin @($canonical | ForEach-Object { $_.path })) { throw "Missing release file $required" }
    }
    if (!($canonical | Where-Object { $_.path.StartsWith('licenses/',[StringComparison]::Ordinal) -and $_.path -cne 'licenses/DEPENDENCIES.txt' })) {
        throw 'Missing third-party license notices'
    }
    $normalized = [ordered]@{ format=2; platform='windows-x64'; version=$Version; files=$canonical.ToArray() }
    # Accept only the canonical bytes this generator emits when signing, rather
    # than potentially ambiguous duplicate keys, extra fields, or aliases.
    Confirm-LightningSameBytes $Bytes (Get-LightningJsonBytes $normalized) 'Install manifest'
    return $normalized
}

function Get-LightningBundleManifest([string]$Bundle, [string]$Version) {
    Confirm-LightningVersion $Version
    Confirm-LightningTree $Bundle
    $root = (Get-Item -LiteralPath $Bundle).FullName
    $map = [Collections.Generic.Dictionary[string,IO.FileInfo]]::new([StringComparer]::Ordinal)
    foreach ($file in Get-ChildItem -LiteralPath $root -Force -Recurse -File) {
        $relative = [IO.Path]::GetRelativePath($root,$file.FullName).Replace('\','/')
        if ($relative -ceq $script:LightningInstallManifest) { continue }
        Confirm-LightningPath $relative
        Confirm-LightningSize ([long]$file.Length) $script:LightningFileLimit $relative
        $map.Add($relative,$file)
    }
    [string[]]$paths = @($map.Keys)
    [Array]::Sort($paths,[StringComparer]::Ordinal)
    if ($paths.Count -gt $script:LightningMaxFiles) { throw 'Too many update payload files' }
    $entries = @(
        foreach ($path in $paths) {
            [ordered]@{path=$path;size=[long]$map[$path].Length;sha256=(Get-FileHash -LiteralPath $map[$path].FullName).Hash.ToLowerInvariant()}
        }
    )
    $manifest = [ordered]@{format=2;platform='windows-x64';version=$Version;files=$entries}
    $bytes = Get-LightningJsonBytes $manifest
    $null = ConvertFrom-LightningInstallManifest $bytes $Version
    return @{Manifest=$manifest; Bytes=$bytes; Root=$root; Map=$map}
}
function New-LightningInstallManifest([string]$Bundle,[string]$Version) {
    $meta = Get-LightningBundleManifest $Bundle $Version
    $path = Join-Path $meta.Root $script:LightningInstallManifest
    if (Test-Path -LiteralPath $path) { throw "Install manifest already exists: $path" }
    [IO.File]::WriteAllBytes($path,$meta.Bytes)
    return $meta
}
function Confirm-LightningBundle([string]$Bundle,[string]$Version) {
    $meta = Get-LightningBundleManifest $Bundle $Version
    $file = Get-Item -LiteralPath (Join-Path $meta.Root $script:LightningInstallManifest) -Force
    Confirm-LightningNoLink $file
    Confirm-LightningSize ([long]$file.Length) $script:LightningManifestLimit 'install manifest'
    $bytes = [IO.File]::ReadAllBytes($file.FullName)
    Confirm-LightningSameBytes $bytes $meta.Bytes 'Bundle install manifest'
    return $meta
}
function Read-LightningExact([IO.Stream]$Stream,[int]$Length) {
    $bytes = [byte[]]::new($Length)
    $offset = 0
    while ($offset -lt $Length) {
        $n = $Stream.Read($bytes,$offset,$Length-$offset)
        if ($n -le 0) { throw 'Truncated portable package' }
        $offset += $n
    }
    return ,$bytes
}
function Read-LightningPortablePackage([string]$Path,[string]$Version) {
    $file = Get-Item -LiteralPath $Path -Force
    Confirm-LightningNoLink $file
    Confirm-LightningSize ([long]$file.Length) $script:LightningBundleLimit 'portable update'
    if (![BitConverter]::IsLittleEndian) { throw 'Expected a little-endian Windows host' }
    $input = [IO.File]::Open($file.FullName,[IO.FileMode]::Open,[IO.FileAccess]::Read,[IO.FileShare]::Read)
    try {
        Confirm-LightningSameBytes (Read-LightningExact $input 8) $script:LightningMagic 'Portable magic'
        $length = [BitConverter]::ToUInt32((Read-LightningExact $input 4),0)
        if (!$length -or $length -gt $script:LightningManifestLimit) { throw 'Invalid portable manifest length' }
        $raw = Read-LightningExact $input ([int]$length)
        $manifest = ConvertFrom-LightningInstallManifest $raw $Version
        foreach ($entry in $manifest.files) {
            $bytes = Read-LightningExact $input ([int]$entry.size)
            if ((Get-LightningBytesHash $bytes) -cne $entry.sha256) { throw "Portable file hash mismatch: $($entry.path)" }
        }
        if ($input.Position -ne $input.Length) { throw 'Trailing bytes in portable package' }
    } finally { $input.Dispose() }
    @{Manifest=$manifest; Bytes=$raw; File=$file}
}
function New-LightningPortablePackage([string]$Bundle,[string]$Version,[string]$Path) {
    $meta = Confirm-LightningBundle $Bundle $Version
    if (![BitConverter]::IsLittleEndian) { throw 'Expected a little-endian Windows host' }
    if (Test-Path -LiteralPath ($Path+'.sig')) { throw 'Refusing to overwrite a signed portable package' }
    $output = [IO.File]::Open($Path,[IO.FileMode]::CreateNew,[IO.FileAccess]::Write,[IO.FileShare]::None)
    try {
        $output.Write($script:LightningMagic,0,8)
        $length = [BitConverter]::GetBytes([uint32]$meta.Bytes.Length)
        $output.Write($length,0,4)
        $output.Write($meta.Bytes,0,$meta.Bytes.Length)
        foreach ($entry in $meta.Manifest.files) {
            $input = [IO.File]::Open($meta.Map[$entry.path].FullName,[IO.FileMode]::Open,[IO.FileAccess]::Read,[IO.FileShare]::Read)
            try { $input.CopyTo($output) } finally { $input.Dispose() }
        }
    } finally { $output.Dispose() }
    $read = Read-LightningPortablePackage $Path $Version
    Confirm-LightningSameBytes $read.Bytes $meta.Bytes 'Generated portable install manifest'
    return $read
}
function Get-LightningArtifactRecord([string]$Path,[string]$Name,[long]$Limit) {
    $file = Get-Item -LiteralPath $Path -Force
    Confirm-LightningNoLink $file
    if ($file.Name -cne $Name) { throw "Unexpected artifact name: $($file.Name)" }
    Confirm-LightningSize ([long]$file.Length) $Limit $Name
    [ordered]@{name=$Name;size=[long]$file.Length;sha256=(Get-FileHash -LiteralPath $file.FullName).Hash.ToLowerInvariant()}
}
function Get-LightningReleaseDescriptor([string]$Destination,[string]$Version) {
    Confirm-LightningVersion $Version
    $portableName = "Axiom-Lightning-Update-$Version-x64.lpkg"
    $msiName = "Axiom-Lightning-Setup-$Version-x64.msi"
    $portable = Read-LightningPortablePackage (Join-Path $Destination $portableName) $Version
    $descriptor = [ordered]@{
        format=2;platform='windows-x64';version=$Version
        install_manifest=[ordered]@{size=[long]$portable.Bytes.Length;sha256=(Get-LightningBytesHash $portable.Bytes)}
        files=$portable.Manifest.files
        artifacts=[ordered]@{
            portable=(Get-LightningArtifactRecord (Join-Path $Destination $portableName) $portableName $script:LightningBundleLimit)
            msi=(Get-LightningArtifactRecord (Join-Path $Destination $msiName) $msiName $script:LightningFileLimit)
        }
    }
    $bytes = Get-LightningJsonBytes $descriptor
    if (!$bytes.Length -or $bytes.Length -gt $script:LightningManifestLimit) { throw 'Invalid release descriptor length' }
    return @{Descriptor=$descriptor;Bytes=$bytes;Portable=$portable}
}
function New-LightningReleaseDescriptor([string]$Destination,[string]$Version) {
    $value = Get-LightningReleaseDescriptor $Destination $Version
    $path = Join-Path $Destination "Axiom-Lightning-Update-$Version-x64.manifest.json"
    if (Test-Path -LiteralPath $path) { throw "Release descriptor already exists: $path" }
    [IO.File]::WriteAllBytes($path,$value.Bytes)
    return $path
}
function Confirm-LightningReleaseDescriptor([string]$Path,[string]$Version) {
    $file=Get-Item -LiteralPath $Path -Force
    Confirm-LightningNoLink $file
    if ($file.Name -cne "Axiom-Lightning-Update-$Version-x64.manifest.json") { throw 'Unexpected descriptor name' }
    Confirm-LightningSize ([long]$file.Length) $script:LightningManifestLimit 'release descriptor'
    $expected=Get-LightningReleaseDescriptor $file.DirectoryName $Version
    Confirm-LightningSameBytes ([IO.File]::ReadAllBytes($file.FullName)) $expected.Bytes 'Release descriptor'
    return $expected
}
