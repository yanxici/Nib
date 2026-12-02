param(
    [string]$Exe = "target\release\nib-app.exe"
)

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root
$exePath = [System.IO.Path]::GetFullPath((Join-Path $root $Exe))
if (-not (Test-Path -LiteralPath $exePath)) {
    throw "Missing $exePath. Build nib-app in release mode first."
}

Add-Type @'
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
public static class NibP1Input {
    public delegate bool EnumProc(IntPtr hwnd, IntPtr lparam);
    [DllImport("user32.dll")] public static extern void keybd_event(byte vk, byte scan, uint flags, UIntPtr extra);
    [DllImport("user32.dll")] public static extern uint MapVirtualKeyW(uint code, uint map);
    [DllImport("user32.dll")] public static extern bool PostMessageW(IntPtr hwnd, uint msg, IntPtr wparam, IntPtr lparam);
    [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc callback, IntPtr lparam);
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr hwnd, out uint processId);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr hwnd);
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr hwnd);
    [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr hwnd, int command);
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] public static extern bool AttachThreadInput(uint attach, uint attachTo, bool attachFlag);
    [DllImport("user32.dll")] public static extern bool BringWindowToTop(IntPtr hwnd);
    public static IntPtr[] WindowsFor(uint pid) {
        var found = new List<IntPtr>();
        EnumWindows((hwnd, lparam) => {
            uint owner;
            GetWindowThreadProcessId(hwnd, out owner);
            if (owner == pid && IsWindowVisible(hwnd)) found.Add(hwnd);
            return true;
        }, IntPtr.Zero);
        return found.ToArray();
    }
}
'@

function Send-Vk {
    param([int]$Vk, [int]$HoldMs = 22, [int]$GapMs = 80)
    $scan = [NibP1Input]::MapVirtualKeyW($Vk, 0)
    [NibP1Input]::keybd_event($Vk, $scan, 0, [UIntPtr]::Zero)
    Start-Sleep -Milliseconds $HoldMs
    [NibP1Input]::keybd_event($Vk, $scan, 2, [UIntPtr]::Zero)
    Start-Sleep -Milliseconds $GapMs
}

function Send-Combo {
    param([int[]]$Modifiers, [int]$Vk, [int]$GapMs = 220)
    Focus-Hwnd $script:TargetHwnd
    foreach ($modifier in $Modifiers) {
        [NibP1Input]::keybd_event($modifier, 0, 0, [UIntPtr]::Zero)
        Start-Sleep -Milliseconds 80
    }
    if ($Modifiers -contains 0x12) {
        Send-Vk -Vk $Vk -HoldMs 80 -GapMs 40
    } else {
        [NibP1Input]::PostMessageW($script:TargetHwnd, 0x0100, [IntPtr]$Vk, [IntPtr]1) | Out-Null
        Start-Sleep -Milliseconds 35
        [NibP1Input]::PostMessageW($script:TargetHwnd, 0x0101, [IntPtr]$Vk, [IntPtr]0) | Out-Null
        Start-Sleep -Milliseconds 35
    }
    for ($index = $Modifiers.Count - 1; $index -ge 0; $index--) {
        [NibP1Input]::keybd_event($Modifiers[$index], 0, 2, [UIntPtr]::Zero)
        Start-Sleep -Milliseconds 80
    }
    Start-Sleep -Milliseconds $GapMs
}

function Focus-Hwnd {
    param([IntPtr]$Hwnd)
    $script:TargetHwnd = $Hwnd
    $shell = New-Object -ComObject WScript.Shell
    for ($attempt = 0; $attempt -lt 8; $attempt++) {
        $owner = 0
        [NibP1Input]::GetWindowThreadProcessId($Hwnd, [ref]$owner) | Out-Null
        $shell.AppActivate([int]$owner) | Out-Null
        [NibP1Input]::ShowWindow($Hwnd, 9) | Out-Null
        [NibP1Input]::BringWindowToTop($Hwnd) | Out-Null
        $foreground = [NibP1Input]::GetForegroundWindow()
        $ignored = 0
        $foregroundThread = [NibP1Input]::GetWindowThreadProcessId($foreground, [ref]$ignored)
        $targetThread = [NibP1Input]::GetWindowThreadProcessId($Hwnd, [ref]$ignored)
        if ($foregroundThread -ne $targetThread) {
            [NibP1Input]::AttachThreadInput($foregroundThread, $targetThread, $true) | Out-Null
        }
        [NibP1Input]::SetForegroundWindow($Hwnd) | Out-Null
        if ($foregroundThread -ne $targetThread) {
            [NibP1Input]::AttachThreadInput($foregroundThread, $targetThread, $false) | Out-Null
        }
        Start-Sleep -Milliseconds 120
        if ([NibP1Input]::GetForegroundWindow() -eq $Hwnd) {
            return
        }
    }
    throw "foreground window is not Nib"
}

function Save-Snapshot {
    param([string]$Path)
    Focus-Hwnd $script:TargetHwnd
    Remove-Item -LiteralPath $script:Snapshot -ErrorAction SilentlyContinue
    Send-Vk -Vk 0x7B -GapMs 420
    $deadline = (Get-Date).AddSeconds(5)
    while (-not (Test-Path -LiteralPath $script:Snapshot) -and (Get-Date) -lt $deadline) {
        Start-Sleep -Milliseconds 100
    }
    if (-not (Test-Path -LiteralPath $script:Snapshot)) {
        throw "snapshot was not written: $Path"
    }
    Copy-Item -LiteralPath $script:Snapshot -Destination $Path -Force
}

$work = Join-Path $root "target\p1-window-split-smoke"
if (Test-Path -LiteralPath $work) {
    Remove-Item -LiteralPath $work -Recurse -Force
}
New-Item -ItemType Directory -Force -Path $work | Out-Null
$appData = Join-Path $work "appdata"
New-Item -ItemType Directory -Force -Path $appData | Out-Null
$sample = Join-Path $work "split.rs"
$sampleLines = @("fn main() {")
$sampleLines += 1..80 | ForEach-Object { "    let value_$_ = $_;" }
$sampleLines += "}"
$sampleText = $sampleLines -join "`n"
Set-Content -LiteralPath $sample -Value $sampleText -NoNewline -Encoding utf8
$script:Snapshot = Join-Path $work "window.png"
$oldAppData = $env:APPDATA
$oldSnapshot = $env:NIB_SPIKE_SNAPSHOT
$oldNoBackup = $env:NIB_NO_BACKUP
$oldNoSession = $env:NIB_NO_SESSION
$env:APPDATA = $appData
$env:NIB_SPIKE_SNAPSHOT = $script:Snapshot
$env:NIB_SNAPSHOT_MS = "900000"
$env:NIB_NO_BACKUP = "1"
$env:NIB_NO_SESSION = "1"
$process = $null
$results = [ordered]@{
    started_at = (Get-Date).ToString("o")
    windows_before = 0
    windows_after_new = 0
    second_window_snapshot = $false
    shared_theme_snapshot = $false
    split_right_snapshot = $false
    independent_scroll_snapshot = $false
    split_down_snapshot = $false
    pane_switch_snapshot = $false
    close_split_snapshot = $false
}

try {
    $process = Start-Process -FilePath $exePath -ArgumentList @($sample, "--english", "--theme=light") -PassThru
    $deadline = (Get-Date).AddSeconds(10)
    do {
        Start-Sleep -Milliseconds 150
        $process.Refresh()
    } while ($process.MainWindowHandle -eq 0 -and (Get-Date) -lt $deadline)
    if ($process.MainWindowHandle -eq 0) {
        throw "window did not appear"
    }
    $first = $process.MainWindowHandle
    Focus-Hwnd $first
    $results.windows_before = [NibP1Input]::WindowsFor([uint32]$process.Id).Length

    Send-Combo @(0x11, 0x10) 0x4E
    $deadline = (Get-Date).AddSeconds(5)
    do {
        Start-Sleep -Milliseconds 150
        $windows = [NibP1Input]::WindowsFor([uint32]$process.Id)
    } while ($windows.Length -lt 2 -and (Get-Date) -lt $deadline)
    $results.windows_after_new = $windows.Length
    if ($windows.Length -lt 2) {
        throw "multi-window command did not create a second HWND"
    }
    $second = $windows | Where-Object { $_ -ne $first } | Select-Object -First 1

    Focus-Hwnd $second
    Save-Snapshot (Join-Path $work "second-window.png")
    $results.second_window_snapshot = $true

    Focus-Hwnd $first
    Send-Combo @(0x11, 0x10) 0x44
    Focus-Hwnd $second
    Save-Snapshot (Join-Path $work "second-dark.png")
    $results.shared_theme_snapshot = $true
    Focus-Hwnd $first
    Send-Combo @(0x11, 0x10) 0x44

    Focus-Hwnd $first
    Save-Snapshot (Join-Path $work "single.png")

    Send-Combo @(0x11, 0x10) 0x27
    Save-Snapshot (Join-Path $work "split-right.png")
    $results.split_right_snapshot = $true
    Send-Vk -Vk 0x22 -GapMs 140
    Send-Vk -Vk 0x22 -GapMs 140
    Send-Vk -Vk 0x22 -GapMs 220
    Save-Snapshot (Join-Path $work "independent-scroll.png")
    $results.independent_scroll_snapshot = $true

    Send-Combo @(0x11, 0x10) 0x28
    Save-Snapshot (Join-Path $work "split-down.png")
    $results.split_down_snapshot = $true

    Send-Combo @(0x11, 0x12) 0x50
    Save-Snapshot (Join-Path $work "pane-switch.png")
    $results.pane_switch_snapshot = $true

    Send-Combo @(0x11, 0x12) 0xDC
    Save-Snapshot (Join-Path $work "split-closed.png")
    $results.close_split_snapshot = $true
    $results.passed = $true
}
finally {
    if ($null -ne $process -and -not $process.HasExited) {
        foreach ($hwnd in [NibP1Input]::WindowsFor([uint32]$process.Id)) {
            [NibP1Input]::PostMessageW($hwnd, 0x0010, [IntPtr]::Zero, [IntPtr]::Zero) | Out-Null
        }
        if (-not $process.WaitForExit(5000)) {
            $process.Kill()
            $process.WaitForExit()
        }
    }
    $env:APPDATA = $oldAppData
    $env:NIB_SPIKE_SNAPSHOT = $oldSnapshot
    Remove-Item Env:\NIB_SNAPSHOT_MS -ErrorAction SilentlyContinue
    if ($null -eq $oldNoBackup) { Remove-Item Env:\NIB_NO_BACKUP -ErrorAction SilentlyContinue } else { $env:NIB_NO_BACKUP = $oldNoBackup }
    if ($null -eq $oldNoSession) { Remove-Item Env:\NIB_NO_SESSION -ErrorAction SilentlyContinue } else { $env:NIB_NO_SESSION = $oldNoSession }
}

$results | ConvertTo-Json -Depth 4 | Set-Content -LiteralPath (Join-Path $work "results.json") -Encoding utf8
$results | ConvertTo-Json -Depth 4
