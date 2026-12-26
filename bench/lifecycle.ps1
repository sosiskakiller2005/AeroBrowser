# Isolated integration test of real WebView2 navigation and suspension.
param([int]$Port=18976)
$ErrorActionPreference='Stop'
$root=Split-Path $PSScriptRoot
$folder=Join-Path $PSScriptRoot ('runs\lifecycle-'+(Get-Date -Format yyyyMMdd-HHmmss))
New-Item $folder -ItemType Directory|Out-Null
$log=Join-Path $folder events.jsonl
$exe=Join-Path $root dist\AeroBrowser.exe
$prev=$env:AEROBROWSER_DATA
$env:AEROBROWSER_DATA=$folder
$server=Start-Process node -ArgumentList @("`"$PSScriptRoot\server.cjs`"","`"$log`"",$Port) -WindowStyle Hidden -PassThru
function Close-TestInstance($process){
 if($process.HasExited){throw "Unexpected exit $($process.ExitCode)"}
 $process.Refresh()
 if(!$process.CloseMainWindow() -or !$process.WaitForExit(6000)){throw "Timeout closing $($process.Id)"}
 if($process.ExitCode -ne 0){throw "Unexpected code $($process.ExitCode)"}
}
function Read-PageEvents($kind){
 Get-Content $log | ConvertFrom-Json | Where-Object name -eq $kind | ForEach-Object {[int]$_.id} | Sort-Object
}
try{
 node -e "const {DatabaseSync}=require('node:sqlite');const db=new DatabaseSync(process.env.AEROBROWSER_DATA+'/browser.sqlite3');db.exec('CREATE TABLE options(id INTEGER PRIMARY KEY,dark INTEGER,engine INTEGER,sleep INTEGER,discard INTEGER); INSERT INTO options VALUES(1,1,1,3,8)');db.close()"
 if($LASTEXITCODE -ne 0 -or $server.HasExited){throw 'Node.js with node:sqlite and a free port required'}
 $base="http://127.0.0.1:$Port/page"
 $app=Start-Process $exe -ArgumentList @("$base/1","$base/2","$base/3?draft") -PassThru
 Start-Sleep 13
 $loads=@(Read-PageEvents 'load')
 $hides=@(Read-PageEvents 'hide')
 $cookies=@(Read-PageEvents 'cookie')
 Write-Output "load=$loads cookie=$cookies hide=$hides"
 if("$loads" -ne '1 2 3' -or "$cookies" -ne '1 2 3' -or "$hides" -ne '2'){throw 'Expected only the unedited background tab to be discarded'}
 Close-TestInstance $app
 Start-Sleep 2
 $start=[DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds()
 $app=Start-Process $exe -PassThru
 Start-Sleep 6
 $restored=@(Get-Content $log|ConvertFrom-Json|Where-Object {$_.time -ge $start -and $_.name -eq 'load'}|Select-Object -ExpandProperty id)
 Write-Output "restored=$restored"
 if("$restored" -ne '1'){throw 'Expected only the selected tab to load'}
 Close-TestInstance $app
 node -e "const {DatabaseSync}=require('node:sqlite');const db=new DatabaseSync(process.env.AEROBROWSER_DATA+'/browser.sqlite3',{readOnly:true});require('node:assert').equal(db.prepare('SELECT count(*) AS n FROM tabs').get().n,3);db.close()"
 if($LASTEXITCODE -ne 0){throw 'Expected three tab records'}
 Write-Output "PASS $folder"
}finally{
 if($app -and !$app.HasExited){$app.Refresh();[void]$app.CloseMainWindow()}
 if(!$server.HasExited){$server.Kill()}
 $env:AEROBROWSER_DATA=$prev
}
