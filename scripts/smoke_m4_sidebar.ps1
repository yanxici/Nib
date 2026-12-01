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
    throw "Missing $exePath"
}

Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class NibSidebarInput {
    [DllImport("user32.dll")] public static extern bool PostMessageW(IntPtr hwnd, uint msg, IntPtr wparam, IntPtr lparam);
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr hwnd);
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr hwnd, out uint processId);
    [DllImport("user32.dll")] public static extern bool AttachThreadInput(uint attach, uint attachTo, bool attachFlag);
    [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr hwnd, int command);
    [DllImport("user32.dll")] public static extern bool BringWindowToTop(IntPtr hwnd);
    [DllImport("user32.dll")] public static extern uint GetDpiForWindow(IntPtr hwnd);
    [DllImport("user32.dll")] public static extern bool SetProcessDpiAwarenessContext(IntPtr value);
    [DllImport("user32.dll")] public static extern void keybd_event(byte vk, byte scan, uint flags, UIntPtr extra);
    [DllImport("user32.dll")] public static extern uint MapVirtualKeyW(uint code, uint map);
}
'@
[NibSidebarInput]::SetProcessDpiAwarenessContext([IntPtr](-4)) | Out-Null

function Focus-Nib {
    param([IntPtr]$Hwnd, [int]$ProcessId)
    $shell = New-Object -ComObject WScript.Shell
    for ($attempt = 0; $attempt -lt 8; $attempt++) {
        $shell.AppActivate($ProcessId) | Out-Null
        [NibSidebarInput]::ShowWindow($Hwnd, 9) | Out-Null
        [NibSidebarInput]::BringWindowToTop($Hwnd) | Out-Null
        $foreground = [NibSidebarInput]::GetForegroundWindow()
        $ignored = 0
        $foregroundThread = [NibSidebarInput]::GetWindowThreadProcessId($foreground, [ref]$ignored)
        $targetThread = [NibSidebarInput]::GetWindowThreadProcessId($Hwnd, [ref]$ignored)
        if ($foregroundThread -ne $targetThread) {
            [NibSidebarInput]::AttachThreadInput($foregroundThread, $targetThread, $true) | Out-Null
        }
        [NibSidebarInput]::SetForegroundWindow($Hwnd) | Out-Null
        if ($foregroundThread -ne $targetThread) {
            [NibSidebarInput]::AttachThreadInput($foregroundThread, $targetThread, $false) | Out-Null
        }
        Start-Sleep -Milliseconds 120
        if ([NibSidebarInput]::GetForegroundWindow() -eq $Hwnd) {
            return
        }
    }
    throw "foreground window is not Nib"
}

function Wait-NibWindow {
    param($Process)
    $deadline = (Get-Date).AddSeconds(10)
    do {
        Start-Sleep -Milliseconds 120
        $Process.Refresh()
    } while ($Process.MainWindowHandle -eq 0 -and (Get-Date) -lt $deadline)
    if ($Process.MainWindowHandle -eq 0) {
        throw "window did not appear"
    }
    Focus-Nib $Process.MainWindowHandle $Process.Id
    Start-Sleep -Milliseconds 500
}

function Send-Mouse {
    param([IntPtr]$Hwnd, [uint32]$Message, [int]$X, [int]$Y, [int]$Buttons = 0)
    $packed = ($X -band 0xFFFF) -bor (($Y -band 0xFFFF) -shl 16)
    [NibSidebarInput]::PostMessageW($Hwnd, $Message, [IntPtr]$Buttons, [IntPtr]$packed) | Out-Null
    Start-Sleep -Milliseconds 70
}

function Set-SidebarWidth {
    param([IntPtr]$Hwnd, [double]$Scale, [int]$CurrentWidth, [int]$DesiredWidth)
    $startX = [int][Math]::Round((44.0 + $CurrentWidth) * $Scale)
    $targetX = [int][Math]::Round((44.0 + $DesiredWidth) * $Scale)
    $y = [int][Math]::Round(120.0 * $Scale)
    Send-Mouse $Hwnd 0x0201 $startX $y 1
    Send-Mouse $Hwnd 0x0200 $targetX $y 1
    Send-Mouse $Hwnd 0x0202 $targetX $y 0
    Start-Sleep -Milliseconds 250
}

function Save-Snapshot {
    param([IntPtr]$Hwnd, [string]$Path)
    Remove-Item -LiteralPath $script:Snapshot -ErrorAction SilentlyContinue
    [NibSidebarInput]::keybd_event(0x7B, 0, 0, [UIntPtr]::Zero)
    Start-Sleep -Milliseconds 30
    [NibSidebarInput]::keybd_event(0x7B, 0, 2, [UIntPtr]::Zero)
    $deadline = (Get-Date).AddSeconds(5)
    $lastSize = -1
    while ((Get-Date) -lt $deadline) {
        if (Test-Path -LiteralPath $script:Snapshot) {
            $size = (Get-Item -LiteralPath $script:Snapshot).Length
            if ($size -gt 1000 -and $size -eq $lastSize) {
                break
            }
            $lastSize = $size
        }
        Start-Sleep -Milliseconds 100
    }
    if (-not (Test-Path -LiteralPath $script:Snapshot) -or
        (Get-Item -LiteralPath $script:Snapshot).Length -le 1000) {
        throw "snapshot was not written"
    }
    Start-Sleep -Milliseconds 150
    Copy-Item -LiteralPath $script:Snapshot -Destination $Path -Force
}

function Stop-Nib {
    param($Process)
    if (-not $Process.HasExited) {
        [NibSidebarInput]::PostMessageW($Process.MainWindowHandle, 0x0010, [IntPtr]::Zero, [IntPtr]::Zero) | Out-Null
        if (-not $Process.WaitForExit(5000)) {
            $Process.Kill()
            $Process.WaitForExit()
        }
    }
}

$work = Join-Path $root "target\m4-sidebar"
if (Test-Path -LiteralPath $work) {
    Remove-Item -LiteralPath $work -Recurse -Force
}
New-Item -ItemType Directory -Force -Path $work | Out-Null
$appData = Join-Path $work "appdata"
New-Item -ItemType Directory -Force -Path $appData | Out-Null
$settingsPath = Join-Path $appData "Nib\settings.toml"
$script:Snapshot = Join-Path $work "window.png"
$oldAppData = $env:APPDATA
$oldSnapshot = $env:NIB_SPIKE_SNAPSHOT
$env:APPDATA = $appData
$env:NIB_SPIKE_SNAPSHOT = $script:Snapshot
$env:NIB_SNAPSHOT_MS = "900000"
$process = $null
$result = [ordered]@{
    started_at = (Get-Date).ToString("o")
    settings_path = $settingsPath
}

try {
    $process = Start-Process -FilePath $exePath `
        -ArgumentList @("--english", "--theme=$Theme") `
        -PassThru
    Wait-NibWindow $process
    $hwnd = $process.MainWindowHandle
    $result.dpi = [NibSidebarInput]::GetDpiForWindow($hwnd)
    $scale = $result.dpi / 96.0

    Set-SidebarWidth $hwnd $scale 248 500
    $result.max_clamp_saved = (Get-Content -LiteralPath $settingsPath -Raw).Contains("sidebar_width = 420")
    Save-Snapshot $hwnd (Join-Path $work "max-$Theme.png")

    Set-SidebarWidth $hwnd $scale 420 0
    $result.min_clamp_saved = (Get-Content -LiteralPath $settingsPath -Raw).Contains("sidebar_width = 160")
    Save-Snapshot $hwnd (Join-Path $work "min-$Theme.png")

    Set-SidebarWidth $hwnd $scale 160 360
    $result.drag_saved = (Get-Content -LiteralPath $settingsPath -Raw).Contains("sidebar_width = 360")
    Save-Snapshot $hwnd (Join-Path $work "dragged-$Theme.png")
    $result.settings = Get-Content -LiteralPath $settingsPath -Raw
    Stop-Nib $process

    $process = Start-Process -FilePath $exePath `
        -ArgumentList @("--english", "--theme=$Theme") `
        -PassThru
    Wait-NibWindow $process
    Save-Snapshot $process.MainWindowHandle (Join-Path $work "restored-$Theme.png")
    $result.restored_settings = (Get-Content -LiteralPath $settingsPath -Raw).Contains("sidebar_width = 360")
    $result.screenshots = Get-ChildItem -LiteralPath $work -Filter "*.png" |
        Select-Object -ExpandProperty Name
    $result.finished_at = (Get-Date).ToString("o")
    $json = $result | ConvertTo-Json -Depth 5
    $json | Set-Content -LiteralPath (Join-Path $work "summary.json") -Encoding utf8
    Copy-Item -LiteralPath (Join-Path $work "dragged-$Theme.png") `
        -Destination (Join-Path $root "docs\ui\m4-sidebar-dragged.png") -Force
    Copy-Item -LiteralPath (Join-Path $work "restored-$Theme.png") `
        -Destination (Join-Path $root "docs\ui\m4-sidebar-restored.png") -Force
    $json
} finally {
    if ($null -ne $process) {
        Stop-Nib $process
    }
    $env:APPDATA = $oldAppData
    if ($null -eq $oldSnapshot) {
        Remove-Item Env:\NIB_SPIKE_SNAPSHOT -ErrorAction SilentlyContinue
    } else {
        $env:NIB_SPIKE_SNAPSHOT = $oldSnapshot
    }
    Remove-Item Env:\NIB_SNAPSHOT_MS -ErrorAction SilentlyContinue
}
