param(
    [switch]$SkipBench
)

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root
$cargo = Join-Path $env:USERPROFILE ".cargo\bin\cargo.exe"

& $cargo fmt --all -- --check
if ($LASTEXITCODE -ne 0) { throw "cargo fmt failed" }
& $cargo clippy --workspace --all-targets -- -D warnings
if ($LASTEXITCODE -ne 0) { throw "cargo clippy failed" }
& $cargo test --workspace
if ($LASTEXITCODE -ne 0) { throw "cargo test failed" }
if (-not $SkipBench) {
    powershell -NoProfile -ExecutionPolicy Bypass -File (Join-Path $root "scripts\bench_gate.ps1")
    if ($LASTEXITCODE -ne 0) { throw "bench gate failed" }
}
Write-Output "CI checks passed"
