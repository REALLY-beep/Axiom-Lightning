# Disposable channel only. Never invoke shipping MSI packages in this fixture.
function New-SetupFixture {
    $id=[Guid]::NewGuid().ToString('N')
    $script:setup=[ordered]@{
        Channel=[Guid]::NewGuid().ToString('B').ToUpperInvariant()
        Old=[Guid]::NewGuid().ToString('B').ToUpperInvariant()
        New=[Guid]::NewGuid().ToString('B').ToUpperInvariant()
        Registry="Software\LightningUpgradeTest-$id\Installer"
        Root=(New-Item -ItemType Directory -Path "$testRoot/setup").FullName
    }
    $null=New-Item -ItemType Directory -Path "$($setup.Root)/installer"
    Copy-Item -LiteralPath "$lightning/installer/ui.ps1","$lightning/installer/package-format.ps1" -Destination "$($setup.Root)/installer"
    $setup.Channel | Out-Null
}

function Set-FixtureChannel([string]$file,[string]$target) {
    $src=[IO.File]::ReadAllText($file)
    $new=$src.Replace('{52C0F4B2-ADCE-43EF-98FE-C90BE69F0194}',$setup.Channel)
    if ($src -ceq $new) {throw 'Missing channel marker'}
    [IO.File]::WriteAllText($target,$new)
}

function New-FixtureMsi([string]$version,[string]$exe,[string]$product,[string]$destination,[string]$BaseZip,[switch]$MissingLocation) {
    . "$lightning/installer/package-format.ps1"
    if (!$setup -or $product -notin $setup.Old,$setup.New -or
        $setup.Channel -eq '{52C0F4B2-ADCE-43EF-98FE-C90BE69F0194}') { throw 'Unsafe test MSI identity' }
    if ($product -eq $setup.New -and $MissingLocation) { throw 'Only the old fixture may omit location registration' }
    $pkg=Join-Path $setup.Root "$version-$([Guid]::NewGuid().ToString('N'))"
    $null=New-Item -ItemType Directory -Path $pkg
    $archive="$pkg/Axiom-Lightning-Core-$version-win-x64.zip"
    $bundle="$pkg/content/Axiom-Lightning"
    $legacy=$version -eq '0.2.1'
    if (!$BaseZip) {
        $baseVersion=if($legacy){'0.2.1'}else{$version}
        $BaseZip="$lightning/dist/$baseVersion/Axiom-Lightning-Core-$baseVersion-win-x64.zip"
    }
    [IO.Compression.ZipFile]::ExtractToDirectory((Get-Item -LiteralPath $BaseZip).FullName,"$pkg/content")
    Copy-Item -LiteralPath $exe -Destination "$bundle/axiom-lightning.exe" -Force
    Copy-Item -LiteralPath $exe -Destination "$pkg/axiom-lightning.exe"
    if ($product -eq $setup.New) {
        Copy-Item -LiteralPath "$lightning/plugins/lightning-adblock.json" -Destination "$bundle/plugins" -Force
        Copy-Item -LiteralPath "$lightning/sdk/plugin-template.json" -Destination "$bundle/sdk" -Force
    }
    if (!$legacy) {
        # Candidate/test key may have changed the executable relative to the ZIP.
        # Replace only the old manifest inside this brand-new fixture tree.
        $manifest=Join-Path $bundle 'release-manifest.json'
        if (Test-Path -LiteralPath $manifest) {
            if ([IO.Path]::GetFullPath($manifest) -ne [IO.Path]::GetFullPath("$pkg/content/Axiom-Lightning/release-manifest.json")) {
                throw 'Unexpected fixture manifest path'
            }
            Remove-Item -LiteralPath $manifest
        }
        $null=New-LightningInstallManifest $bundle $version
        $null=New-LightningPortablePackage $bundle $version "$pkg/Axiom-Lightning-Update-$version-x64.lpkg"
    }
    [IO.Compression.ZipFile]::CreateFromDirectory("$pkg/content",$archive)
    $scriptFile=Join-Path $setup.Root installer/build.ps1
    Set-FixtureChannel "$lightning/installer/build.ps1" $scriptFile
    # The installer script reads the release version from Cargo.toml next to installer/.
    ('version = "'+$version+'"') | Set-Content -LiteralPath (Join-Path $setup.Root 'Cargo.toml') -Encoding ascii
    $src=[IO.File]::ReadAllText($scriptFile).
        Replace('52C0F4B2.ADCE.43EF.98FE.C90BE69F0194',$setup.Channel).
        Replace('Software\Axiom Lightning\Installer',$setup.Registry).
        Replace('StartMenu|ProgramMenuFolder|Axiom Lightning','StartMenu|INSTALLDIR|QA Start').
        Replace('Desktop|DesktopFolder|Axiom Lightning','Desktop|INSTALLDIR|QA Desktop')
    if ($src -match '52C0F4B2|787D9006|StartMenu\|ProgramMenuFolder|Desktop\|DesktopFolder' -or
        !$src.Contains($setup.Registry) -or !$src.Contains($setup.Channel)) {
        throw 'Refusing to run an unisolated installer'
    }
    if ($MissingLocation) {
        # Emulate registration made by older MSI without ARPINSTALLLOCATION.
        # The actual test install still has its own explicit INSTALLDIR.
        $src=$src.Replace(", 'RecordFolder||1050'",'')
        $fixtureUi=Join-Path $setup.Root 'installer/ui.ps1'
        $ui=[IO.File]::ReadAllText("$lightning/installer/ui.ps1").Replace(", 'RecordFolder||1050'",'')
        [IO.File]::WriteAllText($fixtureUi,$ui)
    } else {
        Copy-Item -LiteralPath "$lightning/installer/ui.ps1" -Destination "$($setup.Root)/installer/ui.ps1" -Force
    }
    [IO.File]::WriteAllText($scriptFile,$src)
    $arguments=@('-NoProfile','-File',$scriptFile,'-Destination',$pkg,'-ProductCode',$product)
    if ($legacy) { $arguments+='-LegacyFixture' }
    pwsh @arguments | Out-Host
    if ($LASTEXITCODE) {throw 'Test MSI build failed'}
    $file=Get-Item "$pkg/Axiom-Lightning-Setup-$version-x64.msi"
    $engine=New-Object -ComObject WindowsInstaller.Installer
    $db=$engine.OpenDatabase($file.FullName,0)
    $view=$db.OpenView('SELECT * FROM Property')
    $null=$view.Execute()
    $props=@{}
    while ($item=$view.Fetch()){$props[$item.StringData(1)]=$item.StringData(2)}
    if ($props.ProductCode -ne $product -or $props.UpgradeCode -ne $setup.Channel) {throw 'Test channel mismatch'}
    $null=$view.Close()
    $view=$db.OpenView('SELECT * FROM Registry')
    $null=$view.Execute()
    while($item=$view.Fetch()){if($item.StringData(3) -ne $setup.Registry){throw 'Test MSI contains an unexpected registry key'}}
    $null=$view.Close()
    $view=$db.OpenView('SELECT * FROM RegLocator')
    $null=$view.Execute()
    while($item=$view.Fetch()){if($item.StringData(3) -ne $setup.Registry){throw 'Test MSI reads an unexpected registry key'}}
    $null=$view.Close()
    $view=$db.OpenView('SELECT * FROM Shortcut')
    $null=$view.Execute()
    while($item=$view.Fetch()){if($item.StringData(2) -ne 'INSTALLDIR'){throw 'Test MSI writes a personal desktop/menu shortcut'}}
    $null=$view.Close()
    foreach($com in $view,$db,$engine){if($com){$null=[Runtime.InteropServices.Marshal]::FinalReleaseComObject($com)}}
    if (!$legacy) {
        foreach($name in "Axiom-Lightning-Update-$version-x64.lpkg","Axiom-Lightning-Update-$version-x64.manifest.json",'axiom-lightning.exe') {
            Copy-Item -LiteralPath "$pkg/$name" -Destination "$destination/$name"
        }
    }
    Copy-Item -LiteralPath $file.FullName -Destination $destination -PassThru
}

function Install-OldFixture {
    $pkg=New-FixtureMsi '0.2.1' $script:exe $setup.Old $setup.Root
    $engine=New-Object -ComObject WindowsInstaller.Installer
    if ($engine.ProductState($setup.Old) -eq 5 -or @($engine.RelatedProducts($setup.Channel)).Count) {
        throw 'Unexpected existing fixture registration'
    }
    $argsLine='/i "{0}" INSTALLDIR="{1}" /qn /norestart /L*v "{2}"' -f $pkg.FullName,$testRoot,"$testRoot/initial.log"
    $process=Start-Process "$env:SystemRoot/System32/msiexec.exe" -ArgumentList $argsLine -WindowStyle Hidden -Wait -PassThru
    if ($process.ExitCode){throw "Test install failed $($process.ExitCode)"}
    if ($engine.ProductState($setup.Old) -ne 5 -or
        $engine.ProductInfo($setup.Old,'InstallLocation').TrimEnd('\') -ne $testRoot.TrimEnd('\')) {
        throw 'Wrong fixture registration'
    }
}

function Remove-FixtureProducts {
    if (!$script:setup){return}
    $engine=New-Object -ComObject WindowsInstaller.Installer
    foreach ($product in $setup.New,$setup.Old) {
        if ($engine.ProductState($product) -ne 5){continue}
        if ($engine.ProductInfo($product,'InstallLocation').TrimEnd('\') -ne $testRoot.TrimEnd('\')) {throw 'Wrong fixture directory'}
        $proc=Start-Process "$env:SystemRoot/System32/msiexec.exe" -WindowStyle Hidden -ArgumentList "/x $product /qn /norestart" -Wait -PassThru
        if ($proc.ExitCode){throw "Uninstall failed $($proc.ExitCode)"}
    }
}
