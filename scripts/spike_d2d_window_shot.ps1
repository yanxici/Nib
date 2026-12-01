param(
    [string]$Exe = "spikes\nib-spike-win32-d2d\target\release\nib-spike-win32-d2d.exe",
    [string]$Out = "docs\spikes\win32-d2d\nib-window-dc.png"
)

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

$exePath = [System.IO.Path]::GetFullPath((Join-Path $root $Exe))
$outPath = [System.IO.Path]::GetFullPath((Join-Path $root $Out))
New-Item -ItemType Directory -Force -Path (Split-Path -Parent $outPath) | Out-Null

Add-Type -AssemblyName System.Drawing
Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class NibWindowShot {
    [StructLayout(LayoutKind.Sequential)]
    public struct RECT { public int Left, Top, Right, Bottom; }
    [DllImport("user32.dll")] public static extern bool SetProcessDpiAwarenessContext(IntPtr value);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr hwnd, out RECT rect);
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr hwnd);
}
'@

[NibWindowShot]::SetProcessDpiAwarenessContext([IntPtr](-4)) | Out-Null
$process = Start-Process -FilePath $exePath -ArgumentList @("--probe=shell", "--seconds=20") -PassThru
Start-Sleep -Seconds 2
$process.Refresh()
[NibWindowShot]::SetForegroundWindow($process.MainWindowHandle) | Out-Null
Start-Sleep -Milliseconds 800

$rect = New-Object NibWindowShot+RECT
[NibWindowShot]::GetWindowRect($process.MainWindowHandle, [ref]$rect) | Out-Null
$width = $rect.Right - $rect.Left
$height = $rect.Bottom - $rect.Top
$bitmap = New-Object System.Drawing.Bitmap($width, $height)
$graphics = [System.Drawing.Graphics]::FromImage($bitmap)
$graphics.CopyFromScreen($rect.Left, $rect.Top, 0, 0, $bitmap.Size)
$bitmap.Save($outPath, [System.Drawing.Imaging.ImageFormat]::Png)
$graphics.Dispose()
$bitmap.Dispose()

$process.Kill()
$process.WaitForExit()
Write-Output "saved $outPath ($width x $height)"
