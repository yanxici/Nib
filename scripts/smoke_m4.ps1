param(
    [string]$Exe = "target\release\nib-app.exe",
    [switch]$KeepWork,
    [switch]$Portable
)

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

$exePath = if ([System.IO.Path]::IsPathRooted($Exe)) {
    [System.IO.Path]::GetFullPath($Exe)
} else {
    [System.IO.Path]::GetFullPath((Join-Path $root $Exe))
}
if (-not (Test-Path -LiteralPath $exePath)) {
    throw "Missing $exePath. Build nib-app in release mode first."
}

Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class NibM4Input {
    [DllImport("user32.dll")] public static extern void keybd_event(byte vk, byte scan, uint flags, UIntPtr extra);
    [DllImport("user32.dll")] public static extern uint MapVirtualKeyW(uint code, uint map);
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr hwnd);
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr hwnd, int command);
    [DllImport("user32.dll")] public static extern bool BringWindowToTop(IntPtr hwnd);
    [DllImport("user32.dll")] public static extern bool AttachThreadInput(uint attach, uint attachTo, bool attachFlag);
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr hwnd, out uint processId);
    [DllImport("user32.dll")] public static extern bool PostMessageW(IntPtr hwnd, uint msg, IntPtr wparam, IntPtr lparam);
}
'@

function Send-Vk {
    param([int]$Vk, [int]$HoldMs = 22, [int]$GapMs = 60)
    $scan = [NibM4Input]::MapVirtualKeyW($Vk, 0)
    [NibM4Input]::keybd_event($Vk, $scan, 0, [UIntPtr]::Zero)
    Start-Sleep -Milliseconds $HoldMs
    [NibM4Input]::keybd_event($Vk, $scan, 2, [UIntPtr]::Zero)
    Start-Sleep -Milliseconds $GapMs
}

function Send-Combo {
    param([int[]]$Modifiers, [int]$Vk, [int]$GapMs = 180)
    foreach ($modifier in $Modifiers) {
        [NibM4Input]::keybd_event($modifier, 0, 0, [UIntPtr]::Zero)
        Start-Sleep -Milliseconds 15
    }
    [NibM4Input]::PostMessageW($script:TargetHwnd, 0x0100, [IntPtr]$Vk, [IntPtr]1) | Out-Null
    Start-Sleep -Milliseconds 30
    [NibM4Input]::PostMessageW($script:TargetHwnd, 0x0101, [IntPtr]$Vk, [IntPtr]0) | Out-Null
    Start-Sleep -Milliseconds 30
    for ($index = $Modifiers.Count - 1; $index -ge 0; $index--) {
        [NibM4Input]::keybd_event($Modifiers[$index], 0, 2, [UIntPtr]::Zero)
        Start-Sleep -Milliseconds 15
    }
    Start-Sleep -Milliseconds $GapMs
}

function Send-Text {
    param([string]$Text)
    foreach ($character in $Text.ToCharArray()) {
        [NibM4Input]::PostMessageW($script:TargetHwnd, 0x0102, [IntPtr][int]$character, [IntPtr]::Zero) | Out-Null
        Start-Sleep -Milliseconds 25
    }
}

function Focus-Nib {
    if ($null -eq $script:ProcessId) {
        return
    }
    $shell = New-Object -ComObject WScript.Shell
    for ($attempt = 0; $attempt -lt 8; $attempt++) {
        $shell.AppActivate($script:ProcessId) | Out-Null
        [NibM4Input]::ShowWindow($script:TargetHwnd, 9) | Out-Null
        [NibM4Input]::BringWindowToTop($script:TargetHwnd) | Out-Null
        $foreground = [NibM4Input]::GetForegroundWindow()
        $ignored = 0
        $foregroundThread = [NibM4Input]::GetWindowThreadProcessId($foreground, [ref]$ignored)
        $targetThread = [NibM4Input]::GetWindowThreadProcessId($script:TargetHwnd, [ref]$ignored)
        if ($foregroundThread -ne $targetThread) {
            [NibM4Input]::AttachThreadInput($foregroundThread, $targetThread, $true) | Out-Null
        }
        [NibM4Input]::SetForegroundWindow($script:TargetHwnd) | Out-Null
        if ($foregroundThread -ne $targetThread) {
            [NibM4Input]::AttachThreadInput($foregroundThread, $targetThread, $false) | Out-Null
        }
        Start-Sleep -Milliseconds 100
        if ([NibM4Input]::GetForegroundWindow() -eq $script:TargetHwnd) {
            return
        }
    }
    throw "foreground window is not Nib"
}

function Save-Snapshot {
    param([string]$Path)
    $null = Focus-Nib
    Remove-Item -LiteralPath $script:Snapshot -ErrorAction SilentlyContinue
    Send-Vk -Vk 0x7B -HoldMs 25 -GapMs 350
    $deadline = (Get-Date).AddSeconds(5)
    while (-not (Test-Path -LiteralPath $script:Snapshot) -and (Get-Date) -lt $deadline) {
        Start-Sleep -Milliseconds 100
    }
    if (-not (Test-Path -LiteralPath $script:Snapshot)) {
        throw "snapshot was not written: $Path"
    }
    Copy-Item -LiteralPath $script:Snapshot -Destination $Path -Force
}

function Wait-Window {
    param($Process, [int]$Seconds = 10)
    $deadline = (Get-Date).AddSeconds($Seconds)
    do {
        Start-Sleep -Milliseconds 150
        $Process.Refresh()
    } while ($Process.MainWindowHandle -eq 0 -and (Get-Date) -lt $deadline)
    if ($Process.MainWindowHandle -eq 0) {
        throw "window did not appear"
    }
    $script:TargetHwnd = $Process.MainWindowHandle
    $script:ProcessId = $Process.Id
    Focus-Nib
    Start-Sleep -Milliseconds 700
}

function Stop-Nib {
    param($Process)
    if (-not $Process.HasExited) {
        [NibM4Input]::PostMessageW($Process.MainWindowHandle, 0x0010, [IntPtr]::Zero, [IntPtr]::Zero) | Out-Null
        if (-not $Process.WaitForExit(5000)) {
            $Process.Kill()
            $Process.WaitForExit()
        }
    }
}

$work = Join-Path $root "target\m4-smoke"
if (Test-Path -LiteralPath $work) {
    Remove-Item -LiteralPath $work -Recurse -Force
}
New-Item -ItemType Directory -Force -Path $work | Out-Null
$appData = Join-Path $work "appdata"
New-Item -ItemType Directory -Force -Path $appData | Out-Null
$sample = Join-Path $work "m4.rs"
$sampleText = "fn main() {`n    let theme = `"light`";`n    let size = 13;`n}`n"
Set-Content -LiteralPath $sample -Value $sampleText -NoNewline -Encoding utf8
$script:Snapshot = Join-Path $work "window.png"
$oldAppData = $env:APPDATA
$oldSnapshot = $env:NIB_SPIKE_SNAPSHOT
$env:APPDATA = $appData
$env:NIB_SPIKE_SNAPSHOT = $script:Snapshot
$env:NIB_SNAPSHOT_MS = "900000"
$env:NIB_IME_LOG = Join-Path $work "input.log"
$process = $null
$results = [ordered]@{
    started_at = (Get-Date).ToString("o")
    portable = [bool]$Portable
}

try {
    $process = Start-Process -FilePath $exePath -ArgumentList @($sample, "--english", "--theme=light") -PassThru
    Wait-Window $process

    Send-Combo @(0x11, 0x10) 0x50
    Send-Text ([string][char]0x67E5 + [string][char]0x627E)
    Save-Snapshot (Join-Path $work "palette-light.png")
    Send-Vk -Vk 0x1B -GapMs 250

    Send-Combo @(0x11) 0xBC
    Save-Snapshot (Join-Path $work "settings-light.png")
    Send-Vk -Vk 0x27 -GapMs 350
    Save-Snapshot (Join-Path $work "settings-dark.png")
    Send-Vk -Vk 0x28 -GapMs 80
    Send-Vk -Vk 0x27 -GapMs 250
    Send-Vk -Vk 0x28 -GapMs 80
    Send-Vk -Vk 0x27 -GapMs 250
    for ($index = 0; $index -lt 8; $index++) {
        Send-Vk -Vk 0x28 -HoldMs 12 -GapMs 35
    }
    Send-Vk -Vk 0x0D -GapMs 160
    Send-Combo @(0x11, 0x12) 0x50 -GapMs 250
    Send-Vk -Vk 0x1B -GapMs 250
    Save-Snapshot (Join-Path $work "editor-dark.png")

    Send-Combo @(0x11, 0x12) 0x50
    Save-Snapshot (Join-Path $work "palette-rebound.png")
    Send-Vk -Vk 0x1B -GapMs 250

    $settingsPath = if ($Portable) {
        Join-Path (Split-Path -Parent $exePath) "NibData\settings.toml"
    } else {
        Join-Path $appData "Nib\settings.toml"
    }
    $results.settings_path = $settingsPath
    $results.settings_exists = Test-Path -LiteralPath $settingsPath
    if ($results.settings_exists) {
        $settingsText = [System.IO.File]::ReadAllText($settingsPath)
        $results.settings = $settingsText
        $results.palette_rebound = $settingsText.Contains('shortcut.command_palette = "Ctrl+Alt+P"')
        $results.theme_dark = $settingsText.Contains('theme = "dark"')
        $results.font_15 = $settingsText.Contains("font_size = 15")
        $results.width_120 = $settingsText.Contains("line_width = 120")
    }
    $results.screenshots = Get-ChildItem -LiteralPath $work -Filter "*.png" | Select-Object -ExpandProperty Name
    if (Test-Path -LiteralPath $env:NIB_IME_LOG) {
        $results.log_tail = @(
            Get-Content -LiteralPath $env:NIB_IME_LOG |
                Select-Object -Last 60 |
                ForEach-Object { [string]$_ }
        )
    }
    $results.finished_at = (Get-Date).ToString("o")
    $json = $results | ConvertTo-Json -Depth 5
    $json | Set-Content -LiteralPath (Join-Path $work "summary.json") -Encoding utf8
    Copy-Item -LiteralPath (Join-Path $work "palette-light.png") -Destination (Join-Path $root "docs\ui\m4-palette-light.png") -Force
    Copy-Item -LiteralPath (Join-Path $work "settings-light.png") -Destination (Join-Path $root "docs\ui\m4-settings-light.png") -Force
    Copy-Item -LiteralPath (Join-Path $work "settings-dark.png") -Destination (Join-Path $root "docs\ui\m4-settings-dark.png") -Force
    Copy-Item -LiteralPath (Join-Path $work "palette-rebound.png") -Destination (Join-Path $root "docs\ui\m4-palette-rebound-dark.png") -Force
    Copy-Item -LiteralPath (Join-Path $work "editor-dark.png") -Destination (Join-Path $root "docs\ui\m4-editor-dark.png") -Force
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
    Remove-Item Env:\NIB_IME_LOG -ErrorAction SilentlyContinue
    if (-not $KeepWork) {
        # Artifacts remain under target/m4-smoke for inspection.
    }
}
