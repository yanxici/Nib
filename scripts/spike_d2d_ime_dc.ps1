param(
    [string]$Exe = "target\release\nib-app.exe",
    [string]$OutDir = "target\ime-check",
    [int]$Seconds = 20
)

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

$exePath = [System.IO.Path]::GetFullPath((Join-Path $root $Exe))
$outPath = [System.IO.Path]::GetFullPath((Join-Path $root $OutDir))
New-Item -ItemType Directory -Force -Path $outPath | Out-Null

Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class NibImeInput {
    [DllImport("user32.dll")] public static extern void keybd_event(byte vk, byte scan, uint flags, UIntPtr extra);
    [DllImport("user32.dll")] public static extern uint MapVirtualKeyW(uint code, uint map);
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr hwnd);
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr hwnd, out uint pid);
    [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr hwnd, int command);
    [DllImport("user32.dll")] public static extern bool BringWindowToTop(IntPtr hwnd);
    [DllImport("user32.dll")] public static extern bool AttachThreadInput(uint attach, uint attachTo, bool attachFlag);
}
'@

function Send-Vk {
    param([int]$Vk, [int]$HoldMs = 40, [int]$GapMs = 110)
    $scan = [NibImeInput]::MapVirtualKeyW($Vk, 0)
    [NibImeInput]::keybd_event($Vk, $scan, 0, [UIntPtr]::Zero)
    Start-Sleep -Milliseconds $HoldMs
    [NibImeInput]::keybd_event($Vk, $scan, 2, [UIntPtr]::Zero)
    Start-Sleep -Milliseconds $GapMs
}

function Focus-Nib {
    param([IntPtr]$Hwnd, [int]$ProcessId)
    $shell = New-Object -ComObject WScript.Shell
    for ($attempt = 0; $attempt -lt 8; $attempt++) {
        $shell.AppActivate($ProcessId) | Out-Null
        [NibImeInput]::ShowWindow($Hwnd, 9) | Out-Null
        [NibImeInput]::BringWindowToTop($Hwnd) | Out-Null
        $foreground = [NibImeInput]::GetForegroundWindow()
        $foregroundPid = 0
        $foregroundThread = [NibImeInput]::GetWindowThreadProcessId($foreground, [ref]$foregroundPid)
        $targetPid = 0
        $targetThread = [NibImeInput]::GetWindowThreadProcessId($Hwnd, [ref]$targetPid)
        if ($foregroundThread -ne $targetThread) {
            [NibImeInput]::AttachThreadInput($foregroundThread, $targetThread, $true) | Out-Null
        }
        [NibImeInput]::SetForegroundWindow($Hwnd) | Out-Null
        if ($foregroundThread -ne $targetThread) {
            [NibImeInput]::AttachThreadInput($foregroundThread, $targetThread, $false) | Out-Null
        }
        Start-Sleep -Milliseconds 150
        if ([NibImeInput]::GetForegroundWindow() -eq $Hwnd) {
            return
        }
    }
    throw "foreground window is not Nib"
}

$logPath = Join-Path $outPath "ime-dc.log"
$snapshot = Join-Path $outPath "ime-dc-tmp.png"
Remove-Item -LiteralPath $logPath, $snapshot -ErrorAction SilentlyContinue

$env:NIB_IME_PROFILE = "ms-pinyin"
$env:NIB_IME_LOG = $logPath
$env:NIB_SPIKE_SNAPSHOT = $snapshot
$env:NIB_SNAPSHOT_MS = "7800"

$process = Start-Process -FilePath $exePath -ArgumentList @("--probe=ime", "--seconds=$Seconds") -PassThru
Start-Sleep -Seconds 6
$process.Refresh()
Focus-Nib $process.MainWindowHandle $process.Id
Start-Sleep -Milliseconds 500

foreach ($character in "nihao".ToCharArray()) {
    $vk = [int][char]::ToUpperInvariant($character)
    Send-Vk -Vk $vk
}
Start-Sleep -Milliseconds 1400
if (Test-Path -LiteralPath $snapshot) {
    Copy-Item -LiteralPath $snapshot -Destination (Join-Path $outPath "ime-inline-dc.png") -Force
}
Add-Type -AssemblyName System.Drawing
Add-Type -AssemblyName System.Windows.Forms
$screen = [System.Windows.Forms.SystemInformation]::VirtualScreen
$bitmap = [System.Drawing.Bitmap]::new($screen.Width, $screen.Height)
$graphics = [System.Drawing.Graphics]::FromImage($bitmap)
try {
    $graphics.CopyFromScreen($screen.Left, $screen.Top, 0, 0, $screen.Size)
    $bitmap.Save(
        (Join-Path $outPath "ime-candidate-screen.png"),
        [System.Drawing.Imaging.ImageFormat]::Png
    )
} finally {
    $graphics.Dispose()
    $bitmap.Dispose()
}

Send-Vk -Vk 0x20 -GapMs 300
Start-Sleep -Milliseconds 900
Send-Vk -Vk 0x7B -GapMs 300
if (Test-Path -LiteralPath $snapshot) {
    Copy-Item -LiteralPath $snapshot -Destination (Join-Path $outPath "ime-committed-dc.png") -Force
}

Send-Vk -Vk 0x08 -GapMs 300
Start-Sleep -Milliseconds 500

foreach ($character in "nihao".ToCharArray()) {
    $vk = [int][char]::ToUpperInvariant($character)
    Send-Vk -Vk $vk
}
Start-Sleep -Milliseconds 900
$linesBeforeBlur = @(Get-Content -LiteralPath $logPath).Count
[NibImeInput]::ShowWindow($process.MainWindowHandle, 6) | Out-Null
Start-Sleep -Milliseconds 1200
[NibImeInput]::ShowWindow($process.MainWindowHandle, 9) | Out-Null
[NibImeInput]::SetForegroundWindow($process.MainWindowHandle) | Out-Null
Start-Sleep -Milliseconds 900
$blurLines = @(Get-Content -LiteralPath $logPath | Select-Object -Skip $linesBeforeBlur)
$blurSetText = @($blurLines | Where-Object { $_ -match 'SetText doc=' })
"blur_set_text_count=$($blurSetText.Count)"
$blurSetText
Remove-Item -LiteralPath $snapshot -ErrorAction SilentlyContinue
Send-Vk -Vk 0x7B -GapMs 300
$snapshotDeadline = (Get-Date).AddSeconds(5)
while (-not (Test-Path -LiteralPath $snapshot) -and (Get-Date) -lt $snapshotDeadline) {
    Start-Sleep -Milliseconds 100
}
if (Test-Path -LiteralPath $snapshot) {
    Copy-Item -LiteralPath $snapshot -Destination (Join-Path $outPath "ime-blur-committed-dc.png") -Force
}
$process.WaitForExit()

$env:NIB_IME_PROFILE = $null
$env:NIB_IME_LOG = $null
$env:NIB_SPIKE_SNAPSHOT = $null
$env:NIB_SNAPSHOT_MS = $null

if (-not (Test-Path -LiteralPath $logPath)) {
    throw "IME log was not written"
}
Get-Content -LiteralPath $logPath -Tail 40
