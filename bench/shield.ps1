param([int]$Port=18984,[int]$Seconds=6,[string]$AeroExe)
$ErrorActionPreference='Stop'
$root=Split-Path $PSScriptRoot
$folder=Join-Path $PSScriptRoot ('runs\shield-'+(Get-Date -Format yyyyMMdd-HHmmss))
New-Item $folder -ItemType Directory|Out-Null
$exe=Join-Path $root dist\AeroBrowser.exe
if($AeroExe){$exe=(Resolve-Path $AeroExe).Path}
$prev=$env:AEROBROWSER_DATA
$measure=$env:AEROBROWSER_MEASURE
$env:AEROBROWSER_MEASURE='1'
$report=[ordered]@{sha256=(Get-FileHash $exe).Hash;cases=@()}
try{
 foreach($mode in 'off','on','exception','ads-only','privacy-only'){
 $profile=Join-Path $folder $mode
 New-Item $profile -ItemType Directory|Out-Null
 $env:AEROBROWSER_DATA=$profile
 $log=Join-Path $profile 'paths.txt'
 $server=Start-Process node -ArgumentList @("`"$PSScriptRoot\shield-site.cjs`"","`"$log`"",$Port) -WindowStyle Hidden -PassThru
 try{
 node "$PSScriptRoot\shield-config.cjs" $mode
 Start-Sleep -Milliseconds 400
 if($LASTEXITCODE -ne 0 -or $server.HasExited){throw 'Node with node:sqlite and free loopback port required'}
 $app=Start-Process $exe -ArgumentList "http://127.0.0.1:$Port/test" -PassThru
 Start-Sleep $Seconds
 $app.Refresh()
 if($app.HasExited -or !$app.CloseMainWindow() -or !$app.WaitForExit(7000) -or $app.ExitCode -ne 0){throw 'Failed to close test browser'}
 $stats=Get-Content "$profile\traffic-0.json" -Raw|ConvertFrom-Json
 $paths=Get-Content $log
 Write-Output "$mode $stats $paths"
 $deny=@()
 if($mode -in 'on','ads-only'){$deny+='/bottomads.js','/banner_ads/banner.png'}
 if($mode -in 'on','privacy-only'){$deny+='/track.gif'}
 foreach($path in '/test','/article.js','/normal.png','/submit','/ok','/bottomads.js','/banner_ads/banner.png','/track.gif'){
   if(($path -in $paths) -eq ($path -in $deny)){throw "$mode unexpected server log for $path"}
 }
 if($stats.blocked -ne $deny.Count -or $stats.status -ne 200 -or $stats.network -ne $paths.Count){throw 'Unexpected stats'}
 $report.cases+=[ordered]@{mode=$mode;stats=$stats;paths=$paths}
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
