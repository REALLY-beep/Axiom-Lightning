#requires -Version 7.4
param([string]$Binary, [ValidatePattern('^[a-zA-Z0-9_-]+$')][string]$Run='page-css', [switch]$DisableNavigationApi)
$ErrorActionPreference='Stop'
$lightning=Split-Path -Parent $PSScriptRoot
if (!$Binary) {$Binary="$lightning/target/release/axiom-lightning.exe"}
$exe=(Get-Item -LiteralPath $Binary).FullName
$testRoot=(New-Item -ItemType Directory -Path "$lightning/target/test-css-$([Guid]::NewGuid().ToString('N'))").FullName
$profile=Join-Path $testRoot 'profile'
$resultDirectory=(New-Item -ItemType Directory -Force -Path "$PSScriptRoot/$Run").FullName
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes, System.Windows.Forms, System.Drawing.Common
Add-Type -Path "$PSScriptRoot/Window.cs","$PSScriptRoot/UiHarness.cs"
$parseErrors=$null
$ast=[System.Management.Automation.Language.Parser]::ParseFile("$PSScriptRoot/smoke.ps1",[ref]$null,[ref]$parseErrors)
if ($parseErrors) {throw $parseErrors}
$helpers=$ast.EndBlock.Statements | Where-Object {$_ -is [System.Management.Automation.Language.FunctionDefinitionAst]}
. ([scriptblock]::Create(($helpers.Extent.Text -join [Environment]::NewLine)))
$scope=[System.Windows.Automation.TreeScope]::Descendants
$all=[System.Windows.Automation.Condition]::TrueCondition
$invoke=[System.Windows.Automation.InvokePattern]::Pattern
$expand=[System.Windows.Automation.ExpandCollapsePattern]::Pattern
$toggle=[System.Windows.Automation.TogglePattern]::Pattern
$value=[System.Windows.Automation.ValuePattern]::Pattern
$textPattern=[System.Windows.Automation.TextPattern]::Pattern
$result=[ordered]@{binary_sha256=(Get-FileHash -LiteralPath $exe).Hash;steps=[Collections.Generic.List[string]]::new();observations=[Collections.Generic.List[object]]::new();status='failed';profile=$profile;navigation_api_disabled_in_fixture=$DisableNavigationApi.IsPresent}
$owned=[Collections.Generic.List[Diagnostics.Process]]::new()
$startedAt=[DateTime]::Now
$script:browser=$null
$script:stage='Fixture initialization'
Add-Type -TypeDefinition @'
using System;
using System.Collections.Concurrent;
using System.IO;
using System.Net;
using System.Net.Sockets;
using System.Text;
using System.Threading.Tasks;
using System.Linq;
public sealed class CssQaFixture : IDisposable {
  private readonly TcpListener listener=new TcpListener(IPAddress.Loopback,0);
  public readonly ConcurrentDictionary<string,string> States=new();
  public readonly ConcurrentDictionary<string,string> Commands=new();
  public readonly ConcurrentDictionary<string,int> Loads=new();
  public int Port => ((IPEndPoint) listener.LocalEndpoint).Port;
  public CssQaFixture(){listener.Start();_=Listen();}
  public void Dispose(){listener.Stop();}
  private async Task Listen(){try{while(true)_=Reply(await listener.AcceptTcpClientAsync());}
    catch(SocketException){}catch(ObjectDisposedException){}}
  private static string Arg(Uri u,string key){
    foreach(var p in u.Query.TrimStart('?').Split('&')){
      var a=p.Split('=',2); if(a.Length==2 && a[0]==key)return Uri.UnescapeDataString(a[1]);
    }return "";
  }
  private async Task Reply(TcpClient c){
    using(c)try{
      var s=c.GetStream(); byte[] h=new byte[8192]; int n=0; string req;
      do{int size=await s.ReadAsync(h,n,h.Length-n).WaitAsync(TimeSpan.FromSeconds(3));
       if(size==0)return; n+=size; req=Encoding.ASCII.GetString(h,0,n);
      }while(!req.Contains("\r\n\r\n")&&n<h.Length);
      var u=new Uri("http://localhost"+req.Split(' ')[1]); string key=Arg(u,"key"),body="",mime="text/plain";
      if(u.AbsolutePath=="/state"){States[key]=Arg(u,"value");}
      else if(u.AbsolutePath=="/command"){Commands.TryGetValue(key,out body);body=body??"";}
      else if(u.AbsolutePath=="/favicon.ico"){body="";}
      else{Loads.AddOrUpdate(key,1,(_,count)=>count+1);mime="text/html; charset=utf-8";body=Html;}
      var bytes=Encoding.UTF8.GetBytes(body);
      await s.WriteAsync(Encoding.ASCII.GetBytes("HTTP/1.1 200 OK\r\nContent-Type: "+mime+"\r\nCache-Control: no-store\r\nConnection: close\r\nContent-Length: "+bytes.Length+"\r\n\r\n"));
      await s.WriteAsync(bytes);
    }catch(IOException){}catch(SocketException){}catch(TimeoutException){}
  }
  private const string Html=@"<!doctype html><meta charset='utf-8'><title>CSS QA fixture</title>
<link rel='icon' href='data:,'>
<style>body{font:20px system-ui;background:#e2e8f0;color:#101828}ytd-reel-shelf-renderer,ytd-rich-item-renderer,ytd-video-renderer{display:block} main{display:block;background:white;padding:20px}</style>
<main id='ordinary'>Ordinary video remains visible.</main>
<ytd-reel-shelf-renderer id='shelf'>Shorts shelf</ytd-reel-shelf-renderer>
<ytd-rich-item-renderer id='shortcard'><a href='/shorts/abc'>Short item</a></ytd-rich-item-renderer>
<ytd-video-renderer id='longcard'><a href='/watch?v=abc'>Long item</a></ytd-video-renderer>
<script>
if(new URLSearchParams(location.search).has('noNavigation')) Object.defineProperty(window,'navigation',{value:undefined,configurable:true});
const key=new URLSearchParams(location.search).get('key'), nonce=crypto.randomUUID ? crypto.randomUUID() : String(performance.timeOrigin);
let prev='', lastCommand='';
async function tick(){
 const state=JSON.stringify({nonce,path:location.pathname,shelf:getComputedStyle(document.querySelector('#shelf')).display,
   short:getComputedStyle(document.querySelector('#shortcard')).display,long:getComputedStyle(document.querySelector('#longcard')).display,
   ordinary:getComputedStyle(document.querySelector('#ordinary')).visibility,overlay:getComputedStyle(document.body,'::after').content,
   overlayImage:getComputedStyle(document.body,'::after').backgroundImage.startsWith('url('),navigationApi:!!window.navigation,sheets:document.adoptedStyleSheets.length});
 if(state!==prev){prev=state;await fetch('/state?key='+encodeURIComponent(key)+'&value='+encodeURIComponent(state));}
 const cmd=await(await fetch('/command?key='+encodeURIComponent(key))).text();
 if(cmd&&cmd!==lastCommand){lastCommand=cmd;const [id,path,mode]=cmd.split('|');
     if(mode==='load'){location.href=path+'?key='+encodeURIComponent(key);}
     else {if(mode==='replace')history.replaceState({},'',path+'?key='+encodeURIComponent(key));else history.pushState({},'',path+'?key='+encodeURIComponent(key));if(mode==='yt')window.dispatchEvent(new Event('yt-navigate-finish'));}}
}
async function loop(){try{await tick()}catch(_){}setTimeout(loop,300)}loop();
</script>";
}
'@
$fixture=[CssQaFixture]::new()
$origin="http://127.0.0.1:$($fixture.Port)"
$baseUrl="$origin/home?key=normal"+$(if($DisableNavigationApi){"&noNavigation=1"})+"&boot="
function Read-State([string]$key='normal') {
    [string]$raw=''
    if ($fixture.States.TryGetValue($key,[ref]$raw) -and $raw) { $raw | ConvertFrom-Json }
}
function Check-State([string]$label,[scriptblock]$predicate,[string]$key='normal',[int]$Timeout=15){
    $s=Await $label { $current=Read-State $key; if ($current -and (& $predicate $current)){return $current} } $Timeout
    $result.observations.Add([ordered]@{test=$label;key=$key;loads=$fixture.Loads[$key];state=$s})
    $result.steps.Add($label)
    Write-Host "PASS $label (loads=$($fixture.Loads[$key]), doc=$($s.nonce))"
    return $s
}
function Local-Manifest([string]$name) {
    $raw=Get-Content -LiteralPath "$lightning/sdk/examples/$name.json" -Raw
    # Exact original CSS and path rules, adapted only to the local test hostname.
    $path=Join-Path $testRoot "$name.json"
    $raw.Replace('"youtube.com"','"127.0.0.1"') | Set-Content -LiteralPath $path -Encoding utf8NoBOM
    if (!(Test-Json -Json (Get-Content -LiteralPath $path -Raw) -SchemaFile "$lightning/sdk/manifest.schema.json")) {throw 'Fixture schema failed'}
    $path
}
function Install-Plugin([string]$name) {
    $script:manifest=Local-Manifest $name
    $plugin=Get-Content -LiteralPath $script:manifest -Raw | ConvertFrom-Json
    OpenPlugins
    SelectManifest
    $null=Await 'plugin installed disabled' {(Find -name $plugin.name) -and (Find -name 'Отключён' -kind Text)}
    CloseSettingsTab
}
function Enable-Plugin {
    OpenPlugins
    Act (Await 'enable installed plugin' {Find -name 'Включить' -kind Button})
    $null=Await 'permission dialog' {Find -id accept -kind Button}
    $null=Await 'CSS permission disclosure' { $node=Find -id confirm; if($node){(ReadText $node) -match 'Изменять оформление страниц на выбранных сайтах'} }
    Act (Find -name 'Отмена' -kind Button -within (Find -id confirm))
    $null=Await 'cancel preserves disabled state' {Find -name 'Отключён' -kind Text}
    Act (Find -name 'Включить' -kind Button)
    Act (Await 'grant CSS permission' {Find -id accept -kind Button})
    $null=Await 'CSS plugin active' {Find -name 'Активен' -kind Text}
    CloseSettingsTab
}
function Disable-Plugin {
    OpenPlugins
    Act (Await 'active CSS disable' {Find -name 'Отключить' -kind Button})
    $null=Await 'CSS plugin disabled' {Find -name 'Отключён' -kind Text}
    CloseSettingsTab
}
function Remove-Plugin {
    OpenPlugins
    Act (Await 'remove CSS plugin' {Find -name 'Удалить' -kind Button})
    Act (Await 'confirm removal' {Find -id accept -name 'Подтвердить удаление' -kind Button})
    $null=Await 'all local plugins removed' {Find -name 'Локальные плагины не установлены' -kind Text}
    CloseSettingsTab
}
function Start-TestProcess([string[]]$Arguments,[switch]$Cli) {
    $p=[Diagnostics.ProcessStartInfo]::new($exe)
    $p.WorkingDirectory=$testRoot
    $p.UseShellExecute=$false
    foreach($k in @($p.Environment.Keys)){if($k -match '^(WEBVIEW2|LIGHTNING|AXIOM)_') {$null=$p.Environment.Remove($k)}}
    $p.Environment['LIGHTNING_PROFILE']=$profile
    $p.Environment['LIGHTNING_NO_UPDATES']='1'
    if($Cli){$p.RedirectStandardOutput=$true;$p.RedirectStandardError=$true;$p.CreateNoWindow=$true}
    foreach($a in $Arguments){$p.ArgumentList.Add($a)}
    $proc=[Diagnostics.Process]::Start($p)
    $owned.Add($proc)
    $proc
}
function Invoke-Agent([string[]]$ArgsList) {
    $p=Start-TestProcess (@('agent','--session','css-check')+$ArgsList) -Cli
    $stdout=$p.StandardOutput.ReadToEndAsync();$stderr=$p.StandardError.ReadToEndAsync()
    if(!$p.WaitForExit(35000)){throw "Agent command timeout $ArgsList"}
    if($p.ExitCode -ne 0){throw "Agent command failed $ArgsList : $($stderr.Result)"}
    $stdout.Result
}
try {
    OpenBrowser -First
    $owned.Add($script:browser)
    $initial=Check-State 'Clean profile page initially unstyled' {param($s) $s.shelf -eq 'block' -and $s.short -eq 'block' -and $s.long -eq 'block' -and $s.ordinary -eq 'visible' -and !$s.overlayImage -and $s.sheets -eq 0}
    if($DisableNavigationApi -and $initial.navigationApi){throw 'Fixture failed to disable Navigation API before plugin installation'}
    $doc=$initial.nonce
    Install-Plugin 'hide-youtube-shorts'
    $null=Check-State 'Installed Shorts plugin remains disabled' {param($s) $s.nonce -eq $doc -and $s.short -eq 'block' -and $s.sheets -eq 0}
    Enable-Plugin
    $null=Check-State 'Shorts shelf/card hidden without reload; long video retained' {param($s) $s.nonce -eq $doc -and $s.shelf -eq 'none' -and $s.short -eq 'none' -and $s.long -eq 'block' -and $s.ordinary -eq 'visible' -and $s.sheets -eq 1}
    Snapshot 'shorts-hidden'
    Disable-Plugin
    $null=Check-State 'Disable restores Shorts without reload' {param($s) $s.nonce -eq $doc -and $s.shelf -eq 'block' -and $s.short -eq 'block' -and $s.sheets -eq 0}
    Snapshot 'shorts-restored'
    Remove-Plugin

    Install-Plugin 'watch-takeover'
    Enable-Plugin
    $null=Check-State 'Enabled watch overlay does not appear on /home' {param($s) $s.nonce -eq $doc -and $s.path -eq '/home' -and $s.ordinary -eq 'visible' -and !$s.overlayImage -and $s.sheets -eq 0}
    $fixture.Commands['normal']='1|/watch|yt'
    $null=Check-State 'YouTube-style SPA route /watch displays local SVG overlay' {param($s) $s.nonce -eq $doc -and $s.path -eq '/watch' -and $s.ordinary -eq 'hidden' -and $s.overlay -match 'Tung Tung Sahur' -and $s.overlayImage -and $s.sheets -eq 1}
    Snapshot 'watch-active'
    $fixture.Commands['normal']='2|/watcher|yt'
    $null=Check-State 'YouTube-style SPA /watcher removes overlay (segment boundary)' {param($s) $s.nonce -eq $doc -and $s.path -eq '/watcher' -and $s.ordinary -eq 'visible' -and !$s.overlayImage -and $s.sheets -eq 0}
    $fixture.Commands['normal']='3|/watch|yt'
    $null=Check-State 'Overlay returns on /watch without reload' {param($s) $s.nonce -eq $doc -and $s.path -eq '/watch' -and $s.overlayImage -and $s.sheets -eq 1}

    $fixture.Commands['normal']='4|/other|plain'
    try {
        $null=Check-State 'Generic SPA pushState /other removes overlay' {param($s) $s.nonce -eq $doc -and $s.path -eq '/other' -and $s.ordinary -eq 'visible' -and !$s.overlayImage -and $s.sheets -eq 0} 'normal' 7
    } catch {
        $result.generic_spa_failure=$_.Exception.Message
        $result.observations.Add([ordered]@{test='Generic SPA pushState /other failure';key='normal';loads=$fixture.Loads['normal'];state=(Read-State)})
        Write-Host "FAIL generic SPA transition: $_"
    }
    $fixture.Commands['normal']='5|/watch|replace'
    try {
        $null=Check-State 'Generic SPA replaceState /watch restores overlay' {param($s) $s.nonce -eq $doc -and $s.path -eq '/watch' -and $s.overlayImage -and $s.sheets -eq 1} 'normal' 7
    } catch {
        $result.generic_replace_failure=$_.Exception.Message
        $result.observations.Add([ordered]@{test='Generic SPA replaceState /watch failure';key='normal';loads=$fixture.Loads['normal'];state=(Read-State)})
        Write-Host "FAIL generic SPA replaceState: $_"
    }
    $fixture.Commands['normal']='6|/watch|yt'
    $null=Check-State 'Watch route restored before disable' {param($s) $s.nonce -eq $doc -and $s.path -eq '/watch' -and $s.overlayImage -and $s.sheets -eq 1}
    Disable-Plugin
    $null=Check-State 'Disable removes /watch overlay and restores visibility without reload' {param($s) $s.nonce -eq $doc -and $s.path -eq '/watch' -and $s.ordinary -eq 'visible' -and !$s.overlayImage -and $s.sheets -eq 0}
    Snapshot 'watch-restored'
    Enable-Plugin
    $null=Check-State 'Re-enable reinstalls overlay without reload' {param($s) $s.nonce -eq $doc -and $s.path -eq '/watch' -and $s.overlayImage -and $s.sheets -eq 1}

    # Open isolated incognito window via the actual launcher while normal CSS is active.
    $privateLauncher=Start-TestProcess @('--launch-private',"$origin/watch?key=private")
    $privateState=Check-State 'Incognito /watch has no regular-profile CSS' {param($s) $s.path -eq '/watch' -and $s.ordinary -eq 'visible' -and !$s.overlayImage -and $s.sheets -eq 0} 'private' 25
    $privateProc=Await 'isolated private process metadata' {
        foreach($folder in Get-ChildItem -LiteralPath "$profile/private" -Directory -ErrorAction SilentlyContinue){
            $meta=Join-Path $folder.FullName 'instance.json'
            if(Test-Path -LiteralPath $meta){
                $info=Get-Content -LiteralPath $meta -Raw | ConvertFrom-Json
                if($info.ready){
                    $candidate=Get-Process -Id $info.pid -ErrorAction SilentlyContinue
                    if($candidate -and [StringComparer]::OrdinalIgnoreCase.Equals($candidate.Path,$exe) -and $candidate.StartTime -ge $startedAt){
                        return $candidate
                    }
                }
            }
        }
    }
    $owned.Add($privateProc)
    $null=$privateProc.CloseMainWindow()
    if(!$privateProc.WaitForExit(12000)){throw 'Private test window did not close'}
    if(!$privateLauncher.WaitForExit(15000)){throw 'Private launcher did not clean up'}

    # Agent has its own policy, profile and page; the open/stop commands are explicit.
    [ordered]@{enabled=$true;origins=@($origin);interact=$true;capture=$false;downloads=$false;pilot=$false;confirm=$false} |
        ConvertTo-Json -Compress | Set-Content -LiteralPath "$profile/agent-policy.json" -Encoding utf8NoBOM
    try {
        $null=Invoke-Agent @('open',"$origin/watch?key=agent")
        $null=Check-State 'Agent /watch has no regular-profile CSS' {param($s) $s.path -eq '/watch' -and $s.ordinary -eq 'visible' -and !$s.overlayImage -and $s.sheets -eq 0} 'agent' 25
    } finally {$null=Invoke-Agent @('stop')}

    # New top-frame navigation should install the enabled plugin before the
    # fixture reports its computed overlay; do not rely on the previous tab.
    $normalNew=Start-TestProcess @("$origin/watch?key=newdoc")
    $null=Check-State 'Enabled plugin styles a newly opened matching /watch document' {param($s) $s.path -eq '/watch' -and $s.ordinary -eq 'hidden' -and $s.overlayImage -and $s.sheets -eq 1} 'newdoc' 25
    $null=$normalNew.WaitForExit(5000)

    # Deliver the same local content over a nonmatching hostname.
    $normalSecond=Start-TestProcess @("http://localhost:$($fixture.Port)/watch?key=foreign")
    $null=Check-State 'Nonmatching host /watch receives no overlay' {param($s) $s.path -eq '/watch' -and $s.ordinary -eq 'visible' -and !$s.overlayImage -and $s.sheets -eq 0} 'foreign' 25
    $null=$normalSecond.WaitForExit(5000)
    if ($result.Contains('generic_spa_failure')) {throw $result.generic_spa_failure}
    if ($result.Contains('generic_replace_failure')) {throw $result.generic_replace_failure}
    $result.status='passed'
} catch {
    $result.failure="$script:stage : $_"
    if($script:browser -and !$script:browser.HasExited){try{Snapshot 'failure'}catch{}}
    throw
} finally {
    if($script:browser -and !$owned.Contains($script:browser)){$owned.Add($script:browser)}
    foreach($p in $owned){
      if($p -and !$p.HasExited){try{$null=$p.CloseMainWindow();if(!$p.WaitForExit(3500)){$p.Kill($true)}}catch{}}
    }
    $fixture.Dispose()
    $result | ConvertTo-Json -Depth 12 | Set-Content -LiteralPath "$resultDirectory/result.json" -Encoding utf8NoBOM
}
