param(
    [string]$Exe = "target\release\nib-app.exe",
    [string]$TenMbFile = "target\m1-10mb\nib-10mb.txt",
    [int]$Seconds = 8,
    [string]$OutFile = "docs\metrics\m4-memory-final.json"
)

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

$exePath = [System.IO.Path]::GetFullPath((Join-Path $root $Exe))
$tenMbPath = [System.IO.Path]::GetFullPath((Join-Path $root $TenMbFile))
$outPath = [System.IO.Path]::GetFullPath((Join-Path $root $OutFile))
$probeDir = Join-Path $root "target\m4-memory"
New-Item -ItemType Directory -Force -Path (Split-Path -Parent $outPath), $probeDir | Out-Null

function Invoke-MemoryProbe {
    param(
        [string]$Name,
        [string]$OpenPath
    )

    $summaryPath = Join-Path $probeDir "$Name.json"
    Remove-Item -LiteralPath $summaryPath -ErrorAction SilentlyContinue
    $oldOpen = $env:NIB_OPEN_PATH
    $oldSummary = $env:NIB_PROBE_SUMMARY
    $oldSession = $env:NIB_NO_SESSION
    $env:NIB_NO_SESSION = "1"
    $env:NIB_PROBE_SUMMARY = $summaryPath
    if ([string]::IsNullOrEmpty($OpenPath)) {
        Remove-Item Env:\NIB_OPEN_PATH -ErrorAction SilentlyContinue
    } else {
        $env:NIB_OPEN_PATH = $OpenPath
    }

    $peakPrivate = 0.0
    $peakWorking = 0.0
    $idlePrivate = @()
    $idleWorking = @()
    try {
        $process = Start-Process -FilePath $exePath `
            -ArgumentList @("--probe=shell", "--english", "--theme=light", "--seconds=$Seconds") `
            -PassThru
        $samples = 0
        while (-not $process.HasExited) {
            Start-Sleep -Milliseconds 200
            $process.Refresh()
            if ($process.HasExited) {
                break
            }
            $private = $process.PrivateMemorySize64 / 1MB
            $working = $process.WorkingSet64 / 1MB
            if ($private -gt $peakPrivate) { $peakPrivate = $private }
            if ($working -gt $peakWorking) { $peakWorking = $working }
            $samples += 1
            if ($samples -gt 15) {
                $idlePrivate += $private
                $idleWorking += $working
            }
        }
        $process.WaitForExit()
        if ($process.ExitCode -ne 0) {
            throw "$Name exited with $($process.ExitCode)"
        }
        if (-not (Test-Path -LiteralPath $summaryPath)) {
            throw "$Name did not write a summary"
        }
        $summary = Get-Content -LiteralPath $summaryPath -Raw | ConvertFrom-Json
        [pscustomobject]@{
            name = $Name
            startup_ms = [double]$summary.startup_ms
            private_mb = [double]$summary.private_mb
            ws_mb = [double]$summary.ws_mb
            external_sample_private_p50_mb = if ($idlePrivate.Count) {
                [Math]::Round(($idlePrivate | Sort-Object)[[int](($idlePrivate.Count - 1) / 2)], 2)
            } else { $null }
            external_sample_ws_p50_mb = if ($idleWorking.Count) {
                [Math]::Round(($idleWorking | Sort-Object)[[int](($idleWorking.Count - 1) / 2)], 2)
            } else { $null }
            external_peak_private_mb = [Math]::Round($peakPrivate, 2)
            external_peak_ws_mb = [Math]::Round($peakWorking, 2)
            memory = $summary.memory
            extra = $summary.extra
        }
    } finally {
        if ($null -eq $oldOpen) {
            Remove-Item Env:\NIB_OPEN_PATH -ErrorAction SilentlyContinue
        } else {
            $env:NIB_OPEN_PATH = $oldOpen
        }
        if ($null -eq $oldSummary) {
            Remove-Item Env:\NIB_PROBE_SUMMARY -ErrorAction SilentlyContinue
        } else {
            $env:NIB_PROBE_SUMMARY = $oldSummary
        }
        if ($null -eq $oldSession) {
            Remove-Item Env:\NIB_NO_SESSION -ErrorAction SilentlyContinue
        } else {
            $env:NIB_NO_SESSION = $oldSession
        }
    }
}

if (-not (Test-Path -LiteralPath $tenMbPath)) {
    throw "Missing 10 MB fixture: $tenMbPath"
}

$report = [pscustomobject]@{
    generated_at = (Get-Date).ToString("o")
    executable = [pscustomobject]@{
        path = $exePath
        bytes = (Get-Item -LiteralPath $exePath).Length
        sha256 = (Get-FileHash -LiteralPath $exePath -Algorithm SHA256).Hash
    }
    empty = Invoke-MemoryProbe "m4-empty-final" $null
    ten_mb = Invoke-MemoryProbe "m4-10mb-final" $tenMbPath
}
$report | ConvertTo-Json -Depth 8 | Set-Content -LiteralPath $outPath -Encoding utf8
$report | ConvertTo-Json -Depth 5
