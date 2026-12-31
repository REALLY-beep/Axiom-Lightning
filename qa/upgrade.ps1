# Run via smoke.ps1 -UpgradeFixture [-PreviousRelease | -LiveDownload].
# The temporary host uses an isolated profile. The local fixture replaces HTTP
# at build time and signs only a copy of the release executable.
function New-UpgradeFixtureHost([string]$releaseExe, [string]$version, [string]$legacyRoot) {
    $build = (New-Item -ItemType Directory -Path "$testRoot/src-copy").FullName
    $bundleDocs = @('LICENSE','README.md','AGENT.md','THIRD_PARTY.md','SECURITY.md','TOOLS.md',
        'ADBLOCK.md','DEPENDENCIES.md','QA.md','CONTRACT.md','UPDATES.md')
    foreach ($item in @('.cargo','Cargo.toml','Cargo.lock','build.rs','src','ui','sdk','plugins') + $bundleDocs) {
        Copy-Item -LiteralPath "$lightning/$item" -Destination $build -Recurse
    }
    Copy-Item -LiteralPath "$legacyRoot/plugins/lightning-adblock.json" -Destination "$build/plugins/lightning-adblock.json" -Force

    $publicKey = $env:LIGHTNING_UPDATE_PUBLIC_KEY
    if (!$LiveDownload) {
        $asset = (New-Item -ItemType Directory -Path "$testRoot/assets").FullName
        $signer = "$lightning/sign-release.ps1"
        if ($MsiFixture) {
            Set-FixtureChannel "$build/src/updates/msi.rs" "$build/src/updates/msi.rs"
            $signer = "$build/sign-release.ps1"
            Set-FixtureChannel "$lightning/sign-release.ps1" $signer
            $new = New-FixtureMsi $version $releaseExe $setup.New $asset
        } else {
            $new = Copy-Item -LiteralPath $releaseExe -Destination "$asset/axiom-lightning.exe" -PassThru
        }
        $publicKey = & $signer -TestOnly -Exe $new.FullName -Version $version
        $sigPath = $new.FullName + '.sig'
        $validSignature = [IO.File]::ReadAllBytes($sigPath)
        $badSignature = [byte[]]$validSignature.Clone()
        $badSignature[0] = $badSignature[0] -bxor 1
        [IO.File]::WriteAllBytes($sigPath, $badSignature)
        $releasePath = Join-Path $asset 'release.json'
        $release = @{tag_name = "v$version"; draft = $false; prerelease = $false; assets = @(
            @{name = $new.Name; state = 'uploaded'; size = $new.Length},
            @{name = $new.Name + '.sig'; state = 'uploaded'; size = 64}
        )}
        ('[' + ($release | ConvertTo-Json -Depth 4) + ']') | Set-Content -LiteralPath $releasePath -Encoding utf8NoBOM
        @'
pub(super) fn get(path: &str, limit: usize, api: bool) -> anyhow::Result<Option<Vec<u8>>> {
    let dir = std::env::current_exe()?.parent().unwrap().join("assets");
    let name = if api {
        assert_eq!(path, "/repos/REALLY-beep/Axiom-Lightning/releases?per_page=30");
        "release.json"
    } else {
        assert!(path.starts_with("/REALLY-beep/Axiom-Lightning/releases/download/v"));
        path.rsplit('/').next().unwrap()
    };
    let bytes = std::fs::read(dir.join(name))?;
    assert!(bytes.len() <= limit);
    Ok(Some(bytes))
}
'@ | Set-Content -LiteralPath "$build/src/updates/http.rs" -Encoding utf8NoBOM
    }
    if ($publicKey -notmatch '^[0-9a-f]{128}$') { throw 'Expected a publisher or one-use test public key' }

    foreach ($manifest in 'Cargo.toml','Cargo.lock') {
        $path = Join-Path $build $manifest
        $text = Get-Content -Raw -LiteralPath $path
        $versionPattern = '(name = "axiom-lightning"\r?\n)version = "[0-9A-Za-z.+-]+"'
        if ($text -notmatch $versionPattern) { throw "Could not set the older version in $manifest" }
        $text -replace $versionPattern, '${1}version = "0.2.1"' | Set-Content -LiteralPath $path -Encoding utf8NoBOM
    }
    Add-Content -LiteralPath "$build/Cargo.toml" -Value @('','[[bin]]','name = "lightning-update-test"','path = "src/main.rs"')

    $previousKey = $env:LIGHTNING_UPDATE_PUBLIC_KEY
    Push-Location -LiteralPath $build
    try {
        $env:LIGHTNING_UPDATE_PUBLIC_KEY = $publicKey
        cargo build --locked --offline --target-dir "$lightning/target" --release --features adblock --bin lightning-update-test | Out-Host
        if ($LASTEXITCODE) { throw 'Could not build the older test host' }
    } finally {
        $env:LIGHTNING_UPDATE_PUBLIC_KEY = $previousKey
        Pop-Location
    }
    Copy-Item -LiteralPath "$lightning/target/release/lightning-update-test.exe" -Destination $script:exe
    if (!$LiveDownload) {
        return @{ AssetFiles = @($releasePath, $new.FullName, $sigPath); SignaturePath = $sigPath; ValidSignature = $validSignature }
    }
}

function ReplyToUpgrade([bool]$install) {
    if ($script:browser.Path -ne (Join-Path $testRoot 'axiom-lightning.exe') -or
        $script:browser.HasExited) { throw 'Not the running isolated test host' }
    Act (Find -id installUpdate -kind Button)
    $null = Await "confirmation for install=$install in the isolated fixture" {
        [LightningQaInput]::ReplyToFixture($script:browser.Id, $install)
    }
}

function Test-LightningUpgrade {
    $script:stage = 'Create isolated upgrade fixture'
    $releaseExe = $script:exe
    $version = @(Get-Content -LiteralPath "$lightning/Cargo.toml" -TotalCount 8 |
        Select-String -Pattern '^version = "([0-9]+\.[0-9]+\.[0-9]+(?:-[0-9A-Za-z.-]+)?)"$')[0].Matches[0].Groups[1].Value
    if (!$version) { throw 'Cannot read the release version from Cargo.toml' }
    if ($version -notin '0.2.0','0.2.1','0.2.2','0.3.0-beta.1') {
        throw 'Historical legacy-only smoke fixture: use the beta.1 checkpoint or the v2 QA scripts described in qa/README.md.'
    }
    $releaseVersion = (Get-Item -LiteralPath $releaseExe).VersionInfo.ProductVersion
    if ($releaseVersion -notin @($version, "$version.0")) {
        throw "Expected the $version release build, found $releaseVersion"
    }
    if ($PreviousRelease -and $version -ne '0.2.2') {
        throw 'The -PreviousRelease scenario is pinned to the published 0.2.2 build; run it from the 0.2.2 release assets.'
    }
    $legacyRoot = Join-Path $lightning 'dist/0.2.1'
    $script:exe = Join-Path $testRoot 'axiom-lightning.exe'
    $cache = Join-Path $profile 'pending-update.bin'
    if ($PreviousRelease) {
        $old = Join-Path $legacyRoot 'axiom-lightning.exe'
        $publishedHash = '85153DC8F1C08FAD7F3D880378F290ECC41651EC6294A7C0714D282E897D9381'
        if ((Get-FileHash -LiteralPath $old).Hash -ne $publishedHash) { throw 'Expected the published 0.2.1 executable' }
        Copy-Item -LiteralPath $old -Destination $script:exe
    } else {
        $updateFixture = New-UpgradeFixtureHost $releaseExe $version $legacyRoot
    }
    $oldHash = (Get-FileHash -LiteralPath $script:exe).Hash
    $result.previous_binary_sha256 = $oldHash

    $rulesRelative = 'plugins/lightning-adblock.json'
    $templateRelative = 'sdk/plugin-template.json'
    $legacyRules = Join-Path $legacyRoot $rulesRelative
    $installedRules = Join-Path $testRoot $rulesRelative
    $installedTemplate = Join-Path $testRoot $templateRelative
    $previousRulesHash = (Get-FileHash -LiteralPath $legacyRules).Hash
    $expectedRulesHash = (Get-FileHash -LiteralPath (Join-Path $lightning $rulesRelative)).Hash
    $expectedTemplateHash = (Get-FileHash -LiteralPath (Join-Path $lightning $templateRelative)).Hash
    if ($previousRulesHash -eq $expectedRulesHash) { throw 'The old and new AdBlock rules must differ for this fixture' }
    $null = New-Item -ItemType Directory -Path (Join-Path $testRoot 'plugins')
    Copy-Item -LiteralPath $legacyRules -Destination $installedRules
    $null = New-Item -ItemType Directory -Path (Join-Path $testRoot 'sdk')
    Copy-Item -LiteralPath "$legacyRoot/plugin-template.json" -Destination $installedTemplate
    if ($MsiFixture) { Install-OldFixture }

    OpenBrowser
    OpenUpdatesSettings
    ConfirmAutomaticUpdates $true
    if ((Get-FileHash -LiteralPath $installedRules).Hash -ne $previousRulesHash) { throw 'The old host must start with the 0.2.1 AdBlock rules' }
    $userFile = Join-Path $profile 'user-test.txt'
    [IO.File]::WriteAllText($userFile, "Created before update: $([Guid]::NewGuid())")
    $userHash = (Get-FileHash -LiteralPath $userFile).Hash

    if ($PreviousRelease) {
        $download = Await 'published 0.2.2 offered by GitHub to 0.2.1' {
            if ((ReadText (Find -id updateStatus)) -match 'Lightning 0\.2\.2\b') {
                Find -id downloadUpdate -kind Button
            }
        } -TimeoutSeconds 60
        Act $download
        $null = Await 'published 0.2.2 signature verified by 0.2.1' { Find -id installUpdate -kind Button } -TimeoutSeconds 60
        if (Test-Path -LiteralPath $cache) { throw 'The public 0.2.1 scenario should use its original in-memory download' }
        Pass 'Published 0.2.1 discovers, downloads and verifies the published 0.2.2 from GitHub'
    } elseif ($LiveDownload) {
        $null = Await 'verification of the live GitHub release signature' { Find -id installUpdate -kind Button } -TimeoutSeconds 60
        Snapshot '00-live-verified'
        Pass 'The older host automatically downloads and verifies the published release before installation'
        CloseBrowser
        return
    } else {
        $retry = Await 'automatic download rejects the damaged signature and offers retry' {
            if ((ReadText (Find -id updateStatus)) -match 'Подпись не прошла проверку|Установка заблокирована') {
                Find -id downloadUpdate -kind Button
            }
        }
        if ((Find -id installUpdate -kind Button) -or (Test-Path -LiteralPath $cache) -or
            (Get-FileHash -LiteralPath $script:exe).Hash -ne $oldHash) { throw 'Invalid update was offered, cached, or installed' }
        Snapshot '00-rejected'
        Pass 'Automatic background download rejects a damaged signature and preserves the original EXE'
        [IO.File]::WriteAllBytes($updateFixture.SignaturePath, $updateFixture.ValidSignature)
        Act $retry
        $null = Await 'successful signature verification and persisted update' {
            (Find -id installUpdate -kind Button) -and (Test-Path -LiteralPath $cache -PathType Leaf)
        }
        Pass 'Retry verifies the corrected signature and keeps the signed package on disk'
    }

    Snapshot '01-verified'
    ReplyToUpgrade $false
    $null = Await 'the declined dialog closes and the original settings return' {
        !$script:browser.HasExited -and
        ![LightningQaInput]::UpdatePromptVisible($script:browser.Id) -and
        (Find -id installUpdate -kind Button)
    }
    $backup = $script:exe + '.previous-0.2.1.exe'
    if ((Get-FileHash -LiteralPath $script:exe).Hash -ne $oldHash -or (Test-Path -LiteralPath $backup)) {
        throw 'Declining installation changed the EXE or created a backup'
    }
    Pass 'Declining installation keeps the original browser running'

    if (!$PreviousRelease) {
        CloseBrowser
        # Release short-lived MSI automation records before taking the fixture offline.
        [GC]::Collect()
        [GC]::WaitForPendingFinalizers()
        Remove-Item -LiteralPath $updateFixture.AssetFiles
        if (@($updateFixture.AssetFiles | Where-Object { Test-Path -LiteralPath $_ }).Count) {
            throw 'Local HTTP fixture files still exist'
        }
        if (!(Test-Path -LiteralPath $cache -PathType Leaf)) { throw 'The pending package did not survive shutdown' }
        OpenBrowser
        $null = Await 'the old host restores settings and verifies the cache with no HTTP assets' {
            (Address) -ceq 'about:preferences' -and
            (ReadText (Find -id updateStatus)) -match "Версия $([regex]::Escape($version))\b" -and
            (Find -id installUpdate -kind Button)
        }
        if ((Get-FileHash -LiteralPath $script:exe).Hash -ne $oldHash) { throw 'The restarted host installed without consent' }
        Pass 'The original EXE restarts and offers the cached signed package with every HTTP fixture file missing'
        Snapshot '02-offline-cached'
    }

    # The input and expected SDK templates currently match. Remove only the
    # disposable installed copy so the final hash proves it was restored.
    Remove-Item -LiteralPath $installedTemplate
    $previousPid = $script:browser.Id
    ReplyToUpgrade $true
    if (!$script:browser.WaitForExit(12000) -or $script:browser.ExitCode -ne 0) { throw 'The original host did not exit cleanly' }

    $replacement = Await 'the verified binary with the original test profile' {
        $instance = Join-Path $profile 'instance.json'
        if (Test-Path -LiteralPath $instance) {
            try { $ready = Get-Content -Raw -LiteralPath $instance | ConvertFrom-Json } catch { return }
            if ($ready.ready -and $ready.pid -ne $previousPid) {
                $process = Get-Process -Id $ready.pid -ErrorAction SilentlyContinue
                if ($process -and $process.Path -eq $script:exe -and $process.MainWindowHandle -ne [IntPtr]::Zero) { $process }
            }
        }
    } -TimeoutSeconds 30
    $script:browser = $replacement
    # Retain the process handle so ExitCode is available after the window closes.
    $null = $replacement.Handle
    $script:handle = $replacement.MainWindowHandle
    $script:window = [System.Windows.Automation.AutomationElement]::FromHandle($script:handle)
    $script:stage = 'Verify the replacement, backup, bundled assets and profile file'
    $actual = [ordered]@{
        exe = (Get-FileHash -LiteralPath $script:exe).Hash
        backup = (Get-FileHash -LiteralPath $backup).Hash
        adblock = (Get-FileHash -LiteralPath $installedRules).Hash
        sdk_template = (Get-FileHash -LiteralPath $installedTemplate).Hash
        user_file = (Get-FileHash -LiteralPath $userFile).Hash
    }
    if ($MsiFixture) {
        $engine = New-Object -ComObject WindowsInstaller.Installer
        if ($engine.ProductState($setup.New) -ne 5 -or $engine.ProductState($setup.Old) -eq 5 -or
            $engine.ProductInfo($setup.New,'InstallLocation').TrimEnd('\') -ne $testRoot.TrimEnd('\')) { throw 'MSI registration mismatch' }
        Pass 'The new Windows Installer product replaced the old one in the same test folder'
    }
    $result.upgrade_hashes = $actual
    if ($actual.exe -ne $result.binary_sha256 -or $actual.backup -ne $oldHash -or
        $actual.adblock -ne $expectedRulesHash -or $actual.sdk_template -ne $expectedTemplateHash -or
        $actual.user_file -ne $userHash) { throw 'EXE, backup, AdBlock rules, SDK template or user file hash mismatch' }
    $null = Await 'restored Updates settings tab' { (Address) -ceq 'about:preferences' -and (Find -id autoUpdates) }
    Snapshot '03-restarted'
    Pass 'Accepting restarts the expected release, updates AdBlock rules, restores the SDK template and preserves the profile file and EXE backup'
    CloseBrowser
}
