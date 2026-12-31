param([ValidateSet("base","adaptive","low","cycles","safety","developer")]$Mode,[int]$Rounds=3)
$ErrorActionPreference='Stop'
$root=Split-Path $PSScriptRoot
. "$root/env.ps1"
$manifest="$root/Cargo.toml"
$test="ram_latency"
if($Mode -eq "base"){
 $base="$PSScriptRoot/runs/memory-base"
 $manifest="$base/Cargo.toml"
 if(!(Test-Path $manifest)){throw "A frozen baseline source snapshot is required"}
 Copy-Item "$root/src/ram_tests.rs" "$base/src/"
 if(!(Select-String -Quiet -SimpleMatch 'mod ram;' "$base/src/feature_tests.rs")){
  Add-Content "$base/src/feature_tests.rs" '
#[path="ram_tests.rs"]
mod ram;
fn prepare_switch(_: &mut App,mode:&str){assert_eq!(mode,"base");}'
 }
}
if($Mode -in 'cycles','safety'){$test="ram_$Mode";$Rounds=1}
if($Mode -eq 'developer'){$test='developer_evergreen';$Rounds=1}
$folder=New-Item -ItemType Directory "$PSScriptRoot/runs/$Mode-lab-$(Get-Date -Format yyyyMMdd-HHmmss)"
$prev=@($env:AERO_TEST_DIR,$env:AERO_MODE,$env:AEROBROWSER_DATA,$env:AEROBROWSER_MEASURE)
$env:AERO_MODE=$Mode
$env:AERO_TEST_DIR=$folder.FullName
$env:AEROBROWSER_DATA=$folder.FullName
$env:AEROBROWSER_MEASURE='1'
$server=Start-Process node -ArgumentList @("""$PSScriptRoot/server.cjs""","""$folder/events.log""",19348) -WindowStyle Hidden -PassThru
try{
 Write-Output $folder.FullName
 Start-Sleep -Milliseconds 650
 foreach($round in 1..$Rounds){
   if($server.HasExited){throw "test server exited"}
   cargo test --release --locked --manifest-path $manifest $test -- --ignored --nocapture --test-threads=1
   if($LASTEXITCODE){throw "Failed $test"}
 }
}finally{
 if(!$server.HasExited){$server.Kill()}
 $env:AERO_TEST_DIR,$env:AERO_MODE,$env:AEROBROWSER_DATA,$env:AEROBROWSER_MEASURE=$prev
}
