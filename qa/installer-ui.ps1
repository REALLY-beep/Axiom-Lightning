#requires -Version 7.4
# Exercise the shipping MSI dialog through Windows Installer without ever
# invoking INSTALL, ExecuteAction or any operation that registers a product.
param([Parameter(Mandatory)][string]$Destination, [string]$TestFolder,
      [switch]$OpenDialog, [string]$ResultFile)
$ErrorActionPreference='Stop'
$root=Split-Path -Parent $PSScriptRoot
$version=@(Get-Content -LiteralPath "$root/Cargo.toml" -TotalCount 8 |
    Select-String -Pattern '^version = "([0-9]+\.[0-9]+\.[0-9]+(?:-[0-9A-Za-z.-]+)?)"$')[0].Matches[0].Groups[1].Value
if(!$version){throw 'Cannot read the release version from Cargo.toml'}
$msi=(Get-Item -LiteralPath "$Destination/Axiom-Lightning-Setup-$version-x64.msi").FullName
if ($OpenDialog) {
    trap { [Console]::Error.WriteLine($_.InvocationInfo.PositionMessage); break }
    $engine=New-Object -ComObject WindowsInstaller.Installer
    $engine.UILevel=5
    $session=$engine.OpenPackage($msi,1)
    # Run the real pre-dialog lookup before checking the default location.
    # Clear its result to make this particular test independent of prior installs.
    $engine.UILevel=2
    if ($session.DoAction('AppSearch') -ne 1) { throw 'AppSearch failed before FolderDlg' }
    $session.Property('PRIORFOLDER')=''
    $engine.UILevel=5
    foreach($step in 'CostInitialize','FileCost','CostFinalize') {
        $status=$session.DoAction($step)
        if($status -ne 1){ throw "$step failed with status $status" }
    }
    $start=$session.TargetPath('INSTALLDIR')
    $status=$session.DoAction('FolderDlg')
    if ($status -ne 1) { throw "FolderDlg returned $status" }
    $db=$engine.OpenDatabase($msi,0)
    $rows=$db.OpenView('SELECT * FROM Directory')
    $rows.Execute()
    $paths=@{}
    while($rec=$rows.Fetch()) {
        if($rec.StringData(2) -eq 'INSTALLDIR') {
            $paths[$rec.StringData(3)]=$session.TargetPath($rec.StringData(1))
        }
    }
    $rows.Close()
    $view=$db.OpenView('SELECT * FROM Shortcut')
    $view.Execute()
    $shortcuts=@{}
    while($rec=$view.Fetch()) {
        $field=$engine.CreateRecord(0)
        $field.StringData(0)=$rec.StringData(5)
        $shortcuts[$rec.StringData(1)]=$session.FormatRecord($field)
    }
    $view.Close()
    @{start=$start; selected=$session.TargetPath('INSTALLDIR'); paths=$paths; shortcuts=$shortcuts} |
        ConvertTo-Json -Depth 4 | Set-Content -LiteralPath $ResultFile -Encoding utf8NoBOM
    return
}
$probeDir=(New-Item -Path "$root/target/folder-test-$([Guid]::NewGuid().ToString('N'))" -ItemType Directory).FullName
if(!$TestFolder){ $TestFolder=Join-Path $probeDir 'Мои программы\Axiom Lightning' }
if(![IO.Path]::IsPathFullyQualified($TestFolder)){throw 'TestFolder must be absolute'}
$ResultFile="$probeDir/chosen.json"
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes, System.Drawing.Common
Add-Type -Path "$PSScriptRoot/Window.cs"
$script:resultDirectory=$probeDir
$smoke=[System.Management.Automation.Language.Parser]::ParseFile("$PSScriptRoot/smoke.ps1",[ref]$null,[ref]$null)
$defs=@($smoke.EndBlock.Statements|Where-Object{ $_ -is [System.Management.Automation.Language.FunctionDefinitionAst] -and $_.Name -in 'Find','Snapshot','Await' })
. ([scriptblock]::Create(($defs.Extent.Text -join [Environment]::NewLine)))
$scope=[System.Windows.Automation.TreeScope]::Descendants
$value=[System.Windows.Automation.ValuePattern]::Pattern
$invoke=[System.Windows.Automation.InvokePattern]::Pattern
function Find-SetupDialog([string]$name) {
    $top=[System.Windows.Automation.AutomationElement]::RootElement
    $pidMatch=[System.Windows.Automation.PropertyCondition]::new([System.Windows.Automation.AutomationElement]::ProcessIdProperty,$script:browser.Id)
    $items=$top.FindAll([System.Windows.Automation.TreeScope]::Children,$pidMatch)
    foreach($item in $items) {
        if ($item.Current.Name -eq $name) { return $item }
        $dialog=Find -within $item -name $name -kind Window
        if ($dialog) { return $dialog }
    }
}
function Open-SetupDialog([string]$title) {
    $script:window=Await $title {
        if ($script:browser.HasExited) { throw "Dialog process exited $($script:browser.ExitCode)" }
        Find-SetupDialog $title
    }
    $script:handle=[IntPtr]$script:window.Current.NativeWindowHandle
}
function Invoke-SetupButton([string]$name) {
    $button=Find -within $script:window -name $name -kind Button
    if(!$button){throw "Missing button $name"}
    $button.GetCurrentPattern($invoke).Invoke()
}
function Setup-PathField {
    $field=Await 'editable path' { Find -within $script:window -kind Edit }
    if(!$field){throw 'Missing folder control'}
    $field.GetCurrentPattern($value)
}
$info=[Diagnostics.ProcessStartInfo]::new((Get-Command pwsh).Source)
$info.CreateNoWindow=$true
$info.UseShellExecute=$false
$info.RedirectStandardError=$true
foreach($s in '-NoProfile','-STA','-File',$PSCommandPath,'-OpenDialog','-Destination',$Destination,'-ResultFile',$ResultFile) { $info.ArgumentList.Add($s) }
$script:browser=[Diagnostics.Process]::Start($info)
$stderr=$script:browser.StandardError.ReadToEndAsync()
Write-Output "Artifacts: $probeDir"
try {
    $first='Установка Axiom Lightning'
    $browse='Выбор папки для Axiom Lightning'
    Open-SetupDialog $first
    $initial=(Setup-PathField).Current.Value
    if (!$initial.TrimEnd('\').EndsWith('\Programs\Axiom Lightning')) { throw 'Wrong default location' }
    Invoke-SetupButton 'Обзор...'
    Open-SetupDialog $browse
    (Setup-PathField).SetValue($TestFolder)
    Invoke-SetupButton 'Отмена'
    Open-SetupDialog $first
    if ((Setup-PathField).Current.Value -ne $initial) { throw 'Cancel changed the path' }
    Write-Output 'PASS Default location and cancelled folder selection'
    Invoke-SetupButton 'Обзор...'
    Open-SetupDialog $browse
    (Setup-PathField).SetValue($TestFolder)
    Invoke-SetupButton 'Выбрать папку'
    Open-SetupDialog $first
    $null=Await 'chosen path in the parent dialog' { (Setup-PathField).Current.Value.TrimEnd('\') -eq $TestFolder.TrimEnd('\') }
    $typed=$TestFolder.TrimEnd('\') + ' Test'
    (Setup-PathField).SetValue($typed)
    Invoke-SetupButton 'Обзор...'
    Open-SetupDialog $browse
    if((Setup-PathField).Current.Value.TrimEnd('\') -ne $typed) {throw 'Typed location ignored'}
    Invoke-SetupButton 'Отмена'
    Open-SetupDialog $first
    (Setup-PathField).SetValue($TestFolder)
    Write-Output 'PASS Direct path entry is reflected in the folder picker'
    Snapshot 'folder'
    Invoke-SetupButton 'Установить'
    if(!$script:browser.WaitForExit(8000) -or $script:browser.ExitCode -ne 0){throw 'Dialog test failed'}
    $actual=Get-Content -Raw $ResultFile|ConvertFrom-Json -AsHashtable
    if($actual.selected.TrimEnd('\') -ne $TestFolder.TrimEnd('\')) {throw 'Wrong final folder'}
    foreach($key in 'plugins','sdk','licenses') {
        if($actual.paths[$key].TrimEnd('\') -ne (Join-Path $TestFolder $key)){throw "Wrong subdirectory $key"}
    }
    foreach($key in 'StartMenu','Desktop'){
        if($actual.shortcuts[$key] -ne (Join-Path $TestFolder 'axiom-lightning.exe')) {throw "Wrong shortcut $key"}
    }
    Write-Output 'PASS Cyrillic folder, bundled files and both shortcuts resolve under the selected path'

    # The execute sequence re-costs the program using the public INSTALLDIR.
    # Test this boundary in a second session. Administrative extraction (/a)
    # always builds a source tree under TARGETDIR and cannot test this.
    $engine=New-Object -ComObject WindowsInstaller.Installer
    $engine.UILevel=2
    $verify=$engine.OpenPackage($msi,1)
    $verify.Property('PRIORFOLDER')=$TestFolder.TrimEnd('\')+' Previous'
    if($verify.DoAction('UsePriorFolder') -ne 1 -or $verify.Property('INSTALLDIR') -ne $verify.Property('PRIORFOLDER')){
        throw 'Failed to initialize the previous folder'
    }
    $verify.Property('INSTALLDIR')=$actual.selected
    foreach ($step in 'CostInitialize','FileCost','CostFinalize','RecordFolder') {
        if($verify.DoAction($step) -ne 1){throw "Failed to resolve $step"}
    }
    if($verify.TargetPath('INSTALLDIR') -ne $actual.selected -or $verify.Property('ARPINSTALLLOCATION') -ne $actual.selected){
        throw 'Installer changed the folder during costing'
    }
    Write-Output 'PASS The selected path survives a fresh costing session and overrides a previous location'
} catch {
    if($script:window -and !$script:browser.HasExited){ try{Snapshot 'failure'}catch{} }
    throw
} finally {
    if(!$script:browser.HasExited){$script:browser.Kill($true)}
    $script:browser.WaitForExit()
    $errorText=$stderr.GetAwaiter().GetResult()
    if($errorText){ $errorText|Set-Content "$probeDir/stderr.log"; Write-Warning $errorText }
}
