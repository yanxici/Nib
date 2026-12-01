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
$file = Join-Path $work "soak.txt"
$log = Join-Path $work "soak.log"
$summary = Join-Path $work "summary.json"
$snapshot = Join-Path $work "soak-final-$Theme.png"
New-Item -ItemType Directory -Force -Path $work | Out-Null
Remove-Item -LiteralPath $log, $summary, $snapshot -ErrorAction SilentlyContinue
Set-Content -LiteralPath $file -Value "Nib M1 soak start`n" -NoNewline -Encoding utf8

Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class NibSoakInput {
    [DllImport("user32.dll")] public static extern void keybd_event(byte vk, byte scan, uint flags, UIntPtr extra);
    [DllImport("user32.dll")] public static extern uint MapVirtualKeyW(uint code, uint map);
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr hwnd);
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] public static extern bool PostMessageW(IntPtr hwnd, uint msg, UIntPtr wparam, IntPtr lparam);
}
'@

function Write-SoakLog {
    param([string]$Message)
    $line = "{0} {1}" -f (Get-Date).ToString("o"), $Message
    Add-Content -LiteralPath $log -Value $line -Encoding utf8
}

function Send-Vk {
    param([int]$Vk, [int]$HoldMs = 18, [int]$GapMs = 12)
    $scan = [NibSoakInput]::MapVirtualKeyW($Vk, 0)
    [NibSoakInput]::keybd_event($Vk, $scan, 0, [UIntPtr]::Zero)
    Start-Sleep -Milliseconds $HoldMs
    [NibSoakInput]::keybd_event($Vk, $scan, 2, [UIntPtr]::Zero)
    Start-Sleep -Milliseconds $GapMs
}

function Send-Ctrl {
    param([int]$Vk, [int]$HoldMs = 18, [int]$GapMs = 25)
    [NibSoakInput]::keybd_event(0x11, 0, 0, [UIntPtr]::Zero)
    Start-Sleep -Milliseconds 12
    Send-Vk -Vk $Vk -HoldMs $HoldMs -GapMs $GapMs
    [NibSoakInput]::keybd_event(0x11, 0, 2, [UIntPtr]::Zero)
    Start-Sleep -Milliseconds 45
}

function Send-Text {
    param([string]$Text)
    foreach ($character in $Text.ToCharArray()) {
        if ($character -eq " ") {
            Send-Vk -Vk 0x20
        } elseif ($character -match "[a-zA-Z]") {
            Send-Vk -Vk ([int][char]::ToUpperInvariant($character))
        } elseif ($character -match "[0-9]") {
            Send-Vk -Vk ([int][char]$character)
        }
    }
}

$env:NIB_OPEN_PATH = $file
$env:NIB_PROBE_SUMMARY = $summary
$env:NIB_SPIKE_SNAPSHOT = $snapshot
$process = Start-Process -FilePath $exePath -ArgumentList @("--english", "--theme=$Theme") -PassThru
$clock = [System.Diagnostics.Stopwatch]::StartNew()
$cycles = 0
$lastReport = -1
$privateSamples = [System.Collections.Generic.List[double]]::new()
$workingSamples = [System.Collections.Generic.List[double]]::new()
try {
    $deadline = (Get-Date).AddSeconds(15)
    do {
        Start-Sleep -Milliseconds 100
        $process.Refresh()
    } while ($process.MainWindowHandle -eq 0 -and (Get-Date) -lt $deadline)
    if ($process.MainWindowHandle -eq 0) {
        throw "window did not appear"
    }
    [NibSoakInput]::SetForegroundWindow($process.MainWindowHandle) | Out-Null
    Start-Sleep -Milliseconds 600
    if ([NibSoakInput]::GetForegroundWindow() -ne $process.MainWindowHandle) {
        throw "foreground window is not Nib"
    }
    Write-SoakLog "start minutes=$Minutes file=$file"

    $stopAt = (Get-Date).AddMinutes($Minutes)
    while ((Get-Date) -lt $stopAt) {
        $process.Refresh()
        if ($process.HasExited) {
            throw "process exited early with code $($process.ExitCode)"
        }
        $cycles++

        if (($cycles % 40) -eq 0) {
            Send-Ctrl -Vk 0x41
            Send-Text "keep this document short"
            Send-Vk -Vk 0x0D
        }
        Send-Text ("cycle{0:D4} " -f $cycles)
        Send-Vk -Vk 0x0D
        if (($cycles % 7) -eq 0) {
            Send-Vk -Vk 0x08
            Send-Vk -Vk 0x08
            Send-Text "back"
        }
        if (($cycles % 11) -eq 0) {
            Send-Ctrl -Vk 0x5A
            Send-Ctrl -Vk 0x59
        }
        if (($cycles % 23) -eq 0) {
            Send-Vk -Vk 0x26
            Send-Vk -Vk 0x28
        }
        if (($cycles % 31) -eq 0) {
            Send-Ctrl -Vk 0x46
            Send-Text "cycle"
            Send-Vk -Vk 0x0D
            Send-Vk -Vk 0x1B
        }
        if (($cycles % 37) -eq 0) {
            Send-Ctrl -Vk 0x53
        }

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
                    throw "window stopped responding at cycle $cycles"
                }
            }
            Write-SoakLog ("progress cycle={0} elapsed_s={1} private_mb={2:F2} ws_mb={3:F2}" -f $cycles, $elapsed, $privateMb, $workingMb)
        }
    }

    Send-Ctrl -Vk 0x53
    Send-Vk -Vk 0x7B -HoldMs 30 -GapMs 300
    Start-Sleep -Milliseconds 800
    [void][NibSoakInput]::PostMessageW($process.MainWindowHandle, 0x10, [UIntPtr]::Zero, [IntPtr]::Zero)
    if (-not $process.WaitForExit(15000)) {
        throw "process did not close within 15s"
    }
    $clock.Stop()
    Write-SoakLog ("complete cycles={0} elapsed_s={1:F3}" -f $cycles, $clock.Elapsed.TotalSeconds)
} catch {
    Write-SoakLog ("ERROR {0}" -f $_.Exception.Message)
    throw
} finally {
    if (-not $process.HasExited) {
        $process.Kill()
        $process.WaitForExit()
    }
    Remove-Item Env:\NIB_OPEN_PATH, Env:\NIB_PROBE_SUMMARY, Env:\NIB_SPIKE_SNAPSHOT -ErrorAction SilentlyContinue
}

$result = [pscustomobject]@{
    minutes_requested = $Minutes
    elapsed_s = [Math]::Round($clock.Elapsed.TotalSeconds, 3)
    cycles = $cycles
    private_mb_min = if ($privateSamples.Count) { [Math]::Round(($privateSamples | Measure-Object -Minimum).Minimum, 2) } else { 0 }
    private_mb_max = if ($privateSamples.Count) { [Math]::Round(($privateSamples | Measure-Object -Maximum).Maximum, 2) } else { 0 }
    ws_mb_min = if ($workingSamples.Count) { [Math]::Round(($workingSamples | Measure-Object -Minimum).Minimum, 2) } else { 0 }
    ws_mb_max = if ($workingSamples.Count) { [Math]::Round(($workingSamples | Measure-Object -Maximum).Maximum, 2) } else { 0 }
    file_bytes = (Get-Item -LiteralPath $file).Length
    snapshot = $snapshot
    snapshot_exists = Test-Path -LiteralPath $snapshot
    log = $log
}
$result | Format-List
