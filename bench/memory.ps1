param([ValidateSet("base","adaptive","low","normal")]$Mode="base",[int]$Port=19346,[int[]]$Sizes=@(1,5,10,20,30),[int]$Rounds=3,[switch]$Settled)
$ErrorActionPreference='Stop'
. "$PSScriptRoot/tree.ps1"
$exe=if($Mode -eq 'base'){"$PSScriptRoot/runs/memory-base/AeroBrowser.exe"}else{"$PSScriptRoot/../dist/AeroBrowser.exe"}
$hash=(Get-FileHash $exe).Hash
$dir=New-Item -ItemType Directory "$PSScriptRoot/runs/mem-$Mode-$(Get-Date -Format yyyyMMdd-HHmmss)"
$log="$dir/server.log"
$server=Start-Process node -ArgumentList @("""$PSScriptRoot/server.cjs""","""$log""",$Port) -WindowStyle Hidden -PassThru
$prev=@($env:AEROBROWSER_DATA,$env:AEROBROWSER_MEASURE,$env:AEROBROWSER_BENCH_RAM)
try {
 $env:AEROBROWSER_MEASURE='1'
 $env:AEROBROWSER_BENCH_RAM=$Mode
 Write-Output "$dir"
 foreach($round in 1..$Rounds){foreach($n in $Sizes){
    $offset=($round*100+$n)*100
    $env:AEROBROWSER_DATA=(New-Item -ItemType Directory "$dir/$round-$n").FullName
    $urls=1..$n|ForEach-Object {"http://127.0.0.1:$Port/page/$($offset+$_)?bench"}
    $app=Start-Process $exe -ArgumentList $urls -PassThru
    try {
      $wait=[Diagnostics.Stopwatch]::StartNew()
      do {
       Start-Sleep -Milliseconds 250
       if($app.HasExited -or $server.HasExited -or $wait.Elapsed.TotalSeconds -gt 30){throw 'load timeout'}
       $events=@(if(Test-Path $log){Get-Content $log | ConvertFrom-Json | Where-Object { [int]$_.id -gt $offset -and $_.name -eq "load" }})
      }while($events.Count -lt $n)
      if($Settled -and $Mode -eq 'adaptive' -and $n -gt 1){
       # In this fixture each controller gets one renderer. Validate the quota
       # against the independent controller count logged at shutdown as well.
       do {
        Start-Sleep 1
        $sample=Get-TreeSample $app.Id
        if($wait.Elapsed.TotalSeconds -gt 90){throw 'Pressure did not settle'}
       }while($sample.Count -gt (6+[math]::Ceiling($n/2)))
      }
      Start-Sleep 6
      $a=Get-TreeSample $app.Id
      Start-Sleep 4
      $b=Get-TreeSample $app.Id
      $cpu=0
      foreach($id in $b.Cpu.Keys){if($a.Cpu.ContainsKey($id)){$cpu+=$b.Cpu[$id]-$a.Cpu[$id]}}
      $runtime=(Get-Process -Id @($b.Cpu.Keys) -ErrorAction SilentlyContinue|Where-Object ProcessName -eq msedgewebview2|Select-Object -First 1).MainModule.FileVersionInfo.ProductVersion
      $hidden=@(Get-Content $log|ConvertFrom-Json|Where-Object {[int]$_.id -gt $offset -and $_.name -eq "hide"})
      if(!$runtime -or $events.Count -ne $n){throw 'incomplete sample'}
      $s=[ordered]@{mode=$Mode;round=$round;n=$n;private=$b.Private;ws=$b.WS;cpu=[math]::Round($cpu*100000/(($b.Time-$a.Time)*[Environment]::ProcessorCount),4);hidden=$hidden.Count;processes=$b.Count;runtime=$runtime;hash=$hash;ms=$b.Time-$a.Time;cores=[Environment]::ProcessorCount}
    }finally{
      if(!$app.HasExited){$app.Refresh();if(!$app.CloseMainWindow() -or !$app.WaitForExit(6000)){throw "Close failed $($app.Id)"}}
    }
    if ($Mode -ne 'base'){
      $states=Get-Content "$env:AEROBROWSER_DATA/memory.json"|ConvertFrom-Json
      $s.low=$states.low
      $s.sleep=$states.sleep
      $s.unloaded=$states.unloaded
      if($Settled -and $Mode -eq 'adaptive' -and ($states.unloaded -ne [math]::Floor($n/2) -or $states.sleep+$states.unloaded -ne $n-1)){throw "unexpected states $states"}
    }
    $s.settled=[bool]$Settled
    $line=$s|ConvertTo-Json -Compress
    Add-Content "$dir/metrics.jsonl" $line
    Write-Output $line
 }}
}finally{
 if(!$server.HasExited){$server.Kill()}
 $env:AEROBROWSER_DATA,$env:AEROBROWSER_MEASURE,$env:AEROBROWSER_BENCH_RAM=$prev
}
