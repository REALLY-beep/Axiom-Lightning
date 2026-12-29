# Run via smoke.ps1 -UpgradeFixture -Run upgrade-qa.
# A disposable older host, a one-use signing key and local data replace the
# network for this test. Neither the release executable nor its profile is edited.
function Test-LightningUpgrade {
    $script:stage='Create isolated upgrade fixture'
    if ($PreviousRelease) {
        $old="$lightning/target/publish-v013-win64/axiom-lightning.exe"
        $oldHash='B4774BCBC562300BA62CCF2232688EAAEB2F8EE1D21F8D775740BAC90648B339'
        $script:exe=Join-Path $testRoot 'axiom-lightning.exe'
        Copy-Item -LiteralPath $old -Destination $script:exe
        if ((Get-FileHash $script:exe).Hash -ne $oldHash) {throw 'Expected the official 0.1.3 executable'}
        OpenBrowser
        OpenUpdatesSettings
        $null=Await '0.1.4 offered by GitHub to 0.1.3' {
            (ReadText (Find -id updateStatus)) -match 'Lightning 0\.1\.4 ' -and (Find -id downloadUpdate -kind Button)
        }
        Act (Find -id downloadUpdate -kind Button)
        $null=Await 'verified release from GitHub' { Find -id installUpdate -kind Button }
        Pass 'Published 0.1.3 discovered, downloaded and verified 0.1.4 on GitHub'
    } else {
    $build=(New-Item -ItemType Directory -Path "$testRoot/src-copy").FullName
    foreach ($item in '.cargo','Cargo.toml','Cargo.lock','build.rs','src','ui','sdk') {
        Copy-Item -LiteralPath "$lightning/$item" -Destination $build -Recurse
    }
    $asset=(New-Item -ItemType Directory -Path "$testRoot/assets").FullName
    $new=Copy-Item -LiteralPath $script:exe -Destination $asset -PassThru
    $version=$new.VersionInfo.ProductVersion
    if ($LiveDownload) {
        if ($env:LIGHTNING_UPDATE_PUBLIC_KEY -notmatch '^[0-9a-f]{128}$') {throw 'Missing public key'}
    } else {
    $env:LIGHTNING_UPDATE_PUBLIC_KEY = & "$lightning/sign-release.ps1" -TestOnly -Exe $new.FullName -Version $version
    if ($env:LIGHTNING_UPDATE_PUBLIC_KEY.Length -ne 128) {throw 'Test key not available'}
    $sigPath=$new.FullName+'.sig'
    $sig=[IO.File]::ReadAllBytes($sigPath)
    $sig[0]=$sig[0] -bxor 1
    [IO.File]::WriteAllBytes($sigPath,$sig)
    $metadata=@{tag_name="v$version";draft=$false;prerelease=$false;assets=@(
        @{name=$new.Name;state='uploaded';size=$new.Length},
        @{name=$new.Name+'.sig';state='uploaded';size=64}
    )}
    $metadata|ConvertTo-Json -Depth 4|Set-Content "$asset/release.json" -Encoding utf8NoBOM
    @'
pub(super) fn get(path:&str,limit:usize,api:bool)->anyhow::Result<Option<Vec<u8>>> {
    let dir=std::env::current_exe()?.parent().unwrap().join("assets");
    let name=if api {
        assert_eq!(path, "/repos/REALLY-beep/Axiom-Lightning/releases/latest");
        "release.json"
    } else {
        assert!(path.starts_with("/REALLY-beep/Axiom-Lightning/releases/download/v"));
        path.rsplit('/').next().unwrap()
    };
    let bytes=std::fs::read(dir.join(name))?;
    assert!(bytes.len()<=limit);
    Ok(Some(bytes))
}
'@ | Set-Content "$build/src/updates/http.rs" -Encoding utf8NoBOM
    }
    foreach ($manifest in 'Cargo.toml','Cargo.lock') {
        $text=Get-Content -Raw "$build/$manifest"
        $text=$text -replace '(name = "axiom-lightning"\r?\n)version = "[0-9.]+"', '${1}version = "0.1.1"'
        $text|Set-Content "$build/$manifest" -Encoding utf8NoBOM
    }
    Add-Content "$build/Cargo.toml" -Value @('','[[bin]]','name = "lightning-update-test"','path = "src/main.rs"')
    Push-Location $build
    try {
        cargo build --locked --offline --target-dir "$lightning/target" --release --bin lightning-update-test
        if ($LASTEXITCODE) { throw 'Could not build the older test host' }
    } finally { Pop-Location }
    $script:exe=Join-Path $testRoot 'axiom-lightning.exe'
    Copy-Item -LiteralPath "$lightning/target/release/lightning-update-test.exe" -Destination $script:exe
    $oldHash=(Get-FileHash $script:exe).Hash
    OpenBrowser
    OpenUpdatesSettings
    $null=Await 'automatic discovery of a newer signed release' { Find -id downloadUpdate -kind Button }
    Act (Find -id downloadUpdate -kind Button)
    if ($LiveDownload) {
        $null=Await 'verification of the real GitHub release signature' { Find -id installUpdate -kind Button }
        Snapshot '00-live-verified'
        Pass 'The older test host discovered, downloaded and verified the public release without installing it'
        CloseBrowser
        return
    }
    $null=Await 'signature rejection' { (ReadText (Find -id updateStatus)) -match 'Установка заблокирована' }
    if ((Find -id installUpdate) -or (Get-FileHash $script:exe).Hash -ne $oldHash) {throw 'Invalid signature accepted'}
    Snapshot '00-rejected'
    Pass 'An incorrect signature blocks installation without changing the EXE'
    $sig[0]=$sig[0] -bxor 1
    [IO.File]::WriteAllBytes($sigPath,$sig)
    Act (Find -id downloadUpdate -kind Button)
    $null=Await 'successful signature verification' { Find -id installUpdate -kind Button }
    }
    $oldVersion=(Get-Item $script:exe).VersionInfo.ProductVersion
    Snapshot '01-verified'
    foreach ($answer in '7','6') {
        Act (Find -id installUpdate -kind Button)
        if ($script:browser.Path -ne (Join-Path $testRoot 'axiom-lightning.exe')) {throw 'Not the test host'}
        $null=Await "confirmation $answer in the isolated fixture" {
            [LightningQaInput]::ReplyToFixture($script:browser.Id, $answer -eq '6')
        }
        if($answer -eq '7') {
            Start-Sleep -Milliseconds 450
            if($script:browser.HasExited -or (Get-FileHash $script:exe).Hash -ne $oldHash) {throw 'Cancel failed'}
            Pass 'Declining installation keeps the original browser running'
        }
    }
    if(!$script:browser.WaitForExit(12000) -or $script:browser.ExitCode -ne 0) {throw 'Host did not exit cleanly'}
    $replacement=Await 'verified binary running with the original test profile' {
        $path=Join-Path $profile 'instance.json'
        if(Test-Path $path) {
            $ready=Get-Content $path -Raw|ConvertFrom-Json
            $p=Get-Process -Id $ready.pid -ErrorAction SilentlyContinue
            if($p -and $p.Path -eq $script:exe -and $p.MainWindowHandle -ne [IntPtr]::Zero) {return $p}
        }
    }
    $script:browser=$replacement
    # Retain the process handle so ExitCode is available after the window closes.
    $null=$replacement.Handle
    $script:handle=$replacement.MainWindowHandle
    $script:window=[System.Windows.Automation.AutomationElement]::FromHandle($script:handle)
    if ((Get-FileHash $script:exe).Hash -ne $result.binary_sha256 -or
        (Get-FileHash ($script:exe+".previous-$oldVersion.exe")).Hash -ne $oldHash) { throw 'Swap or backup hash mismatch' }
    $null=Await 'restored settings tab' { (Address) -ceq 'about:preferences' -and (Find -id autoUpdates) }
    Snapshot '02-restarted'
    Pass 'Accepted update restarts the actual release, restores the settings tab and preserves the old EXE'
    CloseBrowser
}
