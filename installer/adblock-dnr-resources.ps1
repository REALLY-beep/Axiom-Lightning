# Separate immutable DNR data distribution. Dot-source after adblock-resources.ps1.
# This validator is compatible with PowerShell 5.1 for the local developer
# install plan. It never calls WebView2 or modifies a browser profile.
$script:LightningDnrResourcePath = 'resources/adblock-dnr'
$script:LightningDnrExtensionFiles = @(
    'extension/manifest.json','extension/control.html',
    'extension/rules/allow.json','extension/rules/blocks.json'
)
$script:LightningDnrResourceNames = @($script:LightningDnrExtensionFiles) + @(
    'metadata.json','NOTICE.md','CC-BY-SA-3.0.html'
)

function Test-LightningDnrResourceRequirement([string]$Root,[string]$BinaryText) {
    # A compiled full-engine resource contract must not disappear silently
    # just because its directory was removed. Core-only callers do not invoke
    # this helper; legacy full packages without this marker remain valid.
    (Test-Path -LiteralPath (Join-Path $Root $script:LightningDnrResourcePath)) -or
        ($BinaryText -and $BinaryText.Contains('adblock-dnr'))
}

function Confirm-LightningDnrKeys($Object,[string[]]$Keys,[string]$Label,[switch]$AllowSubset) {
    if (!$Object) { throw "Missing DNR object: $Label" }
    $names=@($Object.PSObject.Properties.Name)
    if (!$names.Count -or (!$AllowSubset -and $names.Count -ne $Keys.Count) -or
        @($names|Where-Object { $_ -cnotin $Keys }).Count) {
        throw "Unexpected DNR object keys: $Label"
    }
}

function Confirm-LightningDnrRules([object[]]$Rules,[string]$Kind,[Collections.Generic.HashSet[int]]$Ids) {
    if (!$Rules.Count -or $Rules.Count -gt 30000) { throw "Invalid DNR rule count: $Kind" }
    $ruleKeys=@('id','priority','action','condition')
    $conditionKeys=@('resourceTypes','requestMethods','requestDomains','urlFilter','isUrlFilterCaseSensitive',
                     'domainType','initiatorDomains','excludedInitiatorDomains','topDomains')
    $resourceTypes=@('script','stylesheet','image','font','xmlhttprequest','ping')
    foreach ($rule in $Rules) {
        Confirm-LightningDnrKeys $rule $ruleKeys "rule"
        if (($rule.id -isnot [int] -and $rule.id -isnot [long]) -or $rule.id -lt 1 -or
            $rule.id -gt [int]::MaxValue -or !$Ids.Add([int]$rule.id)) { throw 'Invalid or duplicate DNR rule ID' }
        Confirm-LightningDnrKeys $rule.action @('type') "rule $($rule.id) action"
        if ($Kind -ceq 'blocks') {
            if ($rule.action.type -cne 'block' -or $rule.priority -ne 10) { throw 'Unexpected DNR blocking action or priority' }
        } elseif ($rule.action.type -cne 'allow' -or $rule.priority -notin 100,200) {
            throw 'Unexpected DNR allow action or priority'
        }
        $condition=$rule.condition
        Confirm-LightningDnrKeys $condition $conditionKeys "rule $($rule.id) condition" -AllowSubset
        $names=@($condition.PSObject.Properties.Name)
        if ('resourceTypes' -cnotin $names -or 'requestMethods' -cnotin $names -or
            $condition.resourceTypes -isnot [array] -or !$condition.resourceTypes.Count -or
            @($condition.resourceTypes|Where-Object { $_ -cnotin $resourceTypes }).Count -or
            ($condition.resourceTypes|Sort-Object -Unique).Count -ne $condition.resourceTypes.Count -or
            $condition.requestMethods -isnot [array] -or
            ($condition.requestMethods -join ',') -cne 'get,head') {
            throw 'DNR rule exceeds ordinary resource and method scope'
        }
        if ('domainType' -cin $names -and $condition.domainType -cnotin 'firstParty','thirdParty') {
            throw 'Unexpected DNR party constraint'
        }
        if ('isUrlFilterCaseSensitive' -cin $names -and $condition.isUrlFilterCaseSensitive -isnot [bool]) {
            throw 'Invalid DNR case sensitivity flag'
        }
        if ('isUrlFilterCaseSensitive' -cin $names -and !$condition.isUrlFilterCaseSensitive) {
            throw 'Unexpected DNR case sensitivity setting'
        }
        if ('urlFilter' -cin $names -and ($condition.urlFilter -isnot [string] -or
            !$condition.urlFilter.Length -or $condition.urlFilter.Length -gt 512 -or $condition.urlFilter -match '[\x00-\x20\x7f]')) {
            throw 'Invalid DNR URL filter'
        }
        if ('topDomains' -cin $names -and ($Kind -cne 'allow' -or $rule.priority -ne 200)) {
            throw 'Top-domain guard must be a safety allow rule'
        }
        if ('requestDomains' -cnotin $names -and 'urlFilter' -cnotin $names -and 'topDomains' -cnotin $names) {
            throw 'Unbounded DNR rule'
        }
        foreach ($domainField in 'requestDomains','initiatorDomains','excludedInitiatorDomains','topDomains') {
            if ($domainField -cnotin $names) { continue }
            $domains=$condition.PSObject.Properties[$domainField].Value
            $limit=if($domainField -ceq 'requestDomains'){128}else{2048}
            if ($domains -isnot [array] -or !$domains.Count -or $domains.Count -gt $limit -or
                @($domains|Where-Object { $_ -isnot [string] -or $_ -cnotmatch '\A[a-z0-9.-]{1,253}\z' }).Count) {
                throw "Invalid DNR domain list: $domainField"
            }
        }
    }
}

function Get-LightningDnrResources([string]$Root,[string]$BinaryText) {
    $parent=Get-Item -LiteralPath (Join-Path $Root 'resources') -Force
    $dir=Get-Item -LiteralPath (Join-Path $Root $script:LightningDnrResourcePath) -Force
    $extension=Get-Item -LiteralPath (Join-Path $dir.FullName 'extension') -Force
    $rules=Get-Item -LiteralPath (Join-Path $extension.FullName 'rules') -Force
    foreach ($folder in $parent,$dir,$extension,$rules) {
        Confirm-LightningResourceNoLink $folder
        if (!$folder.PSIsContainer) { throw 'Invalid DNR resource directory' }
    }
    if (@(Get-ChildItem -LiteralPath $dir.FullName -Force).Count -ne 4 -or
        @(Get-ChildItem -LiteralPath $extension.FullName -Force).Count -ne 3 -or
        @(Get-ChildItem -LiteralPath $rules.FullName -Force).Count -ne 2) {
        throw 'Unexpected DNR resource inventory'
    }
    $records=@{}
    foreach ($name in $script:LightningDnrResourceNames) {
        $file=Get-Item -LiteralPath (Join-Path $dir.FullName $name) -Force
        Confirm-LightningResourceNoLink $file
        if ($file.PSIsContainer -or $file.Name -cne (Split-Path -Leaf $name) -or
            !$file.Length -or $file.Length -gt 32MB) { throw "Invalid DNR resource: $name" }
        $records[$name]=[pscustomobject]@{
            RelativePath="$script:LightningDnrResourcePath/$name"
            FullName=$file.FullName
            Size=[long]$file.Length
            Sha256=(Get-FileHash -LiteralPath $file.FullName -Algorithm SHA256).Hash.ToLowerInvariant()
        }
    }

    $manifest=Get-Content -LiteralPath $records['extension/manifest.json'].FullName -Raw -Encoding UTF8 | ConvertFrom-Json
    Confirm-LightningDnrKeys $manifest @('manifest_version','name','version','minimum_chrome_version','description',
        'incognito','options_page','permissions','declarative_net_request') 'manifest'
    if ($manifest.manifest_version -ne 3 -or !$manifest.name -or !$manifest.description -or
        $manifest.version -cnotmatch '\A(?:[0-9]+\.){0,3}[0-9]+\z' -or
        $manifest.minimum_chrome_version -cne '145' -or $manifest.incognito -cne 'not_allowed' -or
        $manifest.options_page -cne 'control.html' -or $manifest.permissions -isnot [array] -or
        @($manifest.permissions).Count -ne 1 -or $manifest.permissions[0] -cne 'declarativeNetRequest') {
        throw 'DNR manifest is not the approved static non-incognito extension'
    }
    Confirm-LightningDnrKeys $manifest.declarative_net_request @('rule_resources') 'manifest DNR'
    $sets=@($manifest.declarative_net_request.rule_resources)
    if ($sets.Count -ne 2) { throw 'DNR requires both static allow and blocks rulesets' }
    foreach ($id in 'allow','blocks') {
        $set=@($sets|Where-Object { $_.id -ceq $id })
        if ($set.Count -ne 1) { throw 'Missing mandatory DNR static ruleset' }
        Confirm-LightningDnrKeys $set[0] @('id','enabled','path') "ruleset $id"
        if ($set[0].enabled -isnot [bool] -or !$set[0].enabled -or $set[0].path -cne "rules/$id.json") {
            throw 'DNR static rule inventory mismatch'
        }
    }
    # Fixed inert options page; no script, external loads, or active content.
    $control=Get-Content -LiteralPath $records['extension/control.html'].FullName -Raw -Encoding UTF8
    $expectedControl="<!doctype html>`n<html lang=`"en`"><meta charset=`"utf-8`"><title>Lightning DNR control</title><p>Local Lightning filtering control page.</p></html>`n"
    if ($control -cne $expectedControl) { throw 'DNR control document is not the fixed inert page' }

    $metadata=Get-Content -LiteralPath $records['metadata.json'].FullName -Raw -Encoding UTF8 | ConvertFrom-Json
    if ($metadata.schema -ne 1 -or $metadata.license -cne 'CC-BY-SA-3.0' -or
        $metadata.license_sha256 -cne $records['CC-BY-SA-3.0.html'].Sha256 -or
        $metadata.notice_sha256 -cne $records['NOTICE.md'].Sha256 -or @($metadata.inputs).Count -ne 2 -or
        $metadata.unsupported_exception_count -ne 0 -or $metadata.all_blocks_suppressed) {
        throw 'Invalid DNR provenance or data license metadata'
    }
    $base=@(Get-LightningAdBlockResources $Root $BinaryText)
    $baseMetadata=@($base|Where-Object RelativePath -ceq 'resources/adblock/sources.json')[0]
    $baseLicense=@($base|Where-Object RelativePath -ceq 'resources/adblock/CC-BY-SA-3.0.html')[0]
    if ($metadata.source_manifest_sha256 -cne $baseMetadata.Sha256 -or $records['CC-BY-SA-3.0.html'].Sha256 -cne $baseLicense.Sha256) {
        throw 'DNR results do not match vetted baseline data or legal code'
    }
    $original=Get-Content -LiteralPath $baseMetadata.FullName -Raw -Encoding UTF8|ConvertFrom-Json
    foreach ($source in @($original.sources)) {
        $input=@($metadata.inputs|Where-Object { $_.file -ceq $source.file })
        if ($input.Count -ne 1 -or $input[0].title -cne $source.title -or
            $input[0].source_file_sha256 -cne $source.sha256 -or $input[0].upstream_url -cne $source.upstream_url -or
            $input[0].upstream_version -cne $source.upstream_version -or $input[0].upstream_commit -cne $source.upstream_commit -or
            $input[0].upstream_sha256 -cne $source.upstream_sha256 -or $input[0].input_rules -ne $source.retained) {
            throw 'DNR data input does not match pinned source baseline'
        }
    }
    $compiler=Get-Item -LiteralPath (Join-Path $Root 'qa/compile-adblock-dnr.cjs') -Force
    Confirm-LightningResourceNoLink $compiler
    if ($compiler.PSIsContainer -or $metadata.compiler_sha256 -cne (Get-FileHash -LiteralPath $compiler.FullName).Hash.ToLowerInvariant()) {
        throw 'DNR compiler differs from pinned provenance'
    }
    $metaFiles=@($metadata.extension_files)
    if ($metaFiles.Count -ne $script:LightningDnrExtensionFiles.Count) { throw 'DNR provenance extension inventory mismatch' }
    foreach ($name in $script:LightningDnrExtensionFiles) {
        $relative=$name.Substring('extension/'.Length)
        $item=@($metaFiles|Where-Object { $_.file -ceq $relative })
        if ($item.Count -ne 1 -or [long]$item[0].bytes -ne $records[$name].Size -or $item[0].sha256 -cne $records[$name].Sha256) {
            throw "DNR extension file differs from provenance: $name"
        }
    }
    $ids=[Collections.Generic.HashSet[int]]::new()
    $total=0
    foreach ($id in 'allow','blocks') {
        $name="extension/rules/$id.json"
        # PS5.1 returns a JSON array as one pipeline item; normalize via a variable.
        $decoded=Get-Content -LiteralPath $records[$name].FullName -Raw -Encoding UTF8|ConvertFrom-Json
        $parsed=@($decoded)
        Confirm-LightningDnrRules $parsed $id $ids
        $entry=@($metaFiles|Where-Object { $_.id -ceq $id })
        if ($entry.Count -ne 1 -or $entry[0].file -cne "rules/$id.json" -or $entry[0].enabled -isnot [bool] -or
            !$entry[0].enabled -or $entry[0].rules -ne $parsed.Count) { throw 'DNR ruleset count differs from provenance' }
        $total+=$parsed.Count
    }
    if ($total -gt 30000 -or $metadata.quota.guaranteed_static_rules -ne 30000 -or
        $metadata.quota.total_rules -ne $total -or $metadata.quota.default_enabled_rules -ne $total -or
        $metadata.quota.default_enabled_rulesets -ne 2 -or $metadata.quota.optional_disabled_rulesets -ne 0) {
        throw 'DNR static rule quota or ruleset metadata mismatch'
    }
    if ($BinaryText) {
        foreach ($name in @($script:LightningDnrExtensionFiles)+@('metadata.json')) {
            if (!$BinaryText.Contains($records[$name].Sha256)) {
                throw "DNR data differs from compiled digest ($name). Rebuild before packaging or installing."
            }
        }
    }
    foreach ($name in $script:LightningDnrResourceNames) { $records[$name] }
}
