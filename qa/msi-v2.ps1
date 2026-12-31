#requires -Version 7.2
# Native Windows Installer acceptance in a completely separate synthetic family.
# Calls the real msi::install module (MsiInstallProductW), not the installed app's
# updater or official MSI. No production key, network, real shortcuts or profile.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Destination,
    [switch]$SkipMissingLocation
)
$ErrorActionPreference='Stop'
$PSNativeCommandUseErrorActionPreference=$false
$lightning=Split-Path -Parent $PSScriptRoot
. "$lightning/installer/package-format.ps1"
. "$PSScriptRoot/upgrade-msi.ps1"
$version=@(Get-Content -LiteralPath "$lightning/Cargo.toml" -TotalCount 8|Select-String -Pattern '^version = "([0-9]+\.[0-9]+\.[0-9]+(?:-[0-9A-Za-z.-]+)?)"$')[0].Matches[0].Groups[1].Value
$previousVersion = switch ($version) {
    '0.3.0-beta.2' { '0.3.0-beta.1' }
    '0.3.0-beta.4' { '0.3.0-beta.3' }
    '0.3.0-beta.5' { '0.3.0-beta.4' }
    default { throw 'This disposable acceptance only supports reviewed release pairs' }
}
$dest=(Get-Item -LiteralPath $Destination).FullName
$null=Confirm-LightningReleaseDescriptor "$dest/Axiom-Lightning-Update-$version-x64.manifest.json" $version
$fixtureRoot=(New-Item -ItemType Directory -Path "$lightning/target/qa-msi-v2-$([guid]::NewGuid().ToString('N'))").FullName
$steps=[Collections.Generic.List[string]]::new()
$result=[ordered]@{version=$version;status='running';steps=$steps;native_calls=0}
$script:setup=$null
function Pass([string]$Message) { $steps.Add($Message); Write-Output "PASS $Message" }
function Assert-FixturePath([string]$Path) {
    $resolved=[IO.Path]::GetFullPath($Path)
    if (!$resolved.StartsWith($fixtureRoot+'\',[StringComparison]::OrdinalIgnoreCase)) {
        throw "Path outside disposable MSI fixture: $resolved"
    }
    return $resolved
}
function Assert-FixtureRegistration($Product,[switch]$AllowMissingLocation) {
    if (!$setup -or $Product -notin $setup.Old,$setup.New -or
        $setup.Channel -eq '{52C0F4B2-ADCE-43EF-98FE-C90BE69F0194}') {throw 'Unsafe fixture identity'}
    $null=Assert-FixturePath $testRoot
    $engine=New-Object -ComObject WindowsInstaller.Installer
    if ($engine.ProductState($Product) -ne 5) {throw 'Expected a registered fixture product'}
    $family=@($engine.RelatedProducts($setup.Channel))
    if ($family.Count -ne 1 -or $family[0] -ne $Product) {throw 'Fixture product family does not match'}
    $cached=$engine.ProductInfo($Product,'LocalPackage')
    $view=$engine.OpenDatabase($cached,0).OpenView('SELECT * FROM Property')
    $null=$view.Execute();$properties=@{}
    while($rec=$view.Fetch()){$properties[$rec.StringData(1)]=$rec.StringData(2)}
    $null=$view.Close()
    if($properties.ProductCode -ne $Product -or $properties.UpgradeCode -ne $setup.Channel) { throw 'Cached fixture MSI identity differs' }
    $location=$engine.ProductInfo($Product,'InstallLocation')
    if (!$location -and $AllowMissingLocation) {
        # The intentionally old fixture omits ARPINSTALLLOCATION, but its own
        # distinct registry key still proves the explicit disposable path.
        $custom=(Get-ItemProperty -LiteralPath "HKCU:\$($setup.Registry)" -Name InstallLocation).InstallLocation
        if (!$custom -or $custom.TrimEnd('\') -ne $testRoot.TrimEnd('\')) {throw 'Missing fixture-specific location proof'}
    } elseif (!$location -or $location.TrimEnd('\') -ne $testRoot.TrimEnd('\')) {throw 'Fixture registered to another directory'}
    return @{Location=$location;Version=$properties.FullVersion}
}
function Stop-FixtureRegistration {
    if (!$setup) {return}
    $engine=New-Object -ComObject WindowsInstaller.Installer
    foreach($product in $setup.Old,$setup.New) {
        if($engine.ProductState($product) -ne 5){continue}
        $null=Assert-FixtureRegistration $product -AllowMissingLocation
        $argsLine="/x $product /qn /norestart REBOOT=ReallySuppress MSIRESTARTMANAGERCONTROL=Disable"
        $p=Start-Process "$env:SystemRoot/System32/msiexec.exe" -ArgumentList $argsLine -WindowStyle Hidden -Wait -PassThru
        if($p.ExitCode){throw "Fixture uninstall failed $($p.ExitCode); no other product touched"}
        if($engine.ProductState($product) -eq 5){throw 'Fixture remained registered'}
    }
}
function Start-FixtureRegistration([IO.FileInfo]$Msi,[string]$Product,[switch]$AllowMissingLocation) {
    $null=Assert-FixturePath $Msi.FullName
    $null=Assert-FixturePath $testRoot
    $engine=New-Object -ComObject WindowsInstaller.Installer
    if($engine.ProductState($setup.Old) -eq 5 -or $engine.ProductState($setup.New) -eq 5 -or
        @($engine.RelatedProducts($setup.Channel)).Count){throw 'Unexpected existing fixture registration'}
    $argsLine='/i "{0}" INSTALLDIR="{1}" /qn /norestart REBOOT=ReallySuppress MSIRESTARTMANAGERCONTROL=Disable /L*v "{2}"' -f $Msi.FullName,$testRoot,"$testRoot/initial.log"
    $p=Start-Process "$env:SystemRoot/System32/msiexec.exe" -ArgumentList $argsLine -WindowStyle Hidden -Wait -PassThru
    if($p.ExitCode){throw "Fixture initial installation failed $($p.ExitCode)"}
    return Assert-FixtureRegistration $Product -AllowMissingLocation:$AllowMissingLocation
}

function New-NativeMsiHarness([string]$Name) {
    $dir=(New-Item -ItemType Directory -Path "$fixtureRoot/$Name").FullName
    $null=New-Item -ItemType Directory -Path "$dir/src"
    $source=[IO.File]::ReadAllText("$lightning/src/updates.rs")
    $start=$source.IndexOf('const MAX_VERSION_LEN:')
    $end=$source.IndexOf('/// Release tags may have one optional leading',$start)
    if($start -lt 0 -or $end -lt $start){throw 'Expected exact SemVer parser region'}
    $parser="use std::cmp::Ordering;"+[Environment]::NewLine+"use std::fmt;"+[Environment]::NewLine+$source.Substring($start,$end-$start)
    $native=[IO.File]::ReadAllText("$lightning/src/updates/msi.rs")
    $patched=$native.Replace('{52C0F4B2-ADCE-43EF-98FE-C90BE69F0194}',$setup.Channel)
    if($native -ceq $patched -or $patched.Contains('52C0F4B2-ADCE-43EF-98FE-C90BE69F0194')){throw 'Native harness did not isolate MSI family'}
    [IO.File]::WriteAllText("$dir/src/msi.rs",$patched)
    $entry=@'
mod msi;
fn main() -> anyhow::Result<()> {
    use anyhow::{Context, ensure};
    use std::{env,path::Path};
    let args: Vec<_> = env::args_os().skip(1).collect();
    ensure!(args.len() == 2 || args.len() == 5, "invalid fixture args");
    let root = std::path::PathBuf::from(env::var_os("QA_MSI_ROOT").context("missing fixture root")?).canonicalize()?;
    let target = Path::new(&args[1]);
    let target_canonical=target.canonicalize()?;
    ensure!(target.is_absolute() && target_canonical.starts_with(&root) && target.file_name().and_then(|v| v.to_str()) == Some("axiom-lightning.exe"), "refusing nonfixture target");
    if args[0] == "check" {
        ensure!(args.len()==2, "wrong check args");
        let product=msi::registered(&target)?.context("fixture not registered")?;
        println!("NATIVE registered {} {}",product.version,product.product_code);
        return Ok(());
    }
    ensure!(args[0]=="install" && args.len()==5, "wrong install args");
    let package=Path::new(&args[2]);
    let package_canonical=package.canonicalize()?;
    ensure!(package.is_absolute() && package_canonical.starts_with(&root), "refusing nonfixture MSI");
    let version=args[3].to_str().context("invalid version")?;
    let repair=args[4]=="repair";
    let identity=msi::validate_package(&package,version)?;
    println!("NATIVE candidate {} {}",version,identity.product_code);
    let state=msi::install(&target,&package,version,repair)?;
    println!("NATIVE MsiInstallProductW result {state:?}");
    ensure!(state==msi::InstallStatus::Installed,"fixture would require a restart");
    let installed=msi::registered(&target)?.context("fixture not registered after install")?;
    ensure!(installed.version==version && installed.product_code.eq_ignore_ascii_case(&identity.product_code),"registered candidate mismatch");
    println!("NATIVE registered {} {}",installed.version,installed.product_code);
    Ok(())
}
'@
    [IO.File]::WriteAllText("$dir/src/main.rs",$parser+$entry,[Text.UTF8Encoding]::new($false))
    @'
[package]
name = "lightning-msi-native-qa"
version = "0.1.0"
edition = "2024"
[dependencies]
anyhow = "=1.0.105"
windows = {version="=0.62.2",features=["Win32_Foundation","Win32_System_ApplicationInstallationAndServicing"]}
windows-core = "=0.62.2"
'@|Set-Content -LiteralPath "$dir/Cargo.toml" -Encoding utf8NoBOM
    cargo build --offline --manifest-path "$dir/Cargo.toml" --target-dir "$dir/build" | Out-Host
    if($LASTEXITCODE){throw 'Native MSI QA harness build failed'}
    return "$dir/build/debug/lightning-msi-native-qa.exe"
}

# A data-only upgrade/repair must not have MSI custom actions that execute the
# installed browser, an extension, or a profile-writing program. The only
# reviewed custom actions set installation directory properties (type 51).
function Confirm-DataOnlyFixtureMsi([IO.FileInfo]$Msi) {
    $null=Assert-FixturePath $Msi.FullName
    $engine=New-Object -ComObject WindowsInstaller.Installer
    $db=$engine.OpenDatabase($Msi.FullName,0)
    $view=$null
    try {
        $view=$db.OpenView('SELECT * FROM CustomAction')
        $null=$view.Execute()
        $actions=@(while($row=$view.Fetch()){
            "$($row.StringData(1))|$($row.IntegerData(2))|$($row.StringData(3))|$($row.StringData(4))"
        })
        $null=$view.Close()
        $expected=@('UsePriorFolder|51|INSTALLDIR|[PRIORFOLDER]','RecordFolder|51|ARPINSTALLLOCATION|[INSTALLDIR]')
        if ($actions.Count -ne $expected.Count -or (Compare-Object ($actions|Sort-Object) ($expected|Sort-Object))) {
            throw 'MSI contains an unreviewed or executable custom action'
        }
        $null=[Runtime.InteropServices.Marshal]::FinalReleaseComObject($view)
        $view=$db.OpenView('SELECT * FROM Registry')
        $null=$view.Execute()
        while($row=$view.Fetch()) {
            if ($row.IntegerData(2) -ne 1 -or $row.StringData(3) -cne $setup.Registry) {
                throw 'MSI writes outside the isolated installer registration key'
            }
        }
        $null=$view.Close()
    } finally {
        foreach($obj in $view,$db,$engine){if($obj){$null=[Runtime.InteropServices.Marshal]::FinalReleaseComObject($obj)}}
    }
}

function Confirm-NoFixtureActivation([string]$TargetExe,[string]$FixtureProfile,[string]$Sentinel) {
    $null=Assert-FixturePath $TargetExe
    $null=Assert-FixturePath $FixtureProfile
    $files=@(Get-ChildItem -LiteralPath $FixtureProfile -Force -Recurse)
    if ($files.Count -ne 1 -or $files[0].FullName -cne $Sentinel) {
        throw 'Synthetic profile gained data during MSI-only operation'
    }
    $running=@(Get-Process -Name 'axiom-lightning' -ErrorAction SilentlyContinue|Where-Object {
        try { $_.Path -and ([IO.Path]::GetFullPath($_.Path) -ieq [IO.Path]::GetFullPath($TargetExe)) } catch { $false }
    })
    if ($running.Count) { throw 'The isolated browser unexpectedly launched during the MSI-only operation' }
}
function Confirm-InstalledFiles([string]$Directory,$Descriptor) {
    $rootPath=Assert-FixturePath $Directory
    Confirm-LightningNoLink (Get-Item -LiteralPath $rootPath)
    foreach($entry in $Descriptor.Portable.Manifest.files){
        $file=Get-Item -LiteralPath (Join-Path $rootPath $entry.path) -Force
        $null=Assert-FixturePath $file.FullName
        Confirm-LightningNoLink $file
        if($file.Length -ne $entry.size -or (Get-FileHash -LiteralPath $file.FullName).Hash.ToLowerInvariant() -cne $entry.sha256){
            throw "Installed release file differs: $($entry.path)"
        }
    }
    $file=Get-Item -LiteralPath (Join-Path $rootPath 'release-manifest.json')
    Confirm-LightningNoLink $file
    Confirm-LightningSameBytes ([IO.File]::ReadAllBytes($file.FullName)) $Descriptor.Portable.Bytes 'Installed release manifest'
}
function Sign-FixtureSet($Descriptor,[string]$Directory,[string]$Version,$Key,$Public) {
    $domains=[ordered]@{
        'axiom-lightning.exe'='update-v1'
        "Axiom-Lightning-Setup-$Version-x64.msi"='msi-v1'
        "Axiom-Lightning-Update-$Version-x64.lpkg"='lpkg-v2'
        "Axiom-Lightning-Update-$Version-x64.manifest.json"='manifest-v2'
    }
    $null=Assert-FixturePath $Directory
    foreach($name in $domains.Keys){
        $path=Assert-FixturePath (Join-Path $Directory $name)
        $hash=[Security.Cryptography.IncrementalHash]::CreateHash([Security.Cryptography.HashAlgorithmName]::SHA256)
        try{
            $hash.AppendData([Text.Encoding]::ASCII.GetBytes('Axiom Lightning/windows-x64/'+$domains[$name]+[char]0+$Version+[char]0))
            $hash.AppendData([IO.File]::ReadAllBytes($path))
            $digest=$hash.GetHashAndReset()
        }finally{$hash.Dispose()}
        $format=[Security.Cryptography.DSASignatureFormat]::IeeeP1363FixedFieldConcatenation
        $signature=$Key.SignHash($digest,$format)
        if($signature.Length -ne 64 -or !$Public.VerifyHash($digest,$signature,$format)){throw 'Ephemeral fixture signing failed'}
        [IO.File]::WriteAllBytes($path+'.sig',$signature)
    }
    $null=Confirm-LightningReleaseDescriptor "$Directory/Axiom-Lightning-Update-$Version-x64.manifest.json" $Version
}
function Invoke-Native([string]$Exe,[string[]]$Arguments,[switch]$ExpectFailure) {
    $old=$env:QA_MSI_ROOT
    try {
        $env:QA_MSI_ROOT=$fixtureRoot
        $out=& $Exe @Arguments 2>&1 | Out-String
        $code=$LASTEXITCODE
        Write-Host $out.Trim()
        if($ExpectFailure) {
            if(!$code){throw 'Unexpected success from native MSI helper'}
        } elseif($code){throw "Native MSI helper failed ($code)"}
        return @{Code=$code;Output=$out}
    } finally { $env:QA_MSI_ROOT=$old }
}

try {
    if (!$SkipMissingLocation) {
        $testRoot=(New-Item -ItemType Directory -Path "$fixtureRoot/missing-location").FullName
        New-SetupFixture
        $oldArtifact=(New-Item -ItemType Directory -Path "$fixtureRoot/legacy-artifact").FullName
        $old=New-FixtureMsi '0.2.1' "$lightning/dist/0.2.1/axiom-lightning.exe" $setup.Old $oldArtifact -MissingLocation
        $harness=New-NativeMsiHarness 'native-missing'
        $reg=Start-FixtureRegistration $old $setup.Old -AllowMissingLocation
        if (!$reg.Location) {
            $check=Invoke-Native $harness @('check',"$testRoot/axiom-lightning.exe") -ExpectFailure
            if($check.Output -notmatch 'Не удалось однозначно определить каталог'){throw 'Missing-location error is not actionable'}
            Pass 'Missing Windows Installer location blocks ownership; actionable error, no updater installation'
        } else {
            $result.missing_location='Not reproduced: Windows Installer supplied an InstallLocation'
        }
        Stop-FixtureRegistration
        $script:setup=$null
    }

    $testRoot=(New-Item -ItemType Directory -Path "$fixtureRoot/Мои программы/Lightning QA").FullName
    New-SetupFixture
    $oldArtifact=(New-Item -ItemType Directory -Path "$fixtureRoot/previous-artifacts").FullName
    $newArtifact=(New-Item -ItemType Directory -Path "$fixtureRoot/candidate-artifacts").FullName
    $old=New-FixtureMsi $previousVersion "$lightning/dist/$previousVersion/axiom-lightning.exe" $setup.Old $oldArtifact
    $new=New-FixtureMsi $version "$dest/axiom-lightning.exe" $setup.New $newArtifact -BaseZip "$dest/Axiom-Lightning-Core-$version-win-x64.zip"
    $oldDescriptor=Confirm-LightningReleaseDescriptor "$oldArtifact/Axiom-Lightning-Update-$previousVersion-x64.manifest.json" $previousVersion
    $newDescriptor=Confirm-LightningReleaseDescriptor "$newArtifact/Axiom-Lightning-Update-$version-x64.manifest.json" $version
    $key=[Security.Cryptography.ECDsa]::Create([Security.Cryptography.ECCurve+NamedCurves]::nistP256)
    try {
        $public=[Security.Cryptography.ECDsa]::Create($key.ExportParameters($false))
        try{
            Sign-FixtureSet $oldDescriptor $oldArtifact $previousVersion $key $public
            Sign-FixtureSet $newDescriptor $newArtifact $version $key $public
        }finally{$public.Dispose()}
    }finally{$key.Dispose()}
    Pass 'Both synthetic release sets verified with one ephemeral key; previous MSI retained locally'
    Confirm-DataOnlyFixtureMsi $old
    Confirm-DataOnlyFixtureMsi $new
    Pass 'Both isolated MSIs contain only directory-property custom actions and synthetic installer registry keys'
    $harness=New-NativeMsiHarness 'native-current'
    $reg=Start-FixtureRegistration $old $setup.Old
    if($reg.Version -ne $previousVersion){throw 'Wrong old product version'}
    Confirm-InstalledFiles $testRoot $oldDescriptor
    Pass "Initial signed fixture registered at explicit Cyrillic install path; $($oldDescriptor.Portable.Manifest.files.Count) files verified"
    $profile=(New-Item -ItemType Directory -Path "$testRoot/profile").FullName
    $sentinel=Join-Path $profile 'user-sentinel.txt'
    [IO.File]::WriteAllText($sentinel,'synthetic user profile - preserve')
    $custom=Join-Path $testRoot 'sdk/user-local-plugin.json'
    [IO.File]::WriteAllText($custom,'{"test_only":true}')
    $sentinelHash=(Get-FileHash -LiteralPath $sentinel).Hash
    $customHash=(Get-FileHash -LiteralPath $custom).Hash
    $targetExe=Join-Path $testRoot 'axiom-lightning.exe'
    $null=Invoke-Native $harness @('check',$targetExe)
    $installed=Invoke-Native $harness @('install',$targetExe,$new.FullName,$version,'upgrade')
    if($installed.Output -notmatch 'MsiInstallProductW result Installed'){throw 'Native installer did not confirm actual successful transaction'}
    $result.native_calls++
    $after=Assert-FixtureRegistration $setup.New
    if($after.Version -ne $version){throw 'Registered candidate version mismatch'}
    Confirm-InstalledFiles $testRoot $newDescriptor
    foreach($entry in $oldDescriptor.Portable.Manifest.files){
        if($entry.path -cnotin @($newDescriptor.Portable.Manifest.files|ForEach-Object path) -and (Test-Path -LiteralPath (Join-Path $testRoot $entry.path))){
            throw "Obsolete managed file remains: $($entry.path)"
        }
    }
    if((Get-FileHash -LiteralPath $sentinel).Hash -ne $sentinelHash -or (Get-FileHash -LiteralPath $custom).Hash -ne $customHash){throw 'User fixture data changed'}
    Pass "Native MsiInstallProductW same numeric $previousVersion -> $version at same path; $($newDescriptor.Portable.Manifest.files.Count) hashes and synthetic user data verified"
    Confirm-NoFixtureActivation $targetExe $profile $sentinel
    $managedPaths=@($newDescriptor.Portable.Manifest.files|ForEach-Object path)
    $managedRelative=if('resources/adblock-dnr/extension/rules/allow.json' -cin $managedPaths){
        'resources/adblock-dnr/extension/rules/allow.json'
    }elseif('resources/adblock/easylist-lightning.txt' -cin $managedPaths){
        'resources/adblock/easylist-lightning.txt'
    }else{'README.md'}
    if ($version -eq '0.3.0-beta.5' -and $managedRelative -cne 'resources/adblock-dnr/extension/rules/allow.json') {
        throw 'Beta5 candidate is missing the mandatory DNR repair target'
    }
    if ($managedRelative -cnotin @($newDescriptor.Portable.Manifest.files|ForEach-Object path)) {
        throw 'Expected managed repair resource missing'
    }
    $managed=Join-Path $testRoot $managedRelative
    $null=Assert-FixturePath $managed
    [IO.File]::WriteAllText($managed,'synthetic corruption before explicit repair')
    $null=Invoke-Native $harness @('install',$targetExe,$new.FullName,$version,'upgrade') -ExpectFailure
    $repair=Invoke-Native $harness @('install',$targetExe,$new.FullName,$version,'repair')
    if($repair.Output -notmatch 'MsiInstallProductW result Installed'){throw 'Native repair did not complete'}
    $result.native_calls++
    Confirm-InstalledFiles $testRoot $newDescriptor
    if((Get-FileHash -LiteralPath $sentinel).Hash -ne $sentinelHash -or (Get-FileHash -LiteralPath $custom).Hash -ne $customHash){throw 'Repair changed synthetic user data'}
    Pass "Same-version installation requires explicit repair; native repair restores $managedRelative without modifying synthetic user data"
    Confirm-NoFixtureActivation $targetExe $profile $sentinel
    Pass 'MSI upgrade and repair did not launch the isolated browser or populate its synthetic profile'
    $null=Invoke-Native $harness @('install',$targetExe,$old.FullName,$previousVersion,'upgrade') -ExpectFailure
    $null=Assert-FixtureRegistration $setup.New
    Confirm-InstalledFiles $testRoot $newDescriptor
    Pass 'Automatic downgrade refused; candidate remains registered and verified'
    $result.status='passed'
} catch {
    $result.status='failed';$result.error=$_.Exception.Message
    throw
} finally {
    try { Stop-FixtureRegistration; Pass 'Only the exact isolated test product unregistered; artifacts retained' }
    catch { $result.cleanup_error=$_.Exception.Message; $result.status='failed'; Write-Error "Fixture cleanup requires attention: $_" -ErrorAction Continue }
    $result | ConvertTo-Json -Depth 8 | Set-Content -LiteralPath "$fixtureRoot/result.json" -Encoding utf8NoBOM
    Write-Output "Artifacts: $fixtureRoot"
    if($result.cleanup_error){throw $result.cleanup_error}
}
