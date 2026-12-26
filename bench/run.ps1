param(
 [ValidateSet('Edge','Firefox','AeroBrowser')][string[]]$Browsers=@('Edge','Firefox','AeroBrowser'),
 [int[]]$Counts=@(1,5,10,20),
 [int]$IdleSeconds=10,
 [int]$Port=18973,
 [int]$CloseTimeout=90,
 [string]$AeroExe,
 [switch]$MemoryOnly,
 [switch]$Collapsed,
 [switch]$CheckRestore
)
$ErrorActionPreference='Stop'
$root=Split-Path $PSScriptRoot
$run=Join-Path $PSScriptRoot ('runs\'+(Get-Date -Format yyyyMMdd-HHmmss))
New-Item $run -ItemType Directory | Out-Null
$paths=@{
 'Firefox'="$env:ProgramFiles\Mozilla Firefox\firefox.exe"
 'Edge'="${env:ProgramFiles(x86)}\Microsoft\Edge\Application\msedge.exe"
 'AeroBrowser'="$root\dist\AeroBrowser.exe"
}
if($AeroExe){$paths.AeroBrowser=(Resolve-Path -LiteralPath $AeroExe).Path}
. "$PSScriptRoot\tree.ps1"
function Read-Events([string]$name){
 if(Test-Path $log){Get-Content $log | ConvertFrom-Json | Where-Object name -eq $name | Sort-Object id -Unique}
}
$base="http://127.0.0.1:$Port"
$previous=$env:AEROBROWSER_DATA
$prevClose=$env:AEROBROWSER_BENCH_CLOSE_MS
foreach($browser in $Browsers){
 foreach($n in $Counts){
  $folder=Join-Path $run "$browser-$n"
  $profile=Join-Path $folder profile
  New-Item $profile -ItemType Directory -Force | Out-Null
  $log=Join-Path $folder events.jsonl
  $server=Start-Process node -ArgumentList @("`"$PSScriptRoot\server.cjs`"","`"$log`"",$Port) -WindowStyle Hidden -PassThru
  $app=$null
  try {
   Start-Sleep -Milliseconds 650
   if($server.HasExited){throw "Local server unavailable on $Port"}
   $env:AEROBROWSER_DATA=$profile
   if($browser -eq 'AeroBrowser' -and $n -gt 1 -and !$MemoryOnly){$env:AEROBROWSER_BENCH_CLOSE_MS=[string](($IdleSeconds+16)*1000)}
   else {$env:AEROBROWSER_BENCH_CLOSE_MS=$null}
   $urls=@(1..$n|ForEach-Object {"$base/page/${_}?bench"})
   $flags=switch($browser){
    Firefox{
     @('user_pref("browser.shell.checkDefaultBrowser", false);','user_pref("browser.aboutwelcome.enabled", false);','user_pref("startup.homepage_welcome_url","");','user_pref("browser.startup.homepage_override.mstone","ignore");','user_pref("browser.tabs.warnOnClose",false);')|Set-Content "$profile\user.js" -Encoding ascii
     @('-no-remote','-profile',"`"$profile`"")
    }
    Edge{@("--user-data-dir=`"$profile`"",'--no-first-run','--no-default-browser-check')}
    AeroBrowser{if($Collapsed){@('--group=Arctic','--collapsed')}}
   }
   $argList=@($flags | Where-Object {$_})+$urls
   $start=[DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds()
   $app=Start-Process -FilePath $paths[$browser] -ArgumentList $argList -PassThru
   $until=(Get-Date).AddSeconds(50)
   do{
    Start-Sleep -Milliseconds 300
    $loads=@(Read-Events load)
   }while($loads.Count -lt $n -and (Get-Date) -lt $until)
   if($browser -eq 'Firefox'){
    $owner=Get-CimInstance Win32_Process -Filter "name='firefox.exe'" | Where-Object {$_.CommandLine -and $_.CommandLine.Contains($profile) -and $_.CommandLine -notmatch '-contentproc'} | Select-Object -First 1
    if(!$owner){throw 'Firefox profile process missing'}
    $app=Get-Process -Id $owner.ProcessId
   }
   if($loads.Count -ne $n){throw "Loaded $($loads.Count) of $n pages"}
   Start-Sleep 5
   $a=Get-TreeSample $app.Id
   Start-Sleep $IdleSeconds
   $b=Get-TreeSample $app.Id
   $delta=0
   foreach($k in $b.Cpu.Keys){$delta+=$b.Cpu[$k]-$a.Cpu[$k]}
   $cpu=[math]::Round(100000*$delta/(($b.Time-$a.Time)*[Environment]::ProcessorCount),3)
   $after=$null
   $closed=0
   if($n -gt 1 -and !$MemoryOnly){
    if($browser -ne 'AeroBrowser'){Write-Host "$browser $n - Close all but one Arctic tab now (timeout $CloseTimeout s)"}
    if(@(Read-Events hide).Count -gt 0){throw 'Tabs were closed before sampling finished'}
    Set-Content "$folder/ready.txt" (Get-Date)
    $until=(Get-Date).AddSeconds($CloseTimeout)
    do {
     Start-Sleep -Milliseconds 250
     $closed=@(Read-Events hide).Count
    }while($closed -lt $n-1 -and (Get-Date) -lt $until)
    if($closed -eq $n-1){Start-Sleep 7}
    $closed=@(Read-Events hide).Count
    if($closed -eq $n-1){$after=Get-TreeSample $app.Id}
   }
   @($a,$b,$after)|ForEach-Object {if($_){$map=@{};foreach($k in $_.Cpu.Keys){$map[[string]$k]=$_.Cpu[$k]};$_.Cpu=$map;$_}}|ConvertTo-Json -Depth 4|Set-Content "$folder\samples.json"
   $record=[pscustomobject]@{
    Browser=$browser;Version=(Get-Item $paths[$browser]).VersionInfo.ProductVersion;Tabs=$n;Pids=$b.Count;WS_MiB=$b.WS;Private_MiB=$b.Private
    Idle_pct=$cpu;First_ms=($loads|Measure-Object time -Minimum).Minimum-$start;All_ms=($loads|Measure-Object time -Maximum).Maximum-$start
    LoadMean_ms=[math]::Round(($loads|Measure-Object value -Average).Average,1)
    Closed=$closed;WS_After=$after.WS;Private_After=$after.Private
   }
   $record|Export-Csv "$run\results.csv" -NoTypeInformation -Append -Delimiter ';'
   $record | ConvertTo-Json -Compress
   if($browser -eq 'AeroBrowser' -and $CheckRestore -and $MemoryOnly){
    $app.Refresh()
    if(!$app.CloseMainWindow() -or !$app.WaitForExit(6000)){throw 'Cannot close before restore'}
    Start-Sleep 2
    $restart=[DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds()
    $app=Start-Process -FilePath $paths.AeroBrowser -PassThru
    Start-Sleep 7
    $reloaded=@(Get-Content $log | ConvertFrom-Json | Where-Object {$_.time -ge $restart -and $_.name -eq 'load'})
    if($reloaded.Count -ne 1){throw "Expected one lazy load, got $($reloaded.Count)"}
    $sample=Get-TreeSample $app.Id
    $restore=[pscustomobject]@{Tabs=$n;Loads=$reloaded.Count;Pids=$sample.Count;WS=$sample.WS;Private=$sample.Private;Restart=$restart}
    $restore | Export-Csv "$run\restore.csv" -NoTypeInformation -Append -Delimiter ';'
    $restore | ConvertTo-Json -Compress
   }
  } catch {Write-Warning "$browser $n $_"}
  finally {
   if($app -and !$app.HasExited){
    $app.Refresh();[void]$app.CloseMainWindow()
    if(!$app.WaitForExit(4500)){
     $line=(Get-CimInstance Win32_Process -Filter "ProcessId=$($app.Id)").CommandLine
     if($line -and $line.Contains($profile)){$app.Kill()}
    }
   }
   if(!$server.HasExited){$server.Kill();$server.WaitForExit()}
   $env:AEROBROWSER_DATA=$previous
   $env:AEROBROWSER_BENCH_CLOSE_MS=$prevClose
  }
  Start-Sleep 2
 }
}
Write-Output $run
