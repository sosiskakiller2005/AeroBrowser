if (Test-Path "$PSScriptRoot\.tools\cargo\bin\rustup.exe") {
    $env:CARGO_HOME = "$PSScriptRoot\.tools\cargo"
    $env:RUSTUP_HOME = "$PSScriptRoot\.tools\rustup"
    $env:Path = "$env:CARGO_HOME\bin;$env:Path"
}
$env:CARGO_TARGET_DIR = "$PSScriptRoot\target"
