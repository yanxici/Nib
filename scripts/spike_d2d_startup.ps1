param(
    [string]$Exe = "spikes\nib-spike-win32-d2d\target\release\nib-spike-win32-d2d.exe",
    [int]$Runs = 10,
    [int]$Seconds = 2,
    [string]$OutFile = "docs\spikes\win32-d2d\metrics\startup-launch-final.json"
)

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

$exePath = [System.IO.Path]::GetFullPath((Join-Path $root $Exe))
$outPath = [System.IO.Path]::GetFullPath((Join-Path $root $OutFile))
$outDir = Split-Path -Parent $outPath
$probeDir = Join-Path $root "target\spike-win32-d2d\startup"
New-Item -ItemType Directory -Force -Path $outDir, $probeDir | Out-Null

if (-not (Test-Path -LiteralPath $exePath)) {
    throw "Missing $exePath. Build the Direct2D spike in release mode first."
}

function Percentile {
    param([double[]]$Values, [double]$Q)
    if ($Values.Count -eq 0) { return 0 }
    $index = [Math]::Min($Values.Count - 1, [Math]::Round(($Values.Count - 1) * $Q))
    return $Values[$index]
}

function Invoke-StartupRun {
    param(
        [ValidateSet("ShellExecute", "CreateProcess")]
        [string]$Launch,
        [ValidateSet("shell", "ime")]
        [string]$Probe,
        [int]$Index,
        [string]$PhasePath
    )

    $stamp = [DateTimeOffset]::Now.ToUnixTimeMilliseconds()
    $summary = Join-Path $probeDir "$Launch-$Probe-$Index-$stamp.json"
    $env:NIB_PROBE_SUMMARY = $summary
    $env:NIB_IME_PROFILE = if ($Probe -eq "ime") { "ms-pinyin" } else { $null }
    $env:NIB_PHASE_SUMMARY = $PhasePath

    $psi = [System.Diagnostics.ProcessStartInfo]::new()
    $psi.FileName = $exePath
    $psi.Arguments = "--probe=$Probe --seconds=$Seconds"
    $psi.WorkingDirectory = $root
    $psi.UseShellExecute = $Launch -eq "ShellExecute"
    if ($psi.UseShellExecute) {
        $psi.WindowStyle = [System.Diagnostics.ProcessWindowStyle]::Normal
    }

    $launchClock = [System.Diagnostics.Stopwatch]::StartNew()
    $process = [System.Diagnostics.Process]::Start($psi)
    $started = [DateTimeOffset]::new($process.StartTime.ToUniversalTime())
    $process.WaitForExit()
    $launchClock.Stop()

    $env:NIB_PROBE_SUMMARY = $null
    $env:NIB_IME_PROFILE = $null
    $env:NIB_PHASE_SUMMARY = $null

    if (-not (Test-Path -LiteralPath $summary)) {
        throw "$Launch $Probe run $Index did not write $summary (exit $($process.ExitCode))."
    }

    $data = Get-Content -LiteralPath $summary -Raw | ConvertFrom-Json
    if ($null -eq $data.first_frame_unix_ms) {
        throw "$Launch $Probe run $Index has no first_frame_unix_ms."
    }

    $firstFrame = [DateTimeOffset]::FromUnixTimeMilliseconds([long]$data.first_frame_unix_ms)
    $coldStartMs = ($firstFrame - $started).TotalMilliseconds
    $internalTotalMs = [double]$data.pre_main_ms + [double]$data.startup_ms

    return [pscustomobject]@{
        launch = $Launch
        probe = $Probe
        run = $Index
        pre_main_ms = [Math]::Round([double]$data.pre_main_ms, 3)
        startup_ms = [Math]::Round([double]$data.startup_ms, 3)
        internal_total_ms = [Math]::Round($internalTotalMs, 3)
        cold_start_ms = [Math]::Round($coldStartMs, 3)
        launch_to_exit_ms = [Math]::Round($launchClock.Elapsed.TotalMilliseconds, 3)
        phase_summary = if ($PhasePath) { $PhasePath } else { $null }
    }
}

$results = @()
foreach ($launch in @("ShellExecute", "CreateProcess")) {
    foreach ($probe in @("shell", "ime")) {
        for ($i = 0; $i -lt $Runs; $i++) {
            $phasePath = if ($i -eq 0) {
                Join-Path $probeDir "phases-$launch-$probe.json"
            } else {
                $null
            }
            $row = Invoke-StartupRun -Launch $launch -Probe $probe -Index $i -PhasePath $phasePath
            $results += $row
            Write-Host ("{0,-13} {1,-5} {2,2}: pre={3,7:F1} app={4,7:F1} sum={5,7:F1} cold={6,7:F1} ms" -f `
                $launch, $probe, $i, $row.pre_main_ms, $row.startup_ms, $row.internal_total_ms, $row.cold_start_ms)
        }
    }
}

$groups = @()
foreach ($launch in @("ShellExecute", "CreateProcess")) {
    foreach ($probe in @("shell", "ime")) {
        $rows = @($results | Where-Object { $_.launch -eq $launch -and $_.probe -eq $probe })
        $preMain = @($rows.pre_main_ms | Sort-Object)
        $startup = @($rows.startup_ms | Sort-Object)
        $internal = @($rows.internal_total_ms | Sort-Object)
        $cold = @($rows.cold_start_ms | Sort-Object)
        $groups += [pscustomobject]@{
            launch = $launch
            probe = $probe
            runs = $rows.Count
            pre_main_p50_ms = [Math]::Round((Percentile $preMain 0.50), 3)
            pre_main_p95_ms = [Math]::Round((Percentile $preMain 0.95), 3)
            startup_p50_ms = [Math]::Round((Percentile $startup 0.50), 3)
            startup_p95_ms = [Math]::Round((Percentile $startup 0.95), 3)
            internal_total_p50_ms = [Math]::Round((Percentile $internal 0.50), 3)
            internal_total_p95_ms = [Math]::Round((Percentile $internal 0.95), 3)
            cold_start_p50_ms = [Math]::Round((Percentile $cold 0.50), 3)
            cold_start_p95_ms = [Math]::Round((Percentile $cold 0.95), 3)
            cold_start_min_ms = [Math]::Round(($cold | Measure-Object -Minimum).Minimum, 3)
            cold_start_max_ms = [Math]::Round(($cold | Measure-Object -Maximum).Maximum, 3)
        }
    }
}

$exeInfo = Get-Item -LiteralPath $exePath
$signature = Get-AuthenticodeSignature -LiteralPath $exePath
$report = [pscustomobject]@{
    generated_at = (Get-Date).ToString("o")
    executable = [pscustomobject]@{
        path = $exeInfo.FullName
        bytes = $exeInfo.Length
        mib = [Math]::Round($exeInfo.Length / 1MB, 3)
        authenticode = $signature.Status.ToString()
        signer = if ($signature.SignerCertificate) { $signature.SignerCertificate.Subject } else { $null }
    }
    scope = "first_frame_unix_ms - Process.StartTime; internal_total = pre_main_ms + startup_ms"
    runs = $results
    groups = $groups
}

$json = $report | ConvertTo-Json -Depth 8
$json | Set-Content -LiteralPath $outPath -Encoding utf8
$groups | Format-Table -AutoSize
Write-Output $json
