param(
    [string]$Exe = "target\release\nib-app.exe",
    [int]$Minutes = 30,
    [int]$ReportSeconds = 30,
    [ValidateSet("light", "dark")]
    [string]$Theme = "light"
)

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

$exePath = [System.IO.Path]::GetFullPath((Join-Path $root $Exe))
$work = Join-Path $root "target\m1-soak"
$file = Join-Path $work "background-soak.txt"
$log = Join-Path $work "background-soak.log"
$summary = Join-Path $work "background-summary.json"
$snapshot = Join-Path $work "background-final-$Theme.png"
New-Item -ItemType Directory -Force -Path $work | Out-Null
Remove-Item -LiteralPath $log, $summary, $snapshot -ErrorAction SilentlyContinue
Set-Content -LiteralPath $file -Value "Nib background soak`n" -NoNewline -Encoding utf8

Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class NibBackgroundSoak {
    [DllImport("user32.dll")] public static extern bool PostMessageW(IntPtr hwnd, uint msg, UIntPtr wparam, IntPtr lparam);
    [DllImport("user32.dll")] public static extern bool IsWindow(IntPtr hwnd);
}
'@

function Write-SoakLog {
    param([string]$Message)
    $line = "{0} {1}" -f (Get-Date).ToString("o"), $Message
    Add-Content -LiteralPath $log -Value $line -Encoding utf8
}

function Post-Char {
    param([char]$Character)
    [void][NibBackgroundSoak]::PostMessageW($script:hwnd, 0x0102, [UIntPtr]::new([uint64][int]$Character), [IntPtr]::Zero)
}

function Post-Key {
    param([int]$Vk)
    [void][NibBackgroundSoak]::PostMessageW($script:hwnd, 0x0100, [UIntPtr]::new([uint64]$Vk), [IntPtr]::Zero)
    [void][NibBackgroundSoak]::PostMessageW($script:hwnd, 0x0101, [UIntPtr]::new([uint64]$Vk), [IntPtr]::Zero)
}

$totalSeconds = $Minutes * 60
$env:NIB_NO_FOREGROUND = "1"
$env:NIB_OPEN_PATH = $file
$env:NIB_PROBE_SUMMARY = $summary
$env:NIB_SPIKE_SNAPSHOT = $snapshot
$process = Start-Process -FilePath $exePath -ArgumentList @(
    "--english",
    "--theme=$Theme",
    "--seconds=$($totalSeconds + 15)"
) -PassThru
$clock = [System.Diagnostics.Stopwatch]::StartNew()
$ticks = 0
$privateSamples = [System.Collections.Generic.List[double]]::new()
$workingSamples = [System.Collections.Generic.List[double]]::new()
$script:hwnd = [IntPtr]::Zero
try {
    $deadline = (Get-Date).AddSeconds(15)
    do {
        Start-Sleep -Milliseconds 100
        $process.Refresh()
    } while ($process.MainWindowHandle -eq 0 -and (Get-Date) -lt $deadline)
    if ($process.MainWindowHandle -eq 0) {
        throw "window did not appear"
    }
    $script:hwnd = $process.MainWindowHandle
    Write-SoakLog "start minutes=$Minutes file=$file hwnd=$($script:hwnd)"

    $lastReport = -1
    $alphabet = "abcdefghijklmnopqrstuvwxyz0123456789 "
    $stopAt = (Get-Date).AddSeconds($totalSeconds)
    while ((Get-Date) -lt $stopAt) {
        $process.Refresh()
        if ($process.HasExited) {
            throw "process exited early with code $($process.ExitCode)"
        }
        if (-not [NibBackgroundSoak]::IsWindow($script:hwnd)) {
            throw "window disappeared at tick $ticks"
        }
        $ticks++

        Post-Char $alphabet[$ticks % $alphabet.Length]
        if (($ticks % 100) -eq 0) { Post-Key 0x0D }
        if (($ticks % 13) -eq 0) { Post-Key 0x08 }
        if (($ticks % 500) -eq 0) {
            Post-Key 0x26
            Post-Key 0x28
        }
        Start-Sleep -Milliseconds 30

        $elapsed = [int]$clock.Elapsed.TotalSeconds
        if (($elapsed -ge ($lastReport + $ReportSeconds)) -or $lastReport -lt 0) {
            $lastReport = $elapsed
            $process.Refresh()
            $privateMb = $process.PrivateMemorySize64 / 1MB
            $workingMb = $process.WorkingSet64 / 1MB
            $privateSamples.Add($privateMb)
            $workingSamples.Add($workingMb)
            if (-not $process.Responding) {
                Start-Sleep -Milliseconds 2000
                $process.Refresh()
                if (-not $process.Responding) {
                    throw "window stopped responding at tick $ticks"
                }
            }
            Write-SoakLog ("progress tick={0} elapsed_s={1} private_mb={2:F2} ws_mb={3:F2}" -f $ticks, $elapsed, $privateMb, $workingMb)
        }
    }

    [void][NibBackgroundSoak]::PostMessageW($script:hwnd, 0x0100, [UIntPtr]::new([uint64]0x7B), [IntPtr]::Zero)
    [void][NibBackgroundSoak]::PostMessageW($script:hwnd, 0x0101, [UIntPtr]::new([uint64]0x7B), [IntPtr]::Zero)
    Start-Sleep -Milliseconds 1000
    if (-not $process.WaitForExit(30000)) {
        throw "process did not exit after its deadline"
    }
    $clock.Stop()
    Write-SoakLog ("complete ticks={0} elapsed_s={1:F3}" -f $ticks, $clock.Elapsed.TotalSeconds)
} catch {
    Write-SoakLog ("ERROR {0}" -f $_.Exception.Message)
    throw
} finally {
    if (-not $process.HasExited) {
        $process.Kill()
        $process.WaitForExit()
    }
    Remove-Item Env:\NIB_NO_FOREGROUND, Env:\NIB_OPEN_PATH, Env:\NIB_PROBE_SUMMARY, Env:\NIB_SPIKE_SNAPSHOT -ErrorAction SilentlyContinue
}

$data = Get-Content -LiteralPath $summary -Raw | ConvertFrom-Json
$result = [pscustomobject]@{
    minutes_requested = $Minutes
    elapsed_s = [Math]::Round($clock.Elapsed.TotalSeconds, 3)
    ticks = $ticks
    messages = $ticks
    frames = $data.frames
    render_p50_ms = [Math]::Round([double]$data.render_p50_ms, 3)
    render_p95_ms = [Math]::Round([double]$data.render_p95_ms, 3)
    private_mb_min = if ($privateSamples.Count) { [Math]::Round(($privateSamples | Measure-Object -Minimum).Minimum, 2) } else { 0 }
    private_mb_max = if ($privateSamples.Count) { [Math]::Round(($privateSamples | Measure-Object -Maximum).Maximum, 2) } else { 0 }
    private_mb_final = [Math]::Round([double]$data.private_mb, 2)
    ws_mb_min = if ($workingSamples.Count) { [Math]::Round(($workingSamples | Measure-Object -Minimum).Minimum, 2) } else { 0 }
    ws_mb_max = if ($workingSamples.Count) { [Math]::Round(($workingSamples | Measure-Object -Maximum).Maximum, 2) } else { 0 }
    file_bytes = (Get-Item -LiteralPath $file).Length
    snapshot = $snapshot
    snapshot_exists = Test-Path -LiteralPath $snapshot
    log = $log
}
$result | Format-List
