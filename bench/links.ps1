param([int]$Port=19728,[switch]$Https)
$ErrorActionPreference='Stop'
$root=Split-Path $PSScriptRoot
$exe=(Resolve-Path "$root\dist\AeroBrowser.exe").Path
$dir=Join-Path $PSScriptRoot ('runs\links-'+(Get-Date -Format yyyyMMdd-HHmmss))
New-Item $dir -ItemType Directory | Out-Null
$base="http://127.0.0.1:$Port"
$log=Join-Path $dir 'events.jsonl'
$previous=$env:AEROBROWSER_DATA
$measure=$env:AEROBROWSER_MEASURE
$instances=[Collections.Generic.List[Diagnostics.Process]]::new()
function Start-LinkTest([string[]]$Params) {
    $p=Start-Process -FilePath $exe -ArgumentList $Params -PassThru
    $instances.Add($p)
    return $p
}
function Wait-Forwarder($p,[int]$code=0){
    if(!$p.WaitForExit(22000) -or $p.ExitCode -ne $code){throw "Unexpected link sender result $($p.Id) $($p.ExitCode)"}
}
function Wait-Loads([int[]]$Ids){
    $limit=(Get-Date).AddSeconds(30)
    do{
        Start-Sleep -Milliseconds 250
        if(Test-Path $log){
            $loaded=@(Get-Content $log | ConvertFrom-Json | Where-Object name -eq 'load' | ForEach-Object {[int]$_.id})
            if(@($Ids | Where-Object {$_ -notin $loaded}).Count -eq 0){return}
        }
    }while((Get-Date) -lt $limit)
    throw "Timeout for $Ids, loaded $loaded"
}
function Get-PrimaryProcess{
    $live=@($instances|Where-Object {!$_.HasExited})
    if($live.Count -ne 1){throw "Expected one primary, saw $($live.Count)"}
    $primary=$live[0]
    $hosts=@(Get-CimInstance Win32_Process -Filter "Name='msedgewebview2.exe'" |
        Where-Object {$_.ParentProcessId -eq $primary.Id -and $_.CommandLine -notmatch '--type='})
    if($hosts.Count -ne 1){throw "Expected one WebView2 browser process, saw $($hosts.Count)"}
    Write-Host "AeroBrowser PID $($primary.Id), WebView2 browser PID $($hosts[0].ProcessId)"
    return $primary
}
function Stop-LinkTest($p){
    $p.Refresh()
    if(!$p.HasExited -and (!$p.CloseMainWindow() -or !$p.WaitForExit(8000))){throw 'Test window did not close'}
}
function Test-Session([string]$phase){
    $options=@()
    if($Https){$options+='https'}
    node "$PSScriptRoot\verify-links.cjs" $env:AEROBROWSER_DATA $base $phase @options
    if($LASTEXITCODE){throw "SQLite check failed for $phase"}
}
$server=Start-Process node -ArgumentList @('"'+"$PSScriptRoot\server.cjs"+'"',('"'+$log+'"'),$Port) -WindowStyle Hidden -PassThru
try{
    $env:AEROBROWSER_MEASURE='1'
    $env:AEROBROWSER_DATA=Join-Path $dir 'session'
    Start-Sleep -Milliseconds 700
    if($server.HasExited){throw "Port $Port unavailable"}
    $seed=Start-LinkTest @('--group=Links','--collapsed',"$base/page/1","$base/page/2")
    Wait-Loads (1..2)
    Stop-LinkTest $seed
    $main=Start-LinkTest @('--open-url',"$base/page/3")
    Wait-Loads 3
    $first=Get-PrimaryProcess
    $senders=4..9|ForEach-Object {Start-LinkTest @('--open-url',"$base/page/$_")}
    foreach($p in $senders){Wait-Forwarder $p}
    Wait-Forwarder (Start-LinkTest @("$base/page/10","$base/page/11"))
    Wait-Loads (3..11)
    foreach($bad in @('file:///not-allowed','javascript:void(0)','--unregister','https://user:secret@example.invalid/')){
        Wait-Forwarder (Start-LinkTest @('--open-url',$bad)) 1
    }
    if($Https){
        Wait-Forwarder (Start-LinkTest @('--open-url','https://example.com/'))
        Start-Sleep 9
    }
    if((Get-PrimaryProcess).Id -ne $first.Id){throw 'Primary changed'}
    Stop-LinkTest $main
    Test-Session warm
    if($Https){
        $cold=Start-LinkTest @('--open-url','https://example.org/')
        Start-Sleep 10
        Stop-LinkTest (Get-PrimaryProcess)
        Test-Session cold
    }
    $env:AEROBROWSER_DATA=Join-Path $dir 'race'
    $race=31..36|ForEach-Object {Start-LinkTest @('--open-url',"$base/page/$_")}
    Wait-Loads (31..36)
    Start-Sleep -Milliseconds 800
    $winner=Get-PrimaryProcess
    foreach($p in $race){if($p.Id -ne $winner.Id){Wait-Forwarder $p}}
    Stop-LinkTest $winner
    Test-Session simultaneous
    $events=@(Get-Content $log|ConvertFrom-Json|Where-Object name -eq 'load')
    if($events.Count -ne 17){throw 'Unexpected repeat or eager restoration'}
    Write-Output "17 unique local pages loaded once. $dir"
}finally{
    foreach($p in $instances){if(!$p.HasExited){$p.Refresh();$null=$p.CloseMainWindow()}}
    if(!$server.HasExited){$server.Kill()}
    $env:AEROBROWSER_DATA=$previous
    $env:AEROBROWSER_MEASURE=$measure
}
