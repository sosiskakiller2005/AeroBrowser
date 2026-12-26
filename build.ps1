$ErrorActionPreference = 'Stop'
Push-Location $PSScriptRoot
try {
    . .\env.ps1
    function Invoke-CargoStep {
        & cargo @args
        if ($LASTEXITCODE -ne 0) { throw "cargo $args failed ($LASTEXITCODE)" }
    }
    $version = rustc -vV
    if ($version -notcontains 'host: x86_64-pc-windows-msvc') { throw 'Requires Rust x86_64-pc-windows-msvc' }
    Invoke-CargoStep fmt --check
    Invoke-CargoStep clippy --locked --all-targets '--' -D warnings
    Invoke-CargoStep test --locked
    Invoke-CargoStep build --release --locked
    New-Item -ItemType Directory -Force dist | Out-Null
    $final = Join-Path $PWD 'dist\AeroBrowser.exe'
    try {
        [IO.File]::Copy("$env:CARGO_TARGET_DIR\release\AeroBrowser.exe", $final, $true)
    } catch { throw "Release built. Cannot update $final. Close AeroBrowser and repeat. $_" }
    Copy-Item -LiteralPath 'filters\NOTICE.md','filters\MPL-2.0.txt' -Destination 'dist' -Force
    Get-Item $final
} finally { Pop-Location }

