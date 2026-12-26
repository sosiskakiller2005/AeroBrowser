param([int]$Port=18978,[int]$WaitSeconds=55,[string]$Exe="$PSScriptRoot\..\dist\AeroBrowser.exe",[switch]$Interactive)
$ErrorActionPreference='Stop'
$root=Join-Path $PSScriptRoot ("runs\account-"+(Get-Date -Format yyyyMMdd-HHmmss))
New-Item $root -ItemType Directory|Out-Null
$log=Join-Path $root 'events.txt'
$previous=$env:AEROBROWSER_DATA
$env:AEROBROWSER_DATA=Join-Path $root 'profile'
$mode=if($Interactive){'manual'}else{'auto'}
$server=Start-Process node -ArgumentList @("`"$PSScriptRoot\account.cjs`"",$Port,"`"$log`"",$mode) -WindowStyle Hidden -PassThru
try{
 Start-Sleep 1
 if($server.HasExited -or !(Test-Path $log)){throw 'Test server did not start'}
 $app=Start-Process $Exe -ArgumentList "http://127.0.0.1:$Port/login" -PassThru
 Start-Sleep $WaitSeconds
 if(!$app.HasExited){$app.Refresh();if(!$app.CloseMainWindow() -or !$app.WaitForExit(6000)){throw 'Cannot close first test window'}}
 Start-Sleep 2
 Add-Content $log 'restart'
 $app=Start-Process $Exe -PassThru
 Start-Sleep $WaitSeconds
 Get-Content $log
 Write-Output $root
}finally{
 if($app -and !$app.HasExited){$app.Refresh();[void]$app.CloseMainWindow();[void]$app.WaitForExit(5000)}
 if(!$server.HasExited){$server.Kill()}
 $env:AEROBROWSER_DATA=$previous
}
