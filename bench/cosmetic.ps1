param([int]$Port=18986,[int]$Seconds=6,[string]$AeroExe)
$ErrorActionPreference='Stop'
$root=Split-Path $PSScriptRoot
$folder=Join-Path $PSScriptRoot ('runs\cosmetic-'+(Get-Date -Format yyyyMMdd-HHmmss))
New-Item $folder -ItemType Directory|Out-Null
$exe=Join-Path $root dist\AeroBrowser.exe
if($AeroExe){$exe=(Resolve-Path $AeroExe).Path}
$prev=$env:AEROBROWSER_DATA
$measure=$env:AEROBROWSER_MEASURE
$env:AEROBROWSER_MEASURE='1'
$report=[ordered]@{sha256=(Get-FileHash $exe).Hash;cases=@()}
try{
 foreach($mode in 'full','on','network','bypass','generic-exception','off'){
 $profile=Join-Path $folder $mode
 New-Item $profile -ItemType Directory|Out-Null
 $env:AEROBROWSER_DATA=$profile
 $log=Join-Path $profile 'layout.jsonl'
 $ip=if($mode -eq 'generic-exception'){'127.0.0.1'}else{'127.0.0.2'}
 $server=Start-Process node -ArgumentList @("`"$PSScriptRoot\cosmetic-site.cjs`"","`"$log`"",$ip,$Port) -WindowStyle Hidden -PassThru
 try{
 node "$PSScriptRoot\shield-config.cjs" $mode
 Start-Sleep -Milliseconds 400
 if($LASTEXITCODE -ne 0 -or $server.HasExited){throw 'Node with node:sqlite and free loopback port required'}
 $app=Start-Process $exe -ArgumentList "http://${ip}:$Port/test" -PassThru
 Start-Sleep $Seconds
 $app.Refresh()
 if($app.HasExited -or !$app.CloseMainWindow() -or !$app.WaitForExit(7000) -or $app.ExitCode -ne 0){throw 'Failed to close test browser'}
 $stats=Get-Content "$profile\traffic-0.json" -Raw|ConvertFrom-Json
 $events=Get-Content $log | ConvertFrom-Json
 $early=($events | Where-Object phase -eq first).flags
 $late=($events | Where-Object phase -eq late).flags
 Write-Output "$mode first=$early late=$late $stats"
 $expected=switch($mode){'full'{'111101'} 'on'{'110101'} default{'000001'}}
 if($late -ne $expected -or $early -ne $expected.Remove(3,1).Insert(3,'0') -or $stats.status -ne 200){throw "Unexpected layout for $mode"}
 $report.cases+=[ordered]@{mode=$mode;stats=$stats;early=$early;late=$late}
 }finally{
   if($app -and !$app.HasExited){$app.Refresh();[void]$app.CloseMainWindow()}
   if(!$server.HasExited){$server.Kill();$server.WaitForExit()}
 }
 }
 $report|ConvertTo-Json -Depth 6|Set-Content "$folder/results.json" -Encoding utf8
 Write-Output "PASS $folder"
}finally{
 $env:AEROBROWSER_DATA=$prev
 $env:AEROBROWSER_MEASURE=$measure
}
