param([string]$AeroExe,[int]$Settle=25,[int]$Observe=10,
 [string[]]$Urls=@('https://arstechnica.com/','https://www.theguardian.com/international','https://www.tomshardware.com/'))
$ErrorActionPreference='Stop'
. "$PSScriptRoot\tree.ps1"
$root=Split-Path $PSScriptRoot
$exe=Join-Path $root dist\AeroBrowser.exe
if($AeroExe){$exe=(Resolve-Path $AeroExe).Path}
$folder=Join-Path $PSScriptRoot ('runs\css-bench-'+(Get-Date -Format yyyyMMdd-HHmmss))
New-Item $folder -ItemType Directory | Out-Null
$prev=$env:AEROBROWSER_DATA
$measure=$env:AEROBROWSER_MEASURE
$env:AEROBROWSER_MEASURE='1'
$report=[ordered]@{sha256=(Get-FileHash $exe).Hash;pages=$Urls;settle=$Settle;observe=$Observe;cores=[Environment]::ProcessorCount;runs=@()}
function Invoke-BrowserSample($name,$mode,$blank){
 $profile=Join-Path $folder $name
 New-Item $profile -ItemType Directory | Out-Null
 $env:AEROBROWSER_DATA=$profile
 node "$PSScriptRoot\shield-config.cjs" $mode
 if($LASTEXITCODE -ne 0){throw 'Cannot seed profile'}
 if(!$blank -and $mode -ne 'off'){Copy-Item "$folder\blank-$mode\filters.sqlite3" $profile}
 $app=if($blank){Start-Process $exe -PassThru}else{Start-Process $exe -ArgumentList $Urls -PassThru}
 try{
   if($blank){Start-Sleep 4}else{Start-Sleep $Settle}
   $a=Get-TreeSample $app.Id
   if($blank){Start-Sleep 2}else{Start-Sleep $Observe}
   $b=Get-TreeSample $app.Id
   $cpu=0.0
   foreach($key in $b.Cpu.Keys){$cpu+=$b.Cpu[$key]-[double]$a.Cpu[$key]}
   $cpu=[math]::Round(100000*$cpu/($b.Time-$a.Time)/[Environment]::ProcessorCount,3)
   $app.Refresh()
   if(!$app.CloseMainWindow() -or !$app.WaitForExit(9000) -or $app.ExitCode -ne 0){throw "Could not close $name"}
   $tabs=@(Get-ChildItem "$profile\traffic-*.json"|Sort-Object Name|ForEach-Object{Get-Content $_ -Raw|ConvertFrom-Json})
   if(!$blank -and $tabs.Count -ne $Urls.Count){throw "Wrong tab count $name"}
   foreach($snap in @($a,$b)){
      $map=@{}
      foreach($k in $snap.Cpu.Keys){$map[[string]$k]=$snap.Cpu[$k]}
      $snap.Cpu=$map
   }
   $cpuBefore=[math]::Round(($a.Cpu.Values | Measure-Object -Sum).Sum,3)
   $sample=[ordered]@{name=$name;cpuSecondsFirst=$cpuBefore;mode=$mode;processes=$b.Count;WS=$b.WS;Private=$b.Private;cpu=$cpu;elapsedMs=$b.Time-$a.Time;tabs=$tabs;first=$a;last=$b}
   $report.runs+=$sample
   $report|ConvertTo-Json -Depth 9|Set-Content "$folder\samples.json" -Encoding utf8
   Write-Output "$name $($b.Count) WS=$($b.WS) Private=$($b.Private) CPU=$cpu"
   $tabs|Format-Table|Out-String|Write-Output
 }finally{
   if(!$app.HasExited){$app.Refresh();[void]$app.CloseMainWindow()}
 }
}
try{
 Write-Output $folder
 Invoke-BrowserSample blank-off off $true
 Invoke-BrowserSample blank-network network $true
 Invoke-BrowserSample blank-full full $true
 Invoke-BrowserSample off1 off $false
 Invoke-BrowserSample network1 network $false
 Invoke-BrowserSample full1 full $false
 Invoke-BrowserSample full2 full $false
 Invoke-BrowserSample network2 network $false
 Invoke-BrowserSample off2 off $false
}finally{
 $env:AEROBROWSER_DATA=$prev
 $env:AEROBROWSER_MEASURE=$measure
}
