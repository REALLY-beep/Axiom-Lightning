# Disposable channel only. Do not invoke official MSI packages here.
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
    Copy-Item -LiteralPath "$lightning/installer/ui.ps1" -Destination "$($setup.Root)/installer"
}

function Set-FixtureChannel([string]$file,[string]$target) {
    $src=[IO.File]::ReadAllText($file)
    $new=$src.Replace('{52C0F4B2-ADCE-43EF-98FE-C90BE69F0194}',$setup.Channel)
    if ($src -ceq $new) {throw 'Missing channel marker'}
    [IO.File]::WriteAllText($target,$new)
}

function New-FixtureMsi([string]$version,[string]$exe,[string]$product,[string]$destination) {
    $pkg=Join-Path $setup.Root $version
    $null=New-Item -ItemType Directory -Path $pkg
    $archive="$pkg/Axiom-Lightning-Core-$version-win-x64.zip"
    $bundle="$pkg/content/Axiom-Lightning"
    # Use the release structure with isolated identifiers, never the user's MSI.
    $zip="$lightning/dist/0.2.1/Axiom-Lightning-Core-0.2.1-win-x64.zip"
    [IO.Compression.ZipFile]::ExtractToDirectory($zip,"$pkg/content")
    Copy-Item -LiteralPath $exe -Destination "$bundle/axiom-lightning.exe" -Force
    if ($product -eq $setup.New) {
        Copy-Item -LiteralPath "$lightning/plugins/lightning-adblock.json" -Destination "$bundle/plugins" -Force
        Copy-Item -LiteralPath "$lightning/sdk/plugin-template.json" -Destination "$bundle/sdk" -Force
    }
    [IO.Compression.ZipFile]::CreateFromDirectory("$pkg/content",$archive)
    $scriptFile=Join-Path $setup.Root installer/build.ps1
    Set-FixtureChannel "$lightning/installer/build.ps1" $scriptFile
    # The installer script reads the release version from Cargo.toml next to installer/.
    "version = `"$version`"" | Set-Content -LiteralPath (Join-Path $setup.Root 'Cargo.toml') -Encoding ascii
    $src=[IO.File]::ReadAllText($scriptFile).
        Replace('52C0F4B2.ADCE.43EF.98FE.C90BE69F0194',$setup.Channel).
        Replace('Software\Axiom Lightning\Installer',$setup.Registry).
        Replace('StartMenu|ProgramMenuFolder|Axiom Lightning','StartMenu|INSTALLDIR|QA Start').
        Replace('Desktop|DesktopFolder|Axiom Lightning','Desktop|INSTALLDIR|QA Desktop')
    if ($src -match '52C0F4B2|787D9006|StartMenu\|ProgramMenuFolder|Desktop\|DesktopFolder' -or
        !$src.Contains($setup.Registry) -or !$src.Contains($setup.Channel)) {
        throw 'Refusing to run an unisolated installer'
    }
    [IO.File]::WriteAllText($scriptFile,$src)
    pwsh -NoProfile -File $scriptFile -Destination $pkg -ProductCode $product | Out-Host
    if ($LASTEXITCODE) {throw 'Test MSI build failed'}
    $file=Get-Item "$pkg/Axiom-Lightning-Setup-$version-x64.msi"
    $db=(New-Object -ComObject WindowsInstaller.Installer).OpenDatabase($file.FullName,0)
    $view=$db.OpenView('SELECT * FROM Property')
    $null=$view.Execute()
    $props=@{}
    while ($item=$view.Fetch()){$props[$item.StringData(1)]=$item.StringData(2)}
    if ($props.ProductCode -ne $product -or $props.UpgradeCode -ne $setup.Channel) {throw 'Test channel mismatch'}
    $null=$view.Close()
    Copy-Item -LiteralPath $file.FullName -Destination $destination -PassThru
}

function Install-OldFixture {
    $pkg=New-FixtureMsi '0.2.1' $script:exe $setup.Old $setup.Root
    $argsLine='/i "{0}" INSTALLDIR="{1}" /qn /norestart /L*v "{2}"' -f $pkg.FullName,$testRoot,"$testRoot/initial.log"
    $process=Start-Process "$env:SystemRoot/System32/msiexec.exe" -ArgumentList $argsLine -WindowStyle Hidden -Wait -PassThru
    if ($process.ExitCode){throw "Test install failed $($process.ExitCode)"}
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
