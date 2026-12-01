param(
    [string]$Exe = "target\release\nib-app.exe",
    [ValidateRange(1, 100)]
    [int]$Runs = 20,
    [int]$CooldownMs = 500,
    [double]$Seconds = 2.0,
    [string]$OutFile = "docs\metrics\m4-startup-final.json"
)

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

$exePath = [System.IO.Path]::GetFullPath((Join-Path $root $Exe))
$outPath = [System.IO.Path]::GetFullPath((Join-Path $root $OutFile))
$probeDir = Join-Path $root "target\m4-startup"
New-Item -ItemType Directory -Force -Path (Split-Path -Parent $outPath), $probeDir | Out-Null
if (-not (Test-Path -LiteralPath $exePath)) {
    throw "Missing $exePath. Build nib-app in release mode first."
}

function Get-Percentile {
    param([double[]]$Values, [double]$Quantile)
    if ($Values.Count -eq 0) {
        return 0.0
    }
    $sorted = @($Values | Sort-Object)
    $index = [Math]::Min($sorted.Count - 1, [Math]::Round(($sorted.Count - 1) * $Quantile))
    return [double]$sorted[$index]
}

function Get-Phase {
    param($Phases, [string]$Name)
    $match = $Phases | Where-Object { $_.name -eq $Name } | Select-Object -First 1
    if ($null -eq $match) {
        return $null
    }
    return [double]$match.ms
}

$rows = @()
$oldSession = $env:NIB_NO_SESSION
$env:NIB_NO_SESSION = "1"
try {
    for ($index = 0; $index -lt $Runs; $index++) {
        $stamp = [DateTimeOffset]::Now.ToUnixTimeMilliseconds()
        $summaryPath = Join-Path $probeDir "summary-$index-$stamp.json"
        $phasePath = Join-Path $probeDir "phases-$index-$stamp.json"
        $env:NIB_PROBE_SUMMARY = $summaryPath
        $env:NIB_PHASE_SUMMARY = $phasePath

        $startInfo = [System.Diagnostics.ProcessStartInfo]::new()
        $startInfo.FileName = $exePath
        $startInfo.Arguments = "--probe=shell --english --theme=light --seconds=$Seconds"
        $startInfo.WorkingDirectory = $root
        $startInfo.UseShellExecute = $false
        $process = [System.Diagnostics.Process]::Start($startInfo)
        $started = [DateTimeOffset]::new($process.StartTime.ToUniversalTime())
        if (-not $process.WaitForExit(15000)) {
            $process.Kill()
            throw "startup run $index did not exit"
        }
        if ($process.ExitCode -ne 0) {
            throw "startup run $index exited with $($process.ExitCode)"
        }
        if (-not (Test-Path -LiteralPath $summaryPath)) {
            throw "startup run $index did not write a summary"
        }
        if (-not (Test-Path -LiteralPath $phasePath)) {
            throw "startup run $index did not write phases"
        }

        $summary = Get-Content -LiteralPath $summaryPath -Raw | ConvertFrom-Json
        $phases = Get-Content -LiteralPath $phasePath -Raw | ConvertFrom-Json
        $firstFrame = [DateTimeOffset]::FromUnixTimeMilliseconds(
            [long]$summary.first_frame_unix_ms
        )
        $preMain = [double]$summary.pre_main_ms
        $startup = [double]$summary.startup_ms
        $windowCreated = Get-Phase $phases "window_created"
        $renderTarget = Get-Phase $phases "hwnd_render_target"
        $firstFramePhase = Get-Phase $phases "first_frame"
        $rows += [pscustomobject]@{
            run = $index
            pre_main_ms = [Math]::Round($preMain, 3)
            window_created_ms = if ($null -eq $windowCreated) { $null } else { [Math]::Round($windowCreated, 3) }
            render_target_ms = if ($null -eq $renderTarget) { $null } else { [Math]::Round($renderTarget, 3) }
            first_frame_phase_ms = if ($null -eq $firstFramePhase) { $null } else { [Math]::Round($firstFramePhase, 3) }
            startup_ms = [Math]::Round($startup, 3)
            internal_total_ms = [Math]::Round($preMain + $startup, 3)
            cold_start_ms = [Math]::Round(($firstFrame - $started).TotalMilliseconds, 3)
            private_mb = [Math]::Round([double]$summary.private_mb, 2)
            ws_mb = [Math]::Round([double]$summary.ws_mb, 2)
        }
        Write-Host ("run {0,2}: pre={1,7:F1} app={2,7:F1} cold={3,7:F1} ms" -f `
            $index, $rows[-1].pre_main_ms, $rows[-1].startup_ms, $rows[-1].cold_start_ms)
        if ($index + 1 -lt $Runs -and $CooldownMs -gt 0) {
            Start-Sleep -Milliseconds $CooldownMs
        }
    }
} finally {
    if ($null -eq $oldSession) {
        Remove-Item Env:\NIB_NO_SESSION -ErrorAction SilentlyContinue
    } else {
        $env:NIB_NO_SESSION = $oldSession
    }
    Remove-Item Env:\NIB_PROBE_SUMMARY, Env:\NIB_PHASE_SUMMARY -ErrorAction SilentlyContinue
}

$preMain = @($rows.pre_main_ms)
$startup = @($rows.startup_ms)
$internal = @($rows.internal_total_ms)
$cold = @($rows.cold_start_ms)
$windowCreated = @($rows.window_created_ms)
$renderTarget = @($rows.render_target_ms)
$exeInfo = Get-Item -LiteralPath $exePath
$report = [pscustomobject]@{
    generated_at = (Get-Date).ToString("o")
    runs = $Runs
    executable = [pscustomobject]@{
        path = $exeInfo.FullName
        bytes = $exeInfo.Length
        sha256 = (Get-FileHash -LiteralPath $exePath -Algorithm SHA256).Hash
    }
    scope = "first_frame_unix_ms - Process.StartTime; internal_total = pre_main_ms + startup_ms"
    cold_start_p50_ms = [Math]::Round((Get-Percentile $cold 0.50), 3)
    cold_start_p95_ms = [Math]::Round((Get-Percentile $cold 0.95), 3)
    cold_start_min_ms = [Math]::Round(($cold | Measure-Object -Minimum).Minimum, 3)
    cold_start_max_ms = [Math]::Round(($cold | Measure-Object -Maximum).Maximum, 3)
    pre_main_p50_ms = [Math]::Round((Get-Percentile $preMain 0.50), 3)
    pre_main_p95_ms = [Math]::Round((Get-Percentile $preMain 0.95), 3)
    startup_p50_ms = [Math]::Round((Get-Percentile $startup 0.50), 3)
    startup_p95_ms = [Math]::Round((Get-Percentile $startup 0.95), 3)
    internal_total_p50_ms = [Math]::Round((Get-Percentile $internal 0.50), 3)
    internal_total_p95_ms = [Math]::Round((Get-Percentile $internal 0.95), 3)
    window_created_p50_ms = [Math]::Round((Get-Percentile $windowCreated 0.50), 3)
    window_created_p95_ms = [Math]::Round((Get-Percentile $windowCreated 0.95), 3)
    render_target_p50_ms = [Math]::Round((Get-Percentile $renderTarget 0.50), 3)
    render_target_p95_ms = [Math]::Round((Get-Percentile $renderTarget 0.95), 3)
    rows = $rows
}
$report | ConvertTo-Json -Depth 6 | Set-Content -LiteralPath $outPath -Encoding utf8
$report | ConvertTo-Json -Depth 3
