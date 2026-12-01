param(
    [string]$Exe = "target\release\nib-app.exe",
    [ValidateSet("light", "dark")]
    [string]$Theme = "light"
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
using System.Runtime.InteropServices;
public static class NibSmokeInput {
    [DllImport("user32.dll")] public static extern void keybd_event(byte vk, byte scan, uint flags, UIntPtr extra);
    [DllImport("user32.dll")] public static extern uint MapVirtualKeyW(uint code, uint map);
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr hwnd);
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr hwnd, out uint processId);
    [DllImport("user32.dll")] public static extern bool AttachThreadInput(uint attach, uint attachTo, bool attachFlag);
    [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr hwnd, int command);
    [DllImport("user32.dll")] public static extern bool BringWindowToTop(IntPtr hwnd);
}
'@

function Send-Vk {
    param([int]$Vk, [int]$HoldMs = 30, [int]$GapMs = 60)
    $scan = [NibSmokeInput]::MapVirtualKeyW($Vk, 0)
    [NibSmokeInput]::keybd_event($Vk, $scan, 0, [UIntPtr]::Zero)
    Start-Sleep -Milliseconds $HoldMs
    [NibSmokeInput]::keybd_event($Vk, $scan, 2, [UIntPtr]::Zero)
    Start-Sleep -Milliseconds $GapMs
}

function Send-Ctrl {
    param([int]$Vk)
    [NibSmokeInput]::keybd_event(0x11, 0, 0, [UIntPtr]::Zero)
    Start-Sleep -Milliseconds 20
    Send-Vk -Vk $Vk -GapMs 40
    [NibSmokeInput]::keybd_event(0x11, 0, 2, [UIntPtr]::Zero)
    Start-Sleep -Milliseconds 80
}

function Send-Shift {
    param([int]$Vk)
    [NibSmokeInput]::keybd_event(0x10, 0, 0, [UIntPtr]::Zero)
    Start-Sleep -Milliseconds 20
    Send-Vk -Vk $Vk -GapMs 40
    [NibSmokeInput]::keybd_event(0x10, 0, 2, [UIntPtr]::Zero)
    Start-Sleep -Milliseconds 80
}

function Focus-Nib {
    param([IntPtr]$Hwnd, [int]$ProcessId)
    $shell = New-Object -ComObject WScript.Shell
    for ($attempt = 0; $attempt -lt 8; $attempt++) {
        $shell.AppActivate($ProcessId) | Out-Null
        [NibSmokeInput]::ShowWindow($Hwnd, 9) | Out-Null
        [NibSmokeInput]::BringWindowToTop($Hwnd) | Out-Null
        $foreground = [NibSmokeInput]::GetForegroundWindow()
        $ignored = 0
        $foregroundThread = [NibSmokeInput]::GetWindowThreadProcessId($foreground, [ref]$ignored)
        $targetThread = [NibSmokeInput]::GetWindowThreadProcessId($Hwnd, [ref]$ignored)
        if ($foregroundThread -ne $targetThread) {
            [NibSmokeInput]::AttachThreadInput($foregroundThread, $targetThread, $true) | Out-Null
        }
        [NibSmokeInput]::SetForegroundWindow($Hwnd) | Out-Null
        if ($foregroundThread -ne $targetThread) {
            [NibSmokeInput]::AttachThreadInput($foregroundThread, $targetThread, $false) | Out-Null
        }
        Start-Sleep -Milliseconds 120
        if ([NibSmokeInput]::GetForegroundWindow() -eq $Hwnd) {
            return
        }
    }
    throw "foreground window is not Nib"
}

$work = Join-Path $root "target\m1-smoke"
New-Item -ItemType Directory -Force -Path $work | Out-Null
$file = Join-Path $work "edit-smoke.txt"
$log = Join-Path $work "smoke.log"
$snapshot = Join-Path $work "m1-$Theme.png"
Remove-Item -LiteralPath $log -ErrorAction SilentlyContinue
Remove-Item -LiteralPath $snapshot -ErrorAction SilentlyContinue
Set-Content -LiteralPath $file -Value "abc`ndef`n" -NoNewline -Encoding utf8

$env:NIB_OPEN_PATH = $file
$env:NIB_IME_LOG = $log
$env:NIB_SPIKE_SNAPSHOT = $snapshot
$process = Start-Process -FilePath $exePath -ArgumentList @("--english", "--theme=$Theme") -PassThru
try {
    $deadline = (Get-Date).AddSeconds(10)
    do {
        Start-Sleep -Milliseconds 200
        $process.Refresh()
    } while ($process.MainWindowHandle -eq 0 -and (Get-Date) -lt $deadline)
    if ($process.MainWindowHandle -eq 0) {
        throw "window did not appear"
    }
    Focus-Nib $process.MainWindowHandle $process.Id
    Start-Sleep -Milliseconds 600

    Send-Vk -Vk 0x23
    Send-Vk -Vk 0x0D
    foreach ($character in "hello".ToCharArray()) {
        Send-Vk -Vk ([int][char]::ToUpperInvariant($character))
    }
    Send-Vk -Vk 0x20
    Send-Ctrl -Vk 0x53
    Start-Sleep -Milliseconds 400
    $afterInsert = Get-Content -LiteralPath $file -Raw

    Send-Ctrl -Vk 0x5A
    Send-Ctrl -Vk 0x53
    Start-Sleep -Milliseconds 400
    $afterUndo = Get-Content -LiteralPath $file -Raw

    Send-Ctrl -Vk 0x59
    Send-Ctrl -Vk 0x53
    Start-Sleep -Milliseconds 400
    $afterRedo = Get-Content -LiteralPath $file -Raw

    Send-Vk -Vk 0x24
    Send-Shift -Vk 0x23
    Send-Ctrl -Vk 0x43
    Send-Vk -Vk 0x23
    Send-Vk -Vk 0x0D
    Send-Ctrl -Vk 0x56
    Send-Ctrl -Vk 0x53
    Start-Sleep -Milliseconds 400
    $afterPaste = Get-Content -LiteralPath $file -Raw

    Send-Ctrl -Vk 0x5A
    Send-Ctrl -Vk 0x53
    Start-Sleep -Milliseconds 400
    $afterPasteUndo = Get-Content -LiteralPath $file -Raw

    Send-Ctrl -Vk 0x46
    foreach ($character in "def".ToCharArray()) {
        Send-Vk -Vk ([int][char]::ToUpperInvariant($character))
    }
    Start-Sleep -Milliseconds 200
    Send-Vk -Vk 0x0D -HoldMs 60 -GapMs 200
    Send-Vk -Vk 0x0D -HoldMs 60 -GapMs 200
    Send-Vk -Vk 0x1B
    Send-Vk -Vk 0x7B
    Start-Sleep -Milliseconds 600

    "after_insert=$($afterInsert -replace "`n", '\n')"
    "after_undo=$($afterUndo -replace "`n", '\n')"
    "after_redo=$($afterRedo -replace "`n", '\n')"
    "after_paste=$($afterPaste -replace "`n", '\n')"
    "after_paste_undo=$($afterPasteUndo -replace "`n", '\n')"
    "snapshot=$snapshot exists=$(Test-Path -LiteralPath $snapshot)"
    if (Test-Path -LiteralPath $log) {
        "--- log tail ---"
        Get-Content -LiteralPath $log | Select-Object -Last 30
    }
} finally {
    if (-not $process.HasExited) {
        $process.Kill()
        $process.WaitForExit()
    }
    Remove-Item Env:\NIB_OPEN_PATH -ErrorAction SilentlyContinue
    Remove-Item Env:\NIB_IME_LOG -ErrorAction SilentlyContinue
    Remove-Item Env:\NIB_SPIKE_SNAPSHOT -ErrorAction SilentlyContinue
}

