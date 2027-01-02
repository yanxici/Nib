param(
    [switch]$SkipBench
)

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

$cargoHome = if (-not [string]::IsNullOrWhiteSpace($env:CARGO_HOME)) {
    $env:CARGO_HOME
} else {
    Join-Path $env:USERPROFILE ".cargo"
}
$cargo = Join-Path $cargoHome "bin\cargo.exe"
if (-not (Test-Path -LiteralPath $cargo)) {
    $cmd = Get-Command cargo -ErrorAction Stop
    $cargo = $cmd.Source
}

function Invoke-Step {
    param(
        [string]$Label,
        [string[]]$CargoArgs
    )
    Write-Output "==> $Label"
    & $cargo @CargoArgs
    if ($LASTEXITCODE -ne 0) {
        throw "$Label failed (exit $LASTEXITCODE)"
    }
}

Invoke-Step "cargo fmt --all -- --check" @("fmt", "--all", "--", "--check")
Invoke-Step "cargo clippy --workspace --all-targets -- -D warnings" @("clippy", "--workspace", "--all-targets", "--", "-D", "warnings")
Invoke-Step "cargo test --workspace" @("test", "--workspace")
Invoke-Step "cargo test -p nib-app-core" @("test", "-p", "nib-app-core")
Invoke-Step "cargo test -p gpui_platform_windows" @("test", "-p", "gpui_platform_windows")
Invoke-Step "cargo test -p gpui_platform_windows -- --test-threads=1" @("test", "-p", "gpui_platform_windows", "--", "--test-threads=1")
Invoke-Step "cargo test -p gpui_renderer_d3d11" @("test", "-p", "gpui_renderer_d3d11")
Invoke-Step "cargo build -p nib-desktop" @("build", "-p", "nib-desktop")

if (-not $SkipBench) {
    Write-Output "==> bench_gate.ps1"
    powershell -NoProfile -ExecutionPolicy Bypass -File (Join-Path $root "scripts\bench_gate.ps1")
    if ($LASTEXITCODE -ne 0) { throw "bench gate failed" }
}

Write-Output "CI checks passed"
