function Get-TreeSample([int]$RootId) {
 $processes=Get-CimInstance Win32_Process -Property ProcessId,ParentProcessId
 $ids=@($RootId)
 do {
   $n=$ids.Count
   $ids+=@($processes|Where-Object {$_.ParentProcessId -in $ids -and $_.ProcessId -notin $ids}|Select-Object -ExpandProperty ProcessId)
 }while($n -ne $ids.Count)
 $tree=@(Get-Process -Id $ids -ErrorAction SilentlyContinue)
 if ($RootId -notin $tree.Id) {throw 'Root process exited'}
 $cpu=@{}
 $names=@{}
 foreach($t in $tree){$cpu[$t.Id]=$t.TotalProcessorTime.TotalSeconds;$names[[string]$t.Id]=$t.ProcessName}
 [pscustomobject]@{
  Time=[DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds()
  Count=$tree.Count
  WS=[math]::Round(($tree|Measure-Object WorkingSet64 -Sum).Sum/1MB,2)
  Private=[math]::Round(($tree|Measure-Object PrivateMemorySize64 -Sum).Sum/1MB,2)
  Cpu=$cpu
  Names=$names
 }
}
