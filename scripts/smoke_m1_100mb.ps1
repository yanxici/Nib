param(
    [string]$Exe = "target\release\nib-app.exe",
    [string]$File = "target\m1-100mb\nib-100mb.txt",
    [ValidateSet("light", "dark")]
    [string]$Theme = "light",
    [int]$Pages = 120,
    [switch]$ScrollOnly,
    [int]$ScrollSteps = 300
)

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

$exePath = [System.IO.Path]::GetFullPath((Join-Path $root $Exe))
$filePath = [System.IO.Path]::GetFullPath((Join-Path $root $File))
$work = Join-Path $root "target\m1-100mb"
$summaryPath = Join-Path $work "summary.json"
$phasesPath = Join-Path $work "phases.json"
$snapshotPath = Join-Path $work "m1-100mb-$Theme.png"
New-Item -ItemType Directory -Force -Path $work | Out-Null

Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class Nib100mbInput {
    [DllImport("user32.dll")] public static extern void keybd_event(byte vk, byte scan, uint flags, UIntPtr extra);
    [DllImport("user32.dll")] public static extern uint MapVirtualKeyW(uint code, uint map);
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr hwnd);
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr hwnd, out uint processId);
    [DllImport("user32.dll")] public static extern bool AttachThreadInput(uint attach, uint attachTo, bool attachFlag);
    [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr hwnd, int command);
    [DllImport("user32.dll")] public static extern bool BringWindowToTop(IntPtr hwnd);
    [DllImport("user32.dll")] public static extern bool SetProcessDpiAwarenessContext(IntPtr value);
    [DllImport("user32.dll")] public static extern bool PostMessageW(IntPtr hwnd, uint msg, UIntPtr wparam, IntPtr lparam);
    [DllImport("winmm.dll")] public static extern uint timeBeginPeriod(uint period);
    [DllImport("winmm.dll")] public static extern uint timeEndPeriod(uint period);
}
'@
[Nib100mbInput]::SetProcessDpiAwarenessContext([IntPtr](-4)) | Out-Null

function Focus-Nib {
    param([IntPtr]$Hwnd, [int]$ProcessId)
    $shell = New-Object -ComObject WScript.Shell
    for ($attempt = 0; $attempt -lt 8; $attempt++) {
        $shell.AppActivate($ProcessId) | Out-Null
        [Nib100mbInput]::ShowWindow($Hwnd, 9) | Out-Null
        [Nib100mbInput]::BringWindowToTop($Hwnd) | Out-Null
        $foreground = [Nib100mbInput]::GetForegroundWindow()
        $ignored = 0
        $foregroundThread = [Nib100mbInput]::GetWindowThreadProcessId($foreground, [ref]$ignored)
        $targetThread = [Nib100mbInput]::GetWindowThreadProcessId($Hwnd, [ref]$ignored)
        if ($foregroundThread -ne $targetThread) {
            [Nib100mbInput]::AttachThreadInput($foregroundThread, $targetThread, $true) | Out-Null
        }
        [Nib100mbInput]::SetForegroundWindow($Hwnd) | Out-Null
        if ($foregroundThread -ne $targetThread) {
            [Nib100mbInput]::AttachThreadInput($foregroundThread, $targetThread, $false) | Out-Null
        }
        Start-Sleep -Milliseconds 120
        if ([Nib100mbInput]::GetForegroundWindow() -eq $Hwnd) {
            return
        }
    }
    throw "foreground window is not Nib"
}

function Send-Vk {
    param([int]$Vk, [int]$HoldMs = 20, [int]$GapMs = 8)
    $scan = [Nib100mbInput]::MapVirtualKeyW($Vk, 0)
    [Nib100mbInput]::keybd_event($Vk, $scan, 0, [UIntPtr]::Zero)
    Start-Sleep -Milliseconds $HoldMs
    [Nib100mbInput]::keybd_event($Vk, $scan, 2, [UIntPtr]::Zero)
    Start-Sleep -Milliseconds $GapMs
}

function Send-Ctrl {
    param([int]$Vk)
    [Nib100mbInput]::keybd_event(0x11, 0, 0, [UIntPtr]::Zero)
    Start-Sleep -Milliseconds 15
    Send-Vk -Vk $Vk -GapMs 30
    [Nib100mbInput]::keybd_event(0x11, 0, 2, [UIntPtr]::Zero)
    Start-Sleep -Milliseconds 60
}

if (-not (Test-Path -LiteralPath $filePath) -or (Get-Item -LiteralPath $filePath).Length -ne 104857600) {
    $utf8 = [System.Text.UTF8Encoding]::new($false)
    $stream = [System.IO.File]::Open($filePath, [System.IO.FileMode]::Create, [System.IO.FileAccess]::Write)
    $text = [System.Text.StringBuilder]::new(1048576)
    for ($i = 0; $i -lt 8192; $i++) {
        $line = "line {0:D7} " -f $i
        [void]$text.Append($line)
        [void]$text.Append('.', 127 - $line.Length)
        [void]$text.Append("`n")
    }
    $block = $utf8.GetBytes($text.ToString())
    for ($i = 0; $i -lt 100; $i++) {
        $stream.Write($block, 0, $block.Length)
    }
    $stream.Dispose()
}

Remove-Item -LiteralPath $summaryPath, $phasesPath, $snapshotPath -ErrorAction SilentlyContinue
$env:NIB_OPEN_PATH = $filePath
$env:NIB_PROBE_SUMMARY = $summaryPath
$env:NIB_PHASE_SUMMARY = $phasesPath
$env:NIB_SPIKE_SNAPSHOT = $snapshotPath
$launchClock = [System.Diagnostics.Stopwatch]::StartNew()
$process = Start-Process -FilePath $exePath -ArgumentList @("--english", "--theme=$Theme") -PassThru
$peakPrivate = 0.0
$peakWorking = 0.0
$sampler = $null
try {
    $deadline = (Get-Date).AddSeconds(15)
    do {
        Start-Sleep -Milliseconds 100
        $process.Refresh()
    } while ($process.MainWindowHandle -eq 0 -and (Get-Date) -lt $deadline)
    if ($process.MainWindowHandle -eq 0) {
        throw "window did not appear"
    }
    Focus-Nib $process.MainWindowHandle $process.Id
    Start-Sleep -Milliseconds 600
    $sampler = Start-Job -ArgumentList $process.Id -ScriptBlock {
        param($ProcessId)
        $peakPrivate = 0.0
        $peakWorking = 0.0
        while ($true) {
            $target = Get-Process -Id $ProcessId -ErrorAction SilentlyContinue
            if ($null -eq $target) { break }
            $privateMb = $target.PrivateMemorySize64 / 1MB
            $workingMb = $target.WorkingSet64 / 1MB
            if ($privateMb -gt $peakPrivate) { $peakPrivate = $privateMb }
            if ($workingMb -gt $peakWorking) { $peakWorking = $workingMb }
            Start-Sleep -Milliseconds 200
        }
        [pscustomobject]@{
            peak_private_mb = [Math]::Round($peakPrivate, 2)
            peak_ws_mb = [Math]::Round($peakWorking, 2)
        }
    }
    Start-Sleep -Milliseconds 400

    if ($ScrollOnly) {
        $wheelDown = [UIntPtr]::new([uint64](([uint32]([uint16]0xFF88)) -shl 16))
        $point = [IntPtr]((540 -shl 16) -bor 960)
        [void][Nib100mbInput]::timeBeginPeriod(1)
        try {
            $wheelClock = [System.Diagnostics.Stopwatch]::StartNew()
            $nextMs = 0.0
            for ($i = 0; $i -lt $ScrollSteps; $i++) {
                [void][Nib100mbInput]::PostMessageW($process.MainWindowHandle, 0x020A, $wheelDown, $point)
                $nextMs += 8.0
                while ($wheelClock.Elapsed.TotalMilliseconds -lt $nextMs) {
                    Start-Sleep -Milliseconds 1
                }
            }
        } finally {
            [void][Nib100mbInput]::timeEndPeriod(1)
        }
    } else {
        Send-Ctrl -Vk 0x23
        for ($i = 0; $i -lt $Pages; $i++) {
            Send-Vk -Vk 0x21
        }
    }
    Send-Vk -Vk 0x7B -HoldMs 30 -GapMs 200
    Start-Sleep -Milliseconds 800
    [void][Nib100mbInput]::PostMessageW($process.MainWindowHandle, 0x10, [UIntPtr]::Zero, [IntPtr]::Zero)
    $process.WaitForExit(10000) | Out-Null
    $launchClock.Stop()
    $sample = Receive-Job -Job $sampler -Wait -AutoRemoveJob
    $sampler = $null
    $peakPrivate = $sample.peak_private_mb
    $peakWorking = $sample.peak_ws_mb
} finally {
    if (-not $process.HasExited) {
        $process.Kill()
        $process.WaitForExit()
    }
    if ($null -ne $sampler) {
        Remove-Job -Job $sampler -Force -ErrorAction SilentlyContinue
    }
    Remove-Item Env:\NIB_OPEN_PATH, Env:\NIB_PROBE_SUMMARY, Env:\NIB_PHASE_SUMMARY, Env:\NIB_SPIKE_SNAPSHOT -ErrorAction SilentlyContinue
}

if (-not (Test-Path -LiteralPath $summaryPath)) {
    throw "missing $summaryPath"
}
$summary = Get-Content -LiteralPath $summaryPath -Raw | ConvertFrom-Json
$phases = Get-Content -LiteralPath $phasesPath -Raw | ConvertFrom-Json
$phaseMs = @{}
foreach ($phase in $phases) { $phaseMs[$phase.name] = [double]$phase.ms }
$openMs = $phaseMs["document_open_done"] - $phaseMs["document_open_start"]
$firstAfterOpenMs = $phaseMs["first_frame"] - $phaseMs["document_open_done"]
$fileInfo = Get-Item -LiteralPath $filePath
$exeInfo = Get-Item -LiteralPath $exePath

$mode = if ($ScrollOnly) { "scroll" } else { "page" }
$result = [pscustomobject]@{
    mode = $mode
    file_bytes = $fileInfo.Length
    launch_to_exit_ms = [Math]::Round($launchClock.Elapsed.TotalMilliseconds, 3)
    process_to_first_frame_ms = [Math]::Round([double]$summary.pre_main_ms + [double]$summary.startup_ms, 3)
    document_open_ms = [Math]::Round($openMs, 3)
    open_to_first_frame_ms = [Math]::Round($firstAfterOpenMs, 3)
    render_p50_ms = [Math]::Round([double]$summary.render_p50_ms, 3)
    render_p95_ms = [Math]::Round([double]$summary.render_p95_ms, 3)
    frame_p95_ms = [Math]::Round([double]$summary.p95_ms, 3)
    key_p95_ms = [Math]::Round([double]$summary.key_p95_ms, 3)
    private_first_frame_mb = [Math]::Round([double]$summary.memory[1].private_mb, 2)
    private_idle_mb = [Math]::Round([double]$summary.private_mb, 2)
    external_peak_private_mb = [Math]::Round($peakPrivate, 2)
    external_peak_ws_mb = [Math]::Round($peakWorking, 2)
    tsf = $summary.extra
    exe_bytes = $exeInfo.Length
    scroll_timer_ms = if ($ScrollOnly) { 1 } else { 0 }
    scroll_tick_ms = if ($ScrollOnly) { 8 } else { 0 }
    snapshot = $snapshotPath
    snapshot_exists = Test-Path -LiteralPath $snapshotPath
}
$result | Format-List
$result | ConvertTo-Json -Depth 5 | Set-Content -LiteralPath (Join-Path $work "result-$mode.json") -Encoding utf8
