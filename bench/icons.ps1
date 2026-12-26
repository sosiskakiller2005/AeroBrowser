# Two real runs. The second one must start only the active page.
param([int]$Port=18981,[int]$Seconds=15)
$ErrorActionPreference='Stop'
$root=Split-Path $PSScriptRoot
$folder=Join-Path $PSScriptRoot ('runs\icons-'+(Get-Date -Format yyyyMMdd-HHmmss))
New-Item $folder -ItemType Directory|Out-Null
$log=Join-Path $folder events.jsonl
$exe=Join-Path $root dist\AeroBrowser.exe
$prev=$env:AEROBROWSER_DATA
$env:AEROBROWSER_DATA=$folder
$server=Start-Process node -ArgumentList @("`"$PSScriptRoot\server.cjs`"","`"$log`"",$Port) -WindowStyle Hidden -PassThru
function Close-IconsTest($process){
 $process.Refresh()
 if($process.HasExited -or !$process.CloseMainWindow() -or !$process.WaitForExit(6000) -or $process.ExitCode -ne 0){throw 'Test browser did not exit normally'}
}
function Test-IconsCache {
 node -e "const {DatabaseSync}=require('node:sqlite');const db=new DatabaseSync(process.env.AEROBROWSER_DATA+'/favicons.sqlite3',{readOnly:true}); const rows=db.prepare('SELECT hex(substr(pixels,2113,4)) AS center,length(pixels) AS bytes FROM icons').all();console.log(rows);const a=require('node:assert/strict');a.equal(rows.length,3);a.equal(new Set(rows.map(r=>r.center)).size,2);a.equal(rows.filter(r=>parseInt(r.center.slice(0,2),16)<105 && parseInt(r.center.slice(4,6),16)>230).length,2);a.ok(rows.every(r=>r.bytes===4096));db.close()"
 if($LASTEXITCODE -ne 0){throw 'Unexpected icon data'}
}
try{
 node -e "const {DatabaseSync}=require('node:sqlite');const db=new DatabaseSync(process.env.AEROBROWSER_DATA+'/browser.sqlite3');db.exec('CREATE TABLE options(id INTEGER PRIMARY KEY,dark INTEGER,engine INTEGER,sleep INTEGER,discard INTEGER); INSERT INTO options VALUES(1,0,1,3,9)');db.close()"
 if($LASTEXITCODE -ne 0 -or $server.HasExited){throw 'Requires node:sqlite and a free port'}
 $base="http://127.0.0.1:$Port/page"
 $app=Start-Process $exe -ArgumentList @('--group=Arctic',"$base/1?icon=aero","$base/2?icon=change","$base/3?icon=sun","$base/4") -PassThru
 Start-Sleep $Seconds
 Close-IconsTest $app
 Test-IconsCache
 $events=Get-Content $log | ConvertFrom-Json
 $hidden=$events | Where-Object name -eq hide | ForEach-Object {[int]$_.id} | Sort-Object -Unique
 Write-Output "pagehide=$hidden"
 $loads=$events | Where-Object name -eq load | ForEach-Object {[int]$_.id} | Sort-Object
 if("$loads" -ne '1 2 3 4'){throw "Unexpected loads $loads"}
 node -e "const {DatabaseSync}=require('node:sqlite');const db=new DatabaseSync(process.env.AEROBROWSER_DATA+'/browser.sqlite3');db.exec('UPDATE options SET dark=1');db.close()"
 if($LASTEXITCODE -ne 0){throw 'Could not change test theme'}
 Start-Sleep 2
 $start=[DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds()
 $app=Start-Process $exe -PassThru
 Start-Sleep $Seconds
 Close-IconsTest $app
 Test-IconsCache
 $restored=@(Get-Content $log|ConvertFrom-Json|Where-Object {$_.time -ge $start -and $_.name -eq 'load'}|Select-Object -ExpandProperty id)
 if("$restored" -ne '1'){throw "Unexpected restored loads $restored"}
 Write-Output "PASS $folder loads=$loads restored=$restored"
}finally{
 if($app -and !$app.HasExited){$app.Refresh();[void]$app.CloseMainWindow()}
 if(!$server.HasExited){$server.Kill()}
 $env:AEROBROWSER_DATA=$prev
}
