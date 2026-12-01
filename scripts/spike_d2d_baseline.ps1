param(
    [string]$Exe = "spikes\nib-spike-win32-d2d\target\release\nib-spike-win32-d2d.exe",
    [int]$ColdRuns = 10,
    [int]$IdleSeconds = 8,
    [string[]]$Modes = @(
        "baseline-win32",
        "baseline-d2d",
        "baseline-dwrite",
        "baseline-d2d-software",
        "baseline-dwrite-software"
    ),
    [string]$OutFile = "baseline.json"
)

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

$exePath = [System.IO.Path]::GetFullPath((Join-Path $root $Exe))
if (-not (Test-Path -LiteralPath $exePath)) {
    throw "Missing $exePath. Build the Direct2D spike in release mode first."
}

$probeDir = Join-Path $root "target\spike-win32-d2d"
New-Item -ItemType Directory -Force -Path $probeDir | Out-Null

function Percentile {
    param([double[]]$Values, [double]$Q)
    if ($Values.Count -eq 0) { return 0 }
    $index = [Math]::Min($Values.Count - 1, [Math]::Round(($Values.Count - 1) * $Q))
    return $Values[$index]
}

function Invoke-Baseline {
    param([string]$Mode, [int]$Seconds)
    $summary = Join-Path $probeDir "baseline-$Mode-$([DateTimeOffset]::Now.ToUnixTimeMilliseconds()).json"
    $env:NIB_PROBE_SUMMARY = $summary
    $process = Start-Process -FilePath $exePath -ArgumentList @("--probe=$Mode", "--seconds=$Seconds") -PassThru
    $started = [DateTimeOffset]$process.StartTime
    $process.WaitForExit()
    $env:NIB_PROBE_SUMMARY = $null
    if (-not (Test-Path -LiteralPath $summary)) {
        throw "Baseline $Mode did not write $summary (exit $($process.ExitCode))."
    }
    $data = Get-Content -LiteralPath $summary -Raw | ConvertFrom-Json
    if ($null -ne $data.first_frame_unix_ms) {
        $firstFrame = [DateTimeOffset]::FromUnixTimeMilliseconds([long]$data.first_frame_unix_ms)
        $data | Add-Member -NotePropertyName cold_start_ms -NotePropertyValue ([int]($firstFrame - $started).TotalMilliseconds)
    }
    return $data
}

$results = @{}
foreach ($mode in $Modes) {
    $cold = @()
    $last = $null
    for ($i = 0; $i -lt $ColdRuns; $i++) {
        $last = Invoke-Baseline -Mode $mode -Seconds 2
        if ($null -ne $last -and $null -ne $last.cold_start_ms) {
            $cold += [double]$last.cold_start_ms
        }
    }

    $rss = @()
    for ($i = 0; $i -lt 3; $i++) {
        $process = Start-Process -FilePath $exePath -ArgumentList @("--probe=$mode", "--seconds=30") -PassThru
        Start-Sleep -Seconds $IdleSeconds
        $process.Refresh()
        $rss += [pscustomobject]@{
            working_set_mb = [Math]::Round($process.WorkingSet64 / 1MB, 1)
            private_mb = [Math]::Round($process.PrivateMemorySize64 / 1MB, 1)
        }
        $process.Kill()
        $process.WaitForExit()
    }

    $sorted = @($cold | Sort-Object)
    $results[$mode] = [pscustomobject]@{
        cold_start = [pscustomobject]@{
            runs = $cold
            p50_ms = Percentile $sorted 0.50
            p95_ms = Percentile $sorted 0.95
        }
        idle_rss = $rss
        last_phases = $last.phases
        last_memory = $last.memory
    }
}

$report = [pscustomobject]@{
    generated_at = (Get-Date).ToString("o")
    executable = [pscustomobject]@{
        path = $exePath
        bytes = (Get-Item -LiteralPath $exePath).Length
    }
    modes = $results
}

$json = $report | ConvertTo-Json -Depth 8
$json | Set-Content -LiteralPath (Join-Path $probeDir $OutFile) -Encoding utf8
Write-Output $json
