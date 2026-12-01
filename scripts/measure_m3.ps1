param(
    [string]$Exe = "target\release\nib-app.exe",
    [ValidateSet("light", "dark")]
    [string]$Theme = "light",
    [switch]$Regenerate,
    [switch]$SkipTyping,
    [switch]$SkipScroll,
    [switch]$Hardware,
    [switch]$SoftwareHwnd,
    [switch]$SoftwareDc,
    [switch]$Plain,
    [switch]$RealKeys,
    [int]$LegacyCharDelayMs = 0,
    [switch]$AtEnd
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
public static class NibM3Input {
    [DllImport("user32.dll")] public static extern void keybd_event(byte vk, byte scan, uint flags, UIntPtr extra);
    [DllImport("user32.dll")] public static extern uint MapVirtualKeyW(uint code, uint map);
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr hwnd);
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr hwnd, int command);
    [DllImport("user32.dll")] public static extern bool BringWindowToTop(IntPtr hwnd);
    [DllImport("user32.dll")] public static extern bool AttachThreadInput(uint attach, uint attachTo, bool attachFlag);
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr hwnd, out uint processId);
    [DllImport("user32.dll")] public static extern uint GetDpiForWindow(IntPtr hwnd);
    [DllImport("user32.dll")] public static extern bool PostMessageW(IntPtr hwnd, uint msg, IntPtr wparam, IntPtr lparam);
}
'@

function Send-Vk {
    param([int]$Vk, [int]$HoldMs = 20, [int]$GapMs = 35)
    $scan = [NibM3Input]::MapVirtualKeyW($Vk, 0)
    [NibM3Input]::keybd_event($Vk, $scan, 0, [UIntPtr]::Zero)
    Start-Sleep -Milliseconds $HoldMs
    [NibM3Input]::keybd_event($Vk, $scan, 2, [UIntPtr]::Zero)
    Start-Sleep -Milliseconds $GapMs
}

function Send-Char {
    param([IntPtr]$Hwnd, [char]$Character)
    [NibM3Input]::PostMessageW($Hwnd, 0x0100, [IntPtr]0x87, [IntPtr]::Zero) | Out-Null
    if ($LegacyCharDelayMs -gt 0) {
        Start-Sleep -Milliseconds $LegacyCharDelayMs
    }
    [NibM3Input]::PostMessageW($Hwnd, 0x0102, [IntPtr][int]$Character, [IntPtr]::Zero) | Out-Null
    Start-Sleep -Milliseconds 90
}

function Send-Combo {
    param([int[]]$Modifiers, [int]$Vk, [int]$GapMs = 120)
    foreach ($modifier in $Modifiers) {
        [NibM3Input]::keybd_event($modifier, 0, 0, [UIntPtr]::Zero)
        Start-Sleep -Milliseconds 12
    }
    Send-Vk -Vk $Vk -GapMs 25
    for ($index = $Modifiers.Count - 1; $index -ge 0; $index--) {
        [NibM3Input]::keybd_event($Modifiers[$index], 0, 2, [UIntPtr]::Zero)
        Start-Sleep -Milliseconds 12
    }
    Start-Sleep -Milliseconds $GapMs
}

function Focus-Nib {
    param([IntPtr]$Hwnd, [int]$ProcessId)
    $shell = New-Object -ComObject WScript.Shell
    for ($attempt = 0; $attempt -lt 8; $attempt++) {
        $shell.AppActivate($ProcessId) | Out-Null
        [NibM3Input]::ShowWindow($Hwnd, 9) | Out-Null
        [NibM3Input]::BringWindowToTop($Hwnd) | Out-Null
        $foreground = [NibM3Input]::GetForegroundWindow()
        $ignored = 0
        $foregroundThread = [NibM3Input]::GetWindowThreadProcessId($foreground, [ref]$ignored)
        $targetThread = [NibM3Input]::GetWindowThreadProcessId($Hwnd, [ref]$ignored)
        if ($foregroundThread -ne $targetThread) {
            [NibM3Input]::AttachThreadInput($foregroundThread, $targetThread, $true) | Out-Null
        }
        [NibM3Input]::SetForegroundWindow($Hwnd) | Out-Null
        if ($foregroundThread -ne $targetThread) {
            [NibM3Input]::AttachThreadInput($foregroundThread, $targetThread, $false) | Out-Null
        }
        Start-Sleep -Milliseconds 100
        if ([NibM3Input]::GetForegroundWindow() -eq $Hwnd) {
            return
        }
    }
    throw "foreground window is not Nib"
}

$work = Join-Path $root "target\m3-perf"
New-Item -ItemType Directory -Force -Path $work | Out-Null
$sourceExt = if ($Plain) { "txt" } else { "rs" }
$source = Join-Path $work "source-100k.$sourceExt"
if ($Regenerate -or -not (Test-Path -LiteralPath $source)) {
    $builder = [System.Text.StringBuilder]::new()
    for ($index = 0; $index -lt 10000; $index++) {
        $id = $index.ToString("D6")
        [void]$builder.AppendLine("pub struct Widget$id { value: i32 } // generated item $id")
        [void]$builder.AppendLine("")
        [void]$builder.AppendLine("impl Widget$id {")
        [void]$builder.AppendLine("    pub fn new(value: i32) -> Self { Self { value } }")
        [void]$builder.AppendLine("    pub fn score(&self) -> f64 {")
        [void]$builder.AppendLine("        let label = `"nib-$id`";")
        [void]$builder.AppendLine("        let scale = 1.5;")
        [void]$builder.AppendLine("        self.value as f64 * scale")
        [void]$builder.AppendLine("    }")
        [void]$builder.AppendLine("}")
        [void]$builder.AppendLine("")
    }
    [System.IO.File]::WriteAllText($source, $builder.ToString(), [System.Text.UTF8Encoding]::new($false))
}

$summaryPath = Join-Path $work "summary-$Theme.json"
$snapshot = Join-Path $work "source-$Theme.png"
$env:NIB_PROBE_SUMMARY = $summaryPath
$env:NIB_SPIKE_SNAPSHOT = $snapshot
$env:NIB_SNAPSHOT_MS = "900000"
$process = $null
$peakPrivate = 0.0
$peakWorking = 0.0

try {
    $renderArgs = @($source, "--english", "--theme=$Theme", "--seconds=16")
    if ($Hardware) {
        $renderArgs += "--render=hardware"
    } elseif ($SoftwareHwnd) {
        $renderArgs += "--render=software"
    } elseif ($SoftwareDc) {
        $renderArgs += "--render=software-dc"
    }
    $process = Start-Process -FilePath $exePath `
        -ArgumentList $renderArgs `
        -PassThru
    $deadline = (Get-Date).AddSeconds(12)
    do {
        Start-Sleep -Milliseconds 150
        $process.Refresh()
    } while ($process.MainWindowHandle -eq 0 -and (Get-Date) -lt $deadline)
    if ($process.MainWindowHandle -eq 0) {
        throw "window did not appear"
    }
    $hwnd = $process.MainWindowHandle
    Focus-Nib $hwnd $process.Id
    $dpi = [NibM3Input]::GetDpiForWindow($hwnd)

    $sampling = $true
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
            Start-Sleep -Milliseconds 250
        }
        [pscustomobject]@{
            peak_private_mb = [Math]::Round($peakPrivate, 2)
            peak_ws_mb = [Math]::Round($peakWorking, 2)
        }
    }

    Start-Sleep -Milliseconds 1800
    if (-not $SkipScroll) {
        for ($index = 0; $index -lt 36; $index++) {
            Send-Vk -Vk 0x22 -HoldMs 12 -GapMs 50
        }
    }
    if (-not $SkipTyping) {
        if (-not $SkipScroll) {
            Send-Combo @(0x11) 0x24 -GapMs 250
        } elseif ($AtEnd) {
            Send-Combo @(0x11) 0x23 -GapMs 250
        }
        $typingText = if ($RealKeys) {
            "let syntax probe"
        } else {
            "let syntax_probe = 42;"
        }
        foreach ($character in $typingText.ToCharArray()) {
            if ($RealKeys) {
                Send-Vk -Vk ([int][char]::ToUpperInvariant($character)) -HoldMs 8 -GapMs 90
            } else {
                Send-Char $hwnd $character
            }
        }
    }
    Start-Sleep -Milliseconds 450
    Send-Vk -Vk 0x7B -HoldMs 30 -GapMs 400
    if (-not (Test-Path -LiteralPath $snapshot)) {
        throw "snapshot was not written"
    }
    if (-not $process.WaitForExit(22000)) {
        throw "Nib did not exit after the deadline"
    }
    $sample = Receive-Job -Job $sampler -Wait
    $sampling = $false
    $peakPrivate = $sample.peak_private_mb
    $peakWorking = $sample.peak_ws_mb
    if (-not (Test-Path -LiteralPath $summaryPath)) {
        throw "probe summary was not written"
    }
    $summary = Get-Content -LiteralPath $summaryPath -Raw | ConvertFrom-Json
    $fileInfo = Get-Item -LiteralPath $source
    $lineCount = ([System.IO.File]::ReadAllText($source).Split("`n")).Count - 1
    $report = [ordered]@{
        theme = $Theme
        skip_typing = [bool]$SkipTyping
        skip_scroll = [bool]$SkipScroll
        hardware = [bool]$Hardware
        software_hwnd = [bool]$SoftwareHwnd
        software_dc = [bool]$SoftwareDc
        plain = [bool]$Plain
        real_keys = [bool]$RealKeys
        legacy_char_delay_ms = $LegacyCharDelayMs
        at_end = [bool]$AtEnd
        file = $source
        bytes = $fileInfo.Length
        lines = $lineCount
        dpi = $dpi
        screenshot = $snapshot
        peak_private_mb = $peakPrivate
        peak_ws_mb = $peakWorking
        summary = $summary
    }
    $json = $report | ConvertTo-Json -Depth 8
    $json | Set-Content -LiteralPath (Join-Path $work "report-$Theme.json") -Encoding utf8
    Copy-Item -LiteralPath $summaryPath -Destination (Join-Path $root "docs\metrics\m3-source-$Theme.json") -Force
    Copy-Item -LiteralPath $snapshot -Destination (Join-Path $root "docs\ui\m3-syntax-$Theme.png") -Force
    $json
} finally {
    if ($null -ne $process -and -not $process.HasExited) {
        $process.Kill()
        $process.WaitForExit()
    }
    if ($null -ne $sampler) {
        Remove-Job -Job $sampler -Force -ErrorAction SilentlyContinue
    }
    Remove-Item Env:\NIB_PROBE_SUMMARY -ErrorAction SilentlyContinue
    Remove-Item Env:\NIB_SPIKE_SNAPSHOT -ErrorAction SilentlyContinue
    Remove-Item Env:\NIB_SNAPSHOT_MS -ErrorAction SilentlyContinue
}
