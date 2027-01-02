#requires -Version 7.2
<#
Synthetic v2 -> v2 portable upgrade, using two copied source trees and
one ephemeral P-256 key. Only the fixture transport and old Cargo package
version differ from the checked-out code. No public network, publisher
credentials, registered install, or real browser profile are used.

  pwsh -File qa/update-v2-portable.ps1 -Prepare
  pwsh -STA -File qa/update-v2-portable.ps1 -RunPrepared <fixtureDirectory>

Prepare is safe without native UI focus; run requires exclusive native QA.
#>
[CmdletBinding(DefaultParameterSetName='Prepare')]
param(
    [Parameter(ParameterSetName='Prepare')][switch]$Prepare,
    [Parameter(ParameterSetName='Prepare')][string]$ReuseBuildCache,
    [Parameter(Mandatory,ParameterSetName='Run')][string]$RunPrepared
)
$ErrorActionPreference='Stop'
$repo=(Get-Item -LiteralPath (Split-Path -Parent $PSScriptRoot)).FullName
$target=(Get-Item -LiteralPath "$repo/target").FullName
# Synthetic source snapshots, not published Beta binaries. A fresh test key
# and loopback transport are used. This does not verify GitHub or production signing.
$newVersion=@(Get-Content -LiteralPath "$repo/Cargo.toml" -TotalCount 8|Select-String -Pattern '^version = "([^"]+)"$')[0].Matches[0].Groups[1].Value
$oldVersion=switch ($newVersion) {
    '0.3.0-beta.2' { '0.3.0-beta.1' }
    '0.3.0-beta.6' { '0.3.0-beta.5' }
    default { throw 'Unsupported synthetic version pair' }
}
function Hash([string]$Path) { (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash.ToLowerInvariant() }
function SaveJson([string]$Path,$Object) {
    [IO.File]::WriteAllText($Path, ($Object|ConvertTo-Json -Depth 12), [Text.UTF8Encoding]::new($false))
}
function ConfirmFixture([string]$Path) {
    $dir=(Get-Item -LiteralPath $Path).FullName
    if (![IO.Directory]::Exists($dir) -or
        !([IO.Path]::GetDirectoryName($dir).Equals($target,[StringComparison]::OrdinalIgnoreCase)) -or
        ([IO.Path]::GetFileName($dir) -cnotmatch '^portable-v2-[0-9a-f]{32}$') -or
        ((Get-Item -LiteralPath $dir).Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        throw 'Not a disposable portable fixture under this checkout target/'
    }
    $dir
}
function NewHttpAdapter([string]$Source) {
    $file=Join-Path $Source 'src/updates/http.rs'
    $before=Hash $file
    # Local TCP transport only in the copied fixtures. Never consult the user's
    # browser, external GitHub/network, or proxy configuration.
    $adapter=@'
pub(super) fn get(path: &str, limit: usize, api: bool) -> anyhow::Result<Option<Vec<u8>>> {
    use std::{io::{BufRead, BufReader, Read, Write}, net::{SocketAddr, TcpStream}, time::Duration};
    let port: u16 = std::env::var("LIGHTNING_FIXTURE_PORT")?.parse()?;
    anyhow::ensure!(port != 0, "No loopback fixture");
    anyhow::ensure!(!path.contains(['\r', '\n', ' ']), "Unexpected test path");
    let addr = SocketAddr::from(([127,0,0,1], port));
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_secs(3))?;
    stream.set_read_timeout(Some(Duration::from_secs(10)))?;
    stream.set_write_timeout(Some(Duration::from_secs(10)))?;
    write!(stream, "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n")?;
    stream.flush()?;
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    reader.read_line(&mut line)?;
    let code: u16 = line.split_ascii_whitespace().nth(1).ok_or_else(|| anyhow::anyhow!("No fixture status"))?.parse()?;
    if code == 404 {
        if api { return Ok(None); }
        anyhow::bail!("GitHub HTTP 404");
    }
    anyhow::ensure!(code == 200, "Loopback HTTP {code}");
    let mut len = None;
    for _ in 0..32 {
        line.clear();
        anyhow::ensure!(reader.read_line(&mut line)? > 0 && line.len() <= 1024, "Malformed local response");
        if line == "\r\n" { break; }
        if let Some(raw) = line.strip_prefix("Content-Length: ") {
            len = Some(raw.trim().parse::<usize>()?);
        }
    }
    let len = len.ok_or_else(|| anyhow::anyhow!("No fixture content length"))?;
    anyhow::ensure!(len <= limit, "Local fixture response exceeds bound");
    let mut bytes = vec![0; len];
    reader.read_exact(&mut bytes)?;
    Ok(Some(bytes))
}
'@
    [IO.File]::WriteAllText($file,$adapter+[Environment]::NewLine,[Text.UTF8Encoding]::new($false))
    @{before=$before;after=(Hash $file)}
}
function BuildFixture([string]$Source,[string]$BuildTarget,[string]$PublicKey) {
    $previous=$env:LIGHTNING_UPDATE_PUBLIC_KEY
    $oldJobs=$env:CARGO_BUILD_JOBS
    Push-Location -LiteralPath $Source
    try {
        $env:LIGHTNING_UPDATE_PUBLIC_KEY=$PublicKey
        $env:CARGO_BUILD_JOBS='2'
        cargo build --release --locked --offline --features adblock --target-dir $BuildTarget | Out-Host
        if ($LASTEXITCODE) {throw 'Isolated fixture compile failed'}
    } finally {
        $env:LIGHTNING_UPDATE_PUBLIC_KEY=$previous
        $env:CARGO_BUILD_JOBS=$oldJobs
        Pop-Location
    }
    Get-Item -LiteralPath "$BuildTarget/release/axiom-lightning.exe"
}
function SignFixtureAsset([Security.Cryptography.ECDsa]$Key,[string]$Path,[string]$Domain) {
    $hash=[Security.Cryptography.IncrementalHash]::CreateHash([Security.Cryptography.HashAlgorithmName]::SHA256)
    try {
        $hash.AppendData([Text.Encoding]::ASCII.GetBytes("Axiom Lightning/windows-x64/$Domain`0$newVersion`0"))
        $hash.AppendData([IO.File]::ReadAllBytes($Path))
        $digest=$hash.GetHashAndReset()
    } finally { $hash.Dispose() }
    $format=[Security.Cryptography.DSASignatureFormat]::IeeeP1363FixedFieldConcatenation
    $sig=$Key.SignHash($digest,$format)
    if ($sig.Length -ne 64 -or !$Key.VerifyHash($digest,$sig,$format)) {throw 'Ephemeral signature self-check failed'}
    $out=[IO.File]::Open($Path+'.sig',[IO.FileMode]::CreateNew,[IO.FileAccess]::Write,[IO.FileShare]::None)
    try { $out.Write($sig); $out.Flush($true) } finally { $out.Dispose() }
}
function CopyCandidate([string]$newSource) {
    # Copy only build inputs, docs and packaging scripts; ignore personal data,
    # outputs, repository metadata, signing keys and intermediate QA results.
    foreach ($item in '.cargo','Cargo.toml','Cargo.lock','build.rs','src','ui','sdk','plugins','resources','tests','installer','LICENSE','README.md','AGENT.md','THIRD_PARTY.md','SECURITY.md','TOOLS.md','ADBLOCK.md','DEPENDENCIES.md','QA.md','CONTRACT.md','UPDATES.md','ROADMAP.md','BUGS.md','sign-release.ps1','package.ps1','install-local.ps1','.gitignore') {
        Copy-Item -LiteralPath "$repo/$item" -Destination $newSource -Recurse
    }
    foreach ($folder in 'qa','bench') {
        $null=New-Item -ItemType Directory -Path "$newSource/$folder"
        Get-ChildItem -LiteralPath "$repo/$folder" -File | Where-Object Extension -In '.cs','.ps1','.py','.md','.js','.cjs' | Copy-Item -Destination "$newSource/$folder"
    }
    if ((Get-Content -LiteralPath "$newSource/Cargo.toml" -TotalCount 5) -cnotcontains "version = `"$newVersion`"") {throw 'Wrong new beta version'}
    NewHttpAdapter $newSource

}
if ($PSCmdlet.ParameterSetName -eq 'Prepare') {
    $fixture=ConfirmFixture ((New-Item -ItemType Directory -Path "$target/portable-v2-$([Guid]::NewGuid().ToString('N'))").FullName)
    $oldSource="$fixture/old-source"; $newSource="$fixture/new-source"
    $null=New-Item -ItemType Directory -Path $oldSource,$newSource
    # Snapshot once, then copy snapshot to create the synthetic prior version.
    foreach ($item in '.cargo','Cargo.toml','Cargo.lock','build.rs','src','ui','sdk','plugins','resources','tests','installer','LICENSE','README.md','AGENT.md','THIRD_PARTY.md','SECURITY.md','TOOLS.md','ADBLOCK.md','DEPENDENCIES.md','QA.md','CONTRACT.md','UPDATES.md','ROADMAP.md','BUGS.md','sign-release.ps1','package.ps1','install-local.ps1','.gitignore') {
        Copy-Item -LiteralPath "$repo/$item" -Destination $newSource -Recurse
    }
    foreach ($folder in 'qa','bench') {
        $null=New-Item -ItemType Directory -Path "$newSource/$folder"
        Get-ChildItem -LiteralPath "$repo/$folder" -File | Where-Object Extension -In '.cs','.ps1','.py','.md','.js','.cjs' | Copy-Item -Destination "$newSource/$folder"
    }
    if ((Get-Content -LiteralPath "$newSource/Cargo.toml" -TotalCount 5) -cnotcontains ('version = "'+$newVersion+'"')) {throw 'Wrong new beta version'}
    Get-ChildItem -LiteralPath $newSource -Force | Copy-Item -Destination $oldSource -Recurse
    foreach ($file in 'Cargo.toml','Cargo.lock') {
        $path=Join-Path $oldSource $file
        $text=[IO.File]::ReadAllText($path)
        $from='version = "'+$newVersion+'"'
        if (!$text.Contains($from)){throw "No new version in $file"}
        [IO.File]::WriteAllText($path,$text.Replace($from,('version = "'+$oldVersion+'"')),[Text.UTF8Encoding]::new($false))
    }
    [IO.File]::AppendAllText("$oldSource/README.md",[Environment]::NewLine+'SYNTHETIC OLD RELEASE')
    $oldAdapter=NewHttpAdapter $oldSource
    $newAdapter=NewHttpAdapter $newSource
    $key=[Security.Cryptography.ECDsa]::Create([Security.Cryptography.ECCurve+NamedCurves]::nistP256)
    try {
        $public=$key.ExportParameters($false)
        $publicKey=[Convert]::ToHexString([byte[]]($public.Q.X+$public.Q.Y))
        $build="$fixture/build"
        if ($ReuseBuildCache) {
            $prior=ConfirmFixture $ReuseBuildCache
            $item=Get-Item -LiteralPath (Join-Path $prior 'build')
            if (!$item.PSIsContainer -or ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) -or $item.LinkType -or !([IO.Path]::GetDirectoryName($item.FullName).Equals($prior,[StringComparison]::OrdinalIgnoreCase))) {throw 'Not a previous disposable Cargo build target'}
            $build=$item.FullName
            Write-Host "Reusing fixture-only Cargo dependency target: $build"
        }
        $oldAssembly=BuildFixture $oldSource $build $publicKey
        $null=New-Item -ItemType Directory -Path "$oldSource/target/release"
        Copy-Item -LiteralPath $oldAssembly.FullName -Destination "$oldSource/target/release/axiom-lightning.exe"
        $oldOut="$fixture/old-release"
        pwsh -NoProfile -File "$oldSource/package.ps1" -Destination $oldOut | Out-Host
        if ($LASTEXITCODE){throw 'Old synthetic package assembly failed'}
        $newAssembly=BuildFixture $newSource $build $publicKey
        $null=New-Item -ItemType Directory -Path "$newSource/target/release"
        Copy-Item -LiteralPath $newAssembly.FullName -Destination "$newSource/target/release/axiom-lightning.exe"
        $out="$fixture/release"
        pwsh -NoProfile -File "$newSource/package.ps1" -Destination $out | Out-Host
        if ($LASTEXITCODE){throw 'Candidate portable package assembly failed'}
        pwsh -NoProfile -File "$newSource/installer/build.ps1" -Destination $out | Out-Host
        if ($LASTEXITCODE){throw 'Candidate descriptor/MSI assembly failed'}
        $exe="$out/axiom-lightning.exe"
        $lpkg="$out/Axiom-Lightning-Update-$newVersion-x64.lpkg"
        $descriptor="$out/Axiom-Lightning-Update-$newVersion-x64.manifest.json"
        $msi="$out/Axiom-Lightning-Setup-$newVersion-x64.msi"
        SignFixtureAsset $key $lpkg 'lpkg-v2'
        SignFixtureAsset $key $descriptor 'manifest-v2'
        SignFixtureAsset $key $msi 'msi-v1'
    } finally { $key.Dispose() }

    . "$newSource/installer/package-format.ps1"
    $parsed=Read-LightningPortablePackage $lpkg $newVersion
    [IO.File]::WriteAllBytes("$fixture/expected-install-manifest.json",$parsed.Bytes)
    $exeHash=Hash $exe
    if (($parsed.Manifest.files | Where-Object path -CEQ 'axiom-lightning.exe').sha256 -cne $exeHash){throw 'Package does not contain the exact candidate EXE'}
    $oldZip="$oldOut/Axiom-Lightning-Core-$oldVersion-win-x64.zip"
    [IO.Compression.ZipFile]::ExtractToDirectory($oldZip,"$fixture/old-install")
    $install="$fixture/old-install/Axiom-Lightning"
    $assets=(New-Item -ItemType Directory -Path "$fixture/assets").FullName
    foreach ($artifact in $lpkg,($lpkg+'.sig'),$descriptor,($descriptor+'.sig'),$msi,($msi+'.sig')) {
        Copy-Item -LiteralPath $artifact -Destination $assets
    }
    $items=@(Get-ChildItem -LiteralPath $assets -File | ForEach-Object {[ordered]@{name=$_.Name;state='uploaded';size=$_.Length}})
    $release=[ordered]@{tag_name="v$newVersion";draft=$false;prerelease=$true;assets=$items}
    [IO.File]::WriteAllText("$assets/release.json",('['+($release|ConvertTo-Json -Depth 6 -Compress)+']'),[Text.UTF8Encoding]::new($false))
    $profile=(New-Item -ItemType Directory -Path "$fixture/profile").FullName
    SaveJson "$profile/session.json" @{auto_updates=$false;channel='beta'}
    [IO.File]::WriteAllText("$profile/user-test.txt","fixture-$([Guid]::NewGuid())")
    $null=New-Item -ItemType Directory -Path "$profile/plugins"
    Copy-Item -LiteralPath "$newSource/sdk/tab-counter.json" -Destination "$profile/plugins/portable-custom.json"
    # User-edited managed doc and missing SDK file will be replaced/restored;
    # archives must keep prior bytes. Unmanaged files stay byte-identical.
    [IO.File]::WriteAllText("$install/README.md",'LOCAL EDIT OF SYNTHETIC OLD README')
    Remove-Item -LiteralPath "$install/sdk/README.md"
    [IO.File]::WriteAllText("$install/local-not-managed.txt",'portable fixture sentinel')
    Copy-Item -LiteralPath "$newSource/sdk/rhythm.json" -Destination "$install/plugins/user-custom.json"
    $meta=[ordered]@{
        old_version=$oldVersion;new_version=$newVersion;old_http_adapter=$oldAdapter;new_http_adapter=$newAdapter
        old_exe_sha256=(Hash "$install/axiom-lightning.exe");new_exe_sha256=$exeHash
        old_install_manifest_sha256=(Hash "$install/release-manifest.json")
        install_manifest_sha256=(Hash "$fixture/expected-install-manifest.json")
        profile_sentinel_sha256=(Hash "$profile/user-test.txt");profile_plugin_sha256=(Hash "$profile/plugins/portable-custom.json")
        install_plugin_sha256=(Hash "$install/plugins/user-custom.json")
        unrelated_sha256=(Hash "$install/local-not-managed.txt");stale_readme_sha256=(Hash "$install/README.md")
    }
    SaveJson "$fixture/prepared.json" $meta
    Write-Output "Prepared synthetic v2 portable fixture: $fixture"
    exit 0
}

$fixture=ConfirmFixture $RunPrepared
$meta=Get-Content -Raw -LiteralPath "$fixture/prepared.json"|ConvertFrom-Json
if ($meta.old_version -cne $oldVersion -or $meta.new_version -cne $newVersion){throw 'Fixture identity mismatch'}
$install="$fixture/old-install/Axiom-Lightning"; $exe="$install/axiom-lightning.exe"; $profile="$fixture/profile"; $assets="$fixture/assets"
if ((Hash $exe) -cne $meta.old_exe_sha256 -or (Hash "$fixture/expected-install-manifest.json") -cne $meta.install_manifest_sha256 -or
    (Hash "$install/release-manifest.json") -cne $meta.old_install_manifest_sha256 -or
    (Test-Path -LiteralPath "$profile/pending-update.bin")){throw 'Not a fresh original fixture; prepare again'}

# Run a socket server in-process, bound strictly to loopback and serving only the
# exact known test asset names. No HTTP.sys reservation or elevated privileges.
Add-Type -TypeDefinition @'
using System;
using System.IO;
using System.Net;
using System.Net.Sockets;
using System.Text;
using System.Threading;
public sealed class LightningV2Loopback : IDisposable {
  readonly TcpListener server;
  readonly Thread runner;
  readonly string assets, tag;
  volatile bool stopped;
  public int Port { get; }
  public LightningV2Loopback(string assets, string tag) {
    this.assets=assets; this.tag=tag;
    server=new TcpListener(IPAddress.Loopback,0);
    server.Start(); Port=((IPEndPoint)server.LocalEndpoint).Port;
    runner=new Thread(Run){IsBackground=true}; runner.Start();
  }
  void Run() {
    while(!stopped) {
      try {
        using(var client=server.AcceptTcpClient()) {
          client.ReceiveTimeout=4000; client.SendTimeout=10000;
          using(var stream=client.GetStream()) {
            using(var reader=new StreamReader(stream,Encoding.ASCII,false,1024,true)) {
              var request=reader.ReadLine();
              if(request==null)continue;
              var p=request.Split(' ');
              string line; int count=0;
              while((line=reader.ReadLine())!=null && line.Length!=0 && count++<32){}
              if(p.Length!=3 || p[0]!="GET"){Reply(stream,400,null);continue;}
              string path=p[1], file=null;
              File.AppendAllText(Path.Combine(assets,"requests.log"),path+Environment.NewLine);
              if(File.Exists(Path.Combine(assets,"offline"))){Reply(stream,503,null);continue;}
              if(path=="/repos/REALLY-beep/Axiom-Lightning/releases?per_page=30") file="release.json";
              else {
                var prefix="/REALLY-beep/Axiom-Lightning/releases/download/"+tag+"/";
                if(path.StartsWith(prefix,StringComparison.Ordinal)) {
                  var name=path.Substring(prefix.Length);
                  if(name.Length>0 && name.Length<129 &&
                    System.Text.RegularExpressions.Regex.IsMatch(name,@"\A[A-Za-z0-9._-]+\z") &&
                    name!="." && name!="..") file=name;
                }
              }
              if(file==null || !File.Exists(Path.Combine(assets,file))){Reply(stream,404,null);continue;}
              Reply(stream,200,File.ReadAllBytes(Path.Combine(assets,file)));
            }
          }
        }
      } catch(Exception e) { if(!stopped)File.AppendAllText(Path.Combine(assets,"server-errors.log"),e.Message+Environment.NewLine); }
    }
  }
  static void Reply(NetworkStream stream,int code,byte[] data) {
    if(data==null)data=Array.Empty<byte>();
    byte[] header=Encoding.ASCII.GetBytes("HTTP/1.1 "+code+" Fixture\r\nContent-Length: "+data.Length+"\r\nConnection: close\r\n\r\n");
    stream.Write(header,0,header.Length); stream.Write(data,0,data.Length);
  }
  public void Dispose(){stopped=true;server.Stop();runner.Join(2000);}
}
'@
$http=[LightningV2Loopback]::new($assets,"v$newVersion")
Add-Type -AssemblyName UIAutomationClient,UIAutomationTypes
Add-Type -Path "$PSScriptRoot/UiHarness.cs"
$scope=[System.Windows.Automation.TreeScope]::Descendants
$invoke=[System.Windows.Automation.InvokePattern]::Pattern
$expand=[System.Windows.Automation.ExpandCollapsePattern]::Pattern
$toggle=[System.Windows.Automation.TogglePattern]::Pattern
$value=[System.Windows.Automation.ValuePattern]::Pattern
$textPattern=[System.Windows.Automation.TextPattern]::Pattern
$script:proc=$null; $script:window=$null
$result=[ordered]@{old_version=$oldVersion;new_version=$newVersion;old_exe_sha256=$meta.old_exe_sha256;new_exe_sha256=$meta.new_exe_sha256;steps=[Collections.Generic.List[string]]::new();status='running'}
function Pass([string]$Message) {$result.steps.Add($Message); Write-Host "PASS $Message"}
function WaitFor([string]$Description,[scriptblock]$Test,[int]$Seconds=45) {
    $timer=[Diagnostics.Stopwatch]::StartNew()
    do {
        try {$match=&$Test; if ($match) {return $match}} catch [System.Windows.Automation.ElementNotAvailableException] {}
        Start-Sleep -Milliseconds 150
    } while ($timer.Elapsed.TotalSeconds -lt $Seconds)
    throw "Timeout: $Description"
}
function Find([string]$Id,[string]$Name,[string]$Kind,$Within=$script:window) {
    $type=[System.Windows.Automation.AutomationElement]
    $properties=@(
        if ($Id){[System.Windows.Automation.PropertyCondition]::new($type::AutomationIdProperty,$Id)}
        if ($Name){[System.Windows.Automation.PropertyCondition]::new($type::NameProperty,$Name)}
        if ($Kind){[System.Windows.Automation.PropertyCondition]::new($type::ControlTypeProperty,[System.Windows.Automation.ControlType]::$Kind)}
    )
    $condition=if ($properties.Count -gt 1){[System.Windows.Automation.AndCondition]::new([System.Windows.Automation.Condition[]]$properties)}else{$properties[0]}
    $Within.FindFirst($scope,$condition)
}
function Act($Node) {
    if (!$Node -or !$Node.Current.IsEnabled) {throw 'Owned test UI control unavailable'}
    $pattern=$null
    if ($Node.TryGetCurrentPattern($invoke,[ref]$pattern)) {$pattern.Invoke();return}
    if ($Node.TryGetCurrentPattern($expand,[ref]$pattern)) {$pattern.Expand();return}
    if ($Node.TryGetCurrentPattern($toggle,[ref]$pattern)) {$pattern.Toggle();return}
    throw "Cannot invoke control $($Node.Current.Name)"
}
function Status {
    $node=Find -Id updateStatus
    if (!$node){return ''}
    $pattern=$null
    if ($node.TryGetCurrentPattern($textPattern,[ref]$pattern)){return $pattern.DocumentRange.GetText(-1)}
    @($node.Current.Name;foreach ($child in $node.FindAll($scope,[System.Windows.Automation.Condition]::TrueCondition)){$child.Current.Name}) -join ' '
}
function IsOwned([Diagnostics.Process]$Process) {
    try {$Process.Path -and [IO.Path]::GetFullPath($Process.Path).Equals([IO.Path]::GetFullPath($exe),[StringComparison]::OrdinalIgnoreCase)}catch{$false}
}
function AttachReady([int]$Previous=0) {
    $script:proc=WaitFor 'ready fixture process' {
        if (Test-Path -LiteralPath "$profile/instance.json") {
            $info=try {Get-Content -Raw -LiteralPath "$profile/instance.json"|ConvertFrom-Json}catch{return}
            if ($info.ready -and $info.pid -ne $Previous) {
                $p=Get-Process -Id $info.pid -ErrorAction SilentlyContinue
                if ($p -and (IsOwned $p) -and $p.MainWindowHandle -ne [IntPtr]::Zero) {return $p}
            }
        }
    } 120
    $null=$script:proc.Handle
    $script:window=[System.Windows.Automation.AutomationElement]::FromHandle($script:proc.MainWindowHandle)
    $null=WaitFor 'fixture toolbar' {Find -Id address -Kind Edit}
}
function OpenFixture {
    $start=[Diagnostics.ProcessStartInfo]::new($exe)
    $start.WorkingDirectory=$install;$start.UseShellExecute=$false
    foreach ($key in @($start.Environment.Keys)){if ($key -match '^(WEBVIEW2|LIGHTNING|AXIOM)_'){$null=$start.Environment.Remove($key)}}
    $start.Environment['LIGHTNING_PROFILE']=$profile; $start.Environment['LIGHTNING_FIXTURE_PORT']=[string]$http.Port
    $start.ArgumentList.Add('--profile-default')
    $null=[Diagnostics.Process]::Start($start)
    AttachReady
}
function OpenUpdates {
    if (!(Find -Id autoUpdates -Kind CheckBox)) {
        if (!(Find -Name 'Обновления' -Kind Button)) {
            Act (Find -Id menuButton -Kind Button)
            $menu=WaitFor 'fixture menu' {Find -Id menu}
            Act (WaitFor 'settings' {Find -Name 'Настройки' -Kind Button -Within $menu})
        }
        Act (WaitFor 'updates section' {Find -Name 'Обновления' -Kind Button})
    }
    $checkbox=WaitFor 'automatic checkbox' {Find -Id autoUpdates -Kind CheckBox}
    if ($checkbox.GetCurrentPattern($toggle).Current.ToggleState -ne 'Off') {throw 'Fixture automatic updates unexpectedly enabled'}
}
function CheckUpdate {
    Act (WaitFor 'manual check enabled' {$b=Find -Id checkUpdates -Kind Button;if ($b -and $b.Current.IsEnabled){$b}})
    $null=WaitFor 'verified update ready' {Find -Id installUpdate -Kind Button} 90
}
function Reply([bool]$Allow) {
    if (!(IsOwned $script:proc) -or $script:proc.HasExited){throw 'Not the owned fixture process'}
    Act (Find -Id installUpdate -Kind Button)
    $null=WaitFor 'owned update confirmation' {[LightningQaInput]::ReplyToFixture($script:proc.Id,$Allow)}
}
function CheckSentinels {
    if ((Hash "$profile/user-test.txt") -cne $meta.profile_sentinel_sha256 -or
        (Hash "$profile/plugins/portable-custom.json") -cne $meta.profile_plugin_sha256 -or
        (Hash "$install/plugins/user-custom.json") -cne $meta.install_plugin_sha256 -or
        (Hash "$install/local-not-managed.txt") -cne $meta.unrelated_sha256){throw 'Profile, custom plugin or unrelated file changed'}
}
function CheckOldInstall {
    if ((Hash $exe) -cne $meta.old_exe_sha256 -or
        (Hash "$install/README.md") -cne $meta.stale_readme_sha256 -or
        (Hash "$install/release-manifest.json") -cne $meta.old_install_manifest_sha256 -or
        (Test-Path -LiteralPath "$install/sdk/README.md") -or
        (Test-Path -LiteralPath "$install/.lightning-update-transaction")){throw 'Unconfirmed update modified original files'}
    CheckSentinels
}
function CheckOrRetry {
    Act (WaitFor 'manual update check/retry' {
        foreach ($id in 'checkUpdates','downloadUpdate') {
            $b=Find -Id $id -Kind Button
            if ($b -and $b.Current.IsEnabled -and !$b.Current.IsOffscreen){return $b}
        }
    })
}
function CloseFixture {
    if (!(IsOwned $script:proc)){throw 'Unexpected process for close'}
    Act (Find -Name 'Закрыть окно' -Kind Button)
    if (!$script:proc.WaitForExit(20000) -or $script:proc.ExitCode -ne 0){throw 'Fixture did not close normally'}
}
function RejectedTamper([string]$FileName,[string]$ExpectedStatus) {
    $file=Join-Path $assets $FileName
    $original=[IO.File]::ReadAllBytes($file)
    $tampered=[byte[]]$original.Clone(); $tampered[0]=$tampered[0] -bxor 1
    try {
        [IO.File]::WriteAllBytes($file,$tampered)
        CheckOrRetry
        $null=WaitFor 'signature rejection status' {(Status) -match $ExpectedStatus} 75
        if (Find -Id installUpdate -Kind Button){throw 'Invalid signature offered for installation'}
        if (Test-Path -LiteralPath "$profile/pending-update.bin"){throw 'Invalid signature cached'}
        CheckOldInstall
    } finally {[IO.File]::WriteAllBytes($file,$original)}
}
try {
    OpenFixture; OpenUpdates
    RejectedTamper "Axiom-Lightning-Update-$newVersion-x64.manifest.json.sig" 'Подпись манифеста не прошла'
    Pass 'Bad descriptor signature rejected before writing cache or installation files'
    RejectedTamper "Axiom-Lightning-Update-$newVersion-x64.lpkg.sig" 'Подпись, контрольные суммы или формат'
    Pass 'Bad package signature rejected; previous install and profile unchanged'
    CheckOrRetry
    $null=WaitFor 'verified portable update ready' {Find -Id installUpdate -Kind Button} 90
    $log=Get-Content -LiteralPath "$assets/requests.log"
    $prefix="/REALLY-beep/Axiom-Lightning/releases/download/v$newVersion/"
    foreach ($name in "Axiom-Lightning-Update-$newVersion-x64.lpkg","Axiom-Lightning-Update-$newVersion-x64.lpkg.sig","Axiom-Lightning-Update-$newVersion-x64.manifest.json","Axiom-Lightning-Update-$newVersion-x64.manifest.json.sig"){
        if (($prefix+$name) -cnotin $log){throw "Exact raw v-tag asset path not requested: $name"}
    }
    if ($log -match '/releases/download/0\.3\.0|\.msi|/axiom-lightning\.exe'){throw 'Unexpected normalized-tag, MSI or legacy EXE path requested'}
    CheckOldInstall
    $cache="$profile/pending-update.bin"
    if (!(Test-Path -LiteralPath $cache)){throw 'Verified package was not persisted'}
    $cacheHash=Hash $cache
    Pass 'Exact signed v-tag descriptor and portable artifact requested; MSI and legacy EXE not requested'
    CloseFixture
    $prefs=Get-Content -LiteralPath "$profile/session.json" -Raw|ConvertFrom-Json
    if ($prefs.offered_tag -cne "v$newVersion" -or $prefs.auto_updates -ne $false){throw 'Exact release tag or disabled auto update not persisted'}
    $before=@(Get-Content -LiteralPath "$assets/requests.log").Count
    [IO.File]::WriteAllText("$assets/offline",'503 fixture')
    OpenFixture; OpenUpdates; CheckOrRetry
    $null=WaitFor 'offline cached package ready' {Find -Id installUpdate -Kind Button} 90
    if ((Hash $cache) -cne $cacheHash){throw 'Offline check did not reuse identical cached package'}
    $offline=@(Get-Content -LiteralPath "$assets/requests.log" | Select-Object -Skip $before)
    if (!$offline.Count -or $offline -match '/releases/download/'){throw 'Offline cache unexpectedly re-downloaded assets'}
    Pass 'Offline restart reverified persisted package without downloading artifacts'
    Reply $false
    $null=WaitFor 'declined confirmation closes' {!$script:proc.HasExited -and ![LightningQaInput]::UpdatePromptVisible($script:proc.Id) -and (Find -Id installUpdate -Kind Button)}
    CheckOldInstall
    Pass 'Declining confirmation preserved all original files and user state'
    $previous=$script:proc.Id
    Reply $true
    if (!$script:proc.WaitForExit(30000) -or $script:proc.ExitCode -ne 0){throw 'Host did not exit normally for confirmed portable update'}
    AttachReady $previous
    if ((Hash $exe) -cne $meta.new_exe_sha256 -or (Hash "$install/release-manifest.json") -cne $meta.install_manifest_sha256){throw 'Installed new EXE/manifest differs from signed candidate'}
    if ((Hash "$exe.previous-$oldVersion.exe") -cne $meta.old_exe_sha256){throw 'Original EXE backup missing or changed'}
    $inventory=Get-Content -Raw -LiteralPath "$fixture/expected-install-manifest.json"|ConvertFrom-Json
    foreach ($item in $inventory.files){
        $path=Join-Path $install $item.path
        if ((Get-Item -LiteralPath $path).Length -ne $item.size -or (Hash $path) -cne $item.sha256){throw "Managed file differs: $($item.path)"}
    }
    $archives=@(Get-ChildItem -LiteralPath $install -Force -Directory | Where-Object Name -Match '^\.lightning-update-backup-[0-9a-f]{32}$')
    if ($archives.Count -ne 1){throw 'Committed transaction backup missing'}
    $archive=$archives[0].FullName
    $journal=(Get-Content -Raw -LiteralPath "$archive/journal.json"|ConvertFrom-Json).journal
    if ([IO.File]::ReadAllText("$archive/health-ok") -cne $journal.id){throw 'Fresh WebView probe durable health proof missing'}
    $readme=@($journal.entries|Where-Object path -CEQ 'README.md')
    if ($readme.Count -ne 1 -or $readme[0].old.sha256 -cne $meta.stale_readme_sha256){throw 'Local edited README backup hash not retained in journal'}
    $readmeIndex=-1; for ($i=0;$i -lt $journal.entries.Count;$i++){if ($journal.entries[$i].path -ceq 'README.md'){$readmeIndex=$i;break}}
    if ($readmeIndex -lt 0 -or (Hash (Join-Path $archive ('old-{0:d4}' -f $readmeIndex))) -cne $meta.stale_readme_sha256){throw 'Backup of locally edited README differs'}
    # A commit cannot happen without verified durable health marker.
    if (Test-Path -LiteralPath "$install/.lightning-update-transaction"){throw 'Active transaction remained after update'}
    # The fresh probe's WebView process may still hold a profile file. A safe
    # sibling named for this exact committed transaction may be retained;
    # cleanup is best-effort, and must never hold the journal open.
    $probes=@(Get-ChildItem -LiteralPath $install -Force -Directory | Where-Object Name -Match '^\.lightning-health-probe-')
    if ($probes.Count) {
        if ($probes.Count -ne 1 -or $probes[0].Name -cne ('.lightning-health-probe-'+$journal.id) -or ($probes[0].Attributes -band [IO.FileAttributes]::ReparsePoint) -or $probes[0].LinkType){throw 'Unexpected health probe residue'}
        $result.cleanup_warning='Disposable health profile retained at exact committed transaction sibling; no active transaction or journal lock'
        $result.retained_disposable_probe=$probes[0].Name
    }
    CheckSentinels
    Pass "Confirmed offline installation atomically restored $($inventory.files.Count) managed files; original EXE and local-edit journal retained; fresh WebView2 health proof and restarted browser verified"
    CloseFixture
    $prefs=Get-Content -Raw -LiteralPath "$profile/session.json"|ConvertFrom-Json
    if ($prefs.repair_needed -eq $true -or $prefs.auto_updates -ne $false){throw 'Repair flag or user setting not restored'}
    if (Test-Path -LiteralPath $cache){throw 'Verified package cache not cleared after successful restart'}
    $result.files=$inventory.files.Count
    $result.status=if ($result.cleanup_warning){'passed-with-scoped-cleanup-warning'}else{'passed'}
} catch {
    $result.status='failed'; $result.error=$_.ToString(); throw
} finally {
    SaveJson "$fixture/result.json" $result
    $http.Dispose()
    if ($script:proc -and !$script:proc.HasExited -and (IsOwned $script:proc)) {
        $null=$script:proc.CloseMainWindow()
        if (!$script:proc.WaitForExit(5000)){$script:proc.Kill()}
    }
}
