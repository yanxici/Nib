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
public static class NibP1WrapInput {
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
    $scan = [NibP1WrapInput]::MapVirtualKeyW($Vk, 0)
    [NibP1WrapInput]::keybd_event($Vk, $scan, 0, [UIntPtr]::Zero)
    Start-Sleep -Milliseconds $HoldMs
    [NibP1WrapInput]::keybd_event($Vk, $scan, 2, [UIntPtr]::Zero)
    Start-Sleep -Milliseconds $GapMs
}

function Send-Combo {
    param([int[]]$Modifiers, [int]$Vk, [int]$GapMs = 260)
    Focus-Hwnd $script:TargetHwnd
    foreach ($modifier in $Modifiers) {
        [NibP1WrapInput]::keybd_event($modifier, 0, 0, [UIntPtr]::Zero)
        Start-Sleep -Milliseconds 80
    }
    if ($Modifiers -contains 0x12) {
        Send-Vk -Vk $Vk -HoldMs 80 -GapMs 40
    } else {
        [NibP1WrapInput]::PostMessageW($script:TargetHwnd, 0x0100, [IntPtr]$Vk, [IntPtr]1) | Out-Null
        Start-Sleep -Milliseconds 35
        [NibP1WrapInput]::PostMessageW($script:TargetHwnd, 0x0101, [IntPtr]$Vk, [IntPtr]0) | Out-Null
        Start-Sleep -Milliseconds 35
    }
    for ($index = $Modifiers.Count - 1; $index -ge 0; $index--) {
        [NibP1WrapInput]::keybd_event($Modifiers[$index], 0, 2, [UIntPtr]::Zero)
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
        [NibP1WrapInput]::GetWindowThreadProcessId($Hwnd, [ref]$owner) | Out-Null
        $shell.AppActivate([int]$owner) | Out-Null
        [NibP1WrapInput]::ShowWindow($Hwnd, 9) | Out-Null
        [NibP1WrapInput]::BringWindowToTop($Hwnd) | Out-Null
        $foreground = [NibP1WrapInput]::GetForegroundWindow()
        $ignored = 0
        $foregroundThread = [NibP1WrapInput]::GetWindowThreadProcessId($foreground, [ref]$ignored)
        $targetThread = [NibP1WrapInput]::GetWindowThreadProcessId($Hwnd, [ref]$ignored)
        if ($foregroundThread -ne $targetThread) {
            [NibP1WrapInput]::AttachThreadInput($foregroundThread, $targetThread, $true) | Out-Null
        }
        [NibP1WrapInput]::SetForegroundWindow($Hwnd) | Out-Null
        if ($foregroundThread -ne $targetThread) {
            [NibP1WrapInput]::AttachThreadInput($foregroundThread, $targetThread, $false) | Out-Null
        }
        Start-Sleep -Milliseconds 120
        if ([NibP1WrapInput]::GetForegroundWindow() -eq $Hwnd) {
            return
        }
    }
    throw "foreground window is not Nib"
}

function Save-Snapshot {
    param([string]$Path)
    Focus-Hwnd $script:TargetHwnd
    Remove-Item -LiteralPath $script:Snapshot -ErrorAction SilentlyContinue
    Send-Vk -Vk 0x7B -HoldMs 30 -GapMs 60
    Start-Sleep -Milliseconds 500
    $deadline = (Get-Date).AddSeconds(5)
    while (-not (Test-Path -LiteralPath $script:Snapshot) -and (Get-Date) -lt $deadline) {
        Start-Sleep -Milliseconds 100
    }
    if (-not (Test-Path -LiteralPath $script:Snapshot)) {
        throw "snapshot was not written: $Path"
    }
    Copy-Item -LiteralPath $script:Snapshot -Destination $Path -Force
}

$work = Join-Path $root "target\p1-split-wrap-fold-smoke"
if (Test-Path -LiteralPath $work) {
    Remove-Item -LiteralPath $work -Recurse -Force
}
New-Item -ItemType Directory -Force -Path $work | Out-Null
$appData = Join-Path $work "appdata"
New-Item -ItemType Directory -Force -Path $appData | Out-Null
$sample = Join-Path $work "wrap_fold.rs"
$longLine = "    let long_value = `"" + ("wide_token_" * 36) + "`";"
$sampleLines = @("fn main() {", $longLine, "    fn inner() {")
$sampleLines += 1..20 | ForEach-Object { "        let nested_$_ = $_;" }
$sampleLines += @("    }", "    inner();", "}")
$sampleLines += @(
    "fn long_outside() {",
    "    let outside_value = `"" + ("outer_token_" * 32) + "`";",
    "}"
)
$sampleLines += 1..60 | ForEach-Object { "fn filler_$_() { let value_$_ = $_; }" }
Set-Content -LiteralPath $sample -Value ($sampleLines -join "`n") -NoNewline -Encoding utf8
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
    folded_snapshot = $false
    wrapped_snapshot = $false
    split_wrap_fold_snapshot = $false
    independent_scroll_snapshot = $false
    switched_pane_snapshot = $false
    passed = $false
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
    $hwnd = $process.MainWindowHandle
    $script:TargetHwnd = $hwnd
    Focus-Hwnd $hwnd
    Start-Sleep -Milliseconds 1600

    Send-Combo @(0x11, 0x10) 0xDB
    Start-Sleep -Milliseconds 500
    Save-Snapshot (Join-Path $work "folded.png")
    $results.folded_snapshot = $true

    Send-Combo @(0x12) 0x5A
    Start-Sleep -Milliseconds 600
    Save-Snapshot (Join-Path $work "wrapped.png")
    $results.wrapped_snapshot = $true

    Send-Combo @(0x11, 0x10) 0x27
    Start-Sleep -Milliseconds 1200
    Save-Snapshot (Join-Path $work "split-wrap-fold.png")
    $results.split_wrap_fold_snapshot = $true

    1..8 | ForEach-Object { Send-Vk -Vk 0x22 -GapMs 90 }
    Start-Sleep -Milliseconds 500
    Save-Snapshot (Join-Path $work "split-wrap-scroll.png")
    $results.independent_scroll_snapshot = $true

    Send-Combo @(0x11, 0x12) 0x50
    Start-Sleep -Milliseconds 500
    Save-Snapshot (Join-Path $work "switched-pane.png")
    $results.switched_pane_snapshot = $true
    $results.passed = $true
}
finally {
    if ($null -ne $process -and -not $process.HasExited) {
        foreach ($window in [NibP1WrapInput]::WindowsFor([uint32]$process.Id)) {
            [NibP1WrapInput]::PostMessageW($window, 0x0010, [IntPtr]::Zero, [IntPtr]::Zero) | Out-Null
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
