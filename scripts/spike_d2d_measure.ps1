param(
    [string]$Exe = "spikes\nib-spike-win32-d2d\target\release\nib-spike-win32-d2d.exe",
    [int]$ColdRuns = 10,
    [int]$ImeColdRuns = 10,
    [int]$IdleSeconds = 8,
    [int]$ScrollSeconds = 10,
    [string[]]$ExtraArgs = @(),
    [switch]$SkipIme,
    [string]$OutFile = "measure.json"
)

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

$exePath = [System.IO.Path]::GetFullPath((Join-Path $root $Exe))
if (-not (Test-Path -LiteralPath $exePath)) {
    throw "Missing $exePath. Build the Direct2D spike in release mode first."
}

$probeDir = Join-Path $root "target\spike-win32-d2d"
New-Item -ItemType Directory -Force -Path $probeDir | Out-Null

Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class NibD2DMetrics {
    [DllImport("user32.dll")] public static extern bool SetProcessDpiAwarenessContext(IntPtr value);
    [DllImport("user32.dll")] public static extern uint GetDpiForSystem();
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr hwnd, out uint pid);
    [DllImport("user32.dll")] public static extern void keybd_event(byte vk, byte scan, uint flags, UIntPtr extra);
    [DllImport("user32.dll")] public static extern uint MapVirtualKeyW(uint code, uint map);
}
'@
[NibD2DMetrics]::SetProcessDpiAwarenessContext([System.IntPtr](-4)) | Out-Null

Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class NibUnicodeInput {
    [StructLayout(LayoutKind.Sequential)]
    public struct KEYBDINPUT {
        public ushort wVk;
        public ushort wScan;
        public uint dwFlags;
        public uint time;
        public IntPtr dwExtraInfo;
    }
    [StructLayout(LayoutKind.Explicit, Size = 40)]
    public struct INPUT {
        [FieldOffset(0)] public uint type;
        [FieldOffset(8)] public KEYBDINPUT ki;
    }
    [DllImport("user32.dll", SetLastError = true)]
    public static extern uint SendInput(uint n, INPUT[] inputs, int size);
    public static uint Send(char c) {
        var inputs = new INPUT[2];
        inputs[0].type = 1;
        inputs[0].ki.wScan = (ushort)c;
        inputs[0].ki.dwFlags = 4;
        inputs[1].type = 1;
        inputs[1].ki.wScan = (ushort)c;
        inputs[1].ki.dwFlags = 4 | 2;
        return SendInput(2, inputs, Marshal.SizeOf(typeof(INPUT)));
    }
}
'@

function Invoke-Probe {
    param(
        [string]$Name,
        [string[]]$Arguments,
        [int]$WaitSeconds = 0
    )
    $summary = Join-Path $probeDir "$Name-$([DateTimeOffset]::Now.ToUnixTimeMilliseconds()).json"
    $env:NIB_PROBE_SUMMARY = $summary
    $allArgs = @($Arguments) + $ExtraArgs
    $process = Start-Process -FilePath $exePath -ArgumentList $allArgs -PassThru -WindowStyle Normal
    $started = [DateTimeOffset]$process.StartTime
    if ($WaitSeconds -gt 0) {
        Start-Sleep -Seconds $WaitSeconds
    }
    $process.WaitForExit()
    $env:NIB_PROBE_SUMMARY = $null
    if (-not (Test-Path -LiteralPath $summary)) {
        throw "Probe $Name did not write $summary (exit $($process.ExitCode))."
    }
    $data = Get-Content -LiteralPath $summary -Raw | ConvertFrom-Json
    if ($null -ne $data.first_frame_unix_ms) {
        $firstFrame = [DateTimeOffset]::FromUnixTimeMilliseconds([long]$data.first_frame_unix_ms)
        $data | Add-Member -NotePropertyName cold_start_ms -NotePropertyValue ([int]($firstFrame - $started).TotalMilliseconds)
    }
    return $data
}

function Percentile {
    param([double[]]$Values, [double]$Q)
    if ($Values.Count -eq 0) { return 0 }
    $index = [Math]::Min($Values.Count - 1, [Math]::Round(($Values.Count - 1) * $Q))
    return $Values[$index]
}

$cold = @()
for ($i = 0; $i -lt $ColdRuns; $i++) {
    $result = Invoke-Probe -Name "cold-$i" -Arguments @("--probe=shell", "--seconds=3")
    if ($null -ne $result -and $null -ne $result.cold_start_ms) {
        $cold += [double]$result.cold_start_ms
    }
}

$imeCold = @()
if (-not $SkipIme) {
    $env:NIB_IME_PROFILE = "ms-pinyin"
    for ($i = 0; $i -lt $ImeColdRuns; $i++) {
        $result = Invoke-Probe -Name "ime-cold-$i" -Arguments @("--probe=ime", "--seconds=3")
        if ($null -ne $result -and $null -ne $result.cold_start_ms) {
            $imeCold += [double]$result.cold_start_ms
        }
    }
    $env:NIB_IME_PROFILE = $null
}

$rss = @()
for ($i = 0; $i -lt 3; $i++) {
    $process = Start-Process -FilePath $exePath -ArgumentList (@("--probe=shell", "--seconds=30") + $ExtraArgs) -PassThru
    Start-Sleep -Seconds $IdleSeconds
    $process.Refresh()
    $rss += [pscustomobject]@{
        working_set_mb = [Math]::Round($process.WorkingSet64 / 1MB, 1)
        private_mb = [Math]::Round($process.PrivateMemorySize64 / 1MB, 1)
    }
    $process.Kill()
    $process.WaitForExit()
}

$imeRss = @()
if (-not $SkipIme) {
    $env:NIB_IME_PROFILE = "ms-pinyin"
    for ($i = 0; $i -lt 3; $i++) {
        $process = Start-Process -FilePath $exePath -ArgumentList (@("--probe=ime", "--seconds=30") + $ExtraArgs) -PassThru
        Start-Sleep -Seconds $IdleSeconds
        $process.Refresh()
        $imeRss += [pscustomobject]@{
            working_set_mb = [Math]::Round($process.WorkingSet64 / 1MB, 1)
            private_mb = [Math]::Round($process.PrivateMemorySize64 / 1MB, 1)
        }
        $process.Kill()
        $process.WaitForExit()
    }
    $env:NIB_IME_PROFILE = $null
}

$scroll = Invoke-Probe -Name "scroll" -Arguments @("--probe=virtual", "--seconds=$ScrollSeconds", "--auto-scroll")
$virtualIdle = Invoke-Probe -Name "virtual-idle" -Arguments @("--probe=virtual", "--seconds=2")

$keySummaryPath = Join-Path $probeDir "keys-$([DateTimeOffset]::Now.ToUnixTimeMilliseconds()).json"
$env:NIB_PROBE_SUMMARY = $keySummaryPath
$keyProcess = Start-Process -FilePath $exePath -ArgumentList (@("--probe=shell", "--seconds=16") + $ExtraArgs) -PassThru
Start-Sleep -Milliseconds 1300
$keyProcess.Refresh()
$foreground = [NibD2DMetrics]::GetForegroundWindow()
$foregroundPid = 0
[NibD2DMetrics]::GetWindowThreadProcessId($foreground, [ref]$foregroundPid) | Out-Null
$keyError = $null
$keyText = "abcdefghijklmnopqrstuvwxyz0123456789 ,./;'-="
$keySent = 0
$keySendOk = 0
if ($foregroundPid -ne $keyProcess.Id) {
    $keyError = "foreground pid $foregroundPid != app pid $($keyProcess.Id); keys not injected"
    $keyProcess.Kill()
} else {
    foreach ($character in $keyText.ToCharArray()) {
        if ([NibUnicodeInput]::Send($character) -eq 2) {
            $keySendOk++
        }
        Start-Sleep -Milliseconds 65
        $keySent++
    }
}
$keyProcess.WaitForExit()
$env:NIB_PROBE_SUMMARY = $null
$keys = $null
if (Test-Path -LiteralPath $keySummaryPath) {
    $keys = Get-Content -LiteralPath $keySummaryPath -Raw | ConvertFrom-Json
} elseif (-not $keyError) {
    $keyError = "key probe did not write $keySummaryPath"
}

$coldSorted = @($cold | Sort-Object)
$imeColdSorted = @($imeCold | Sort-Object)
$scaleFactor = [Math]::Round([NibD2DMetrics]::GetDpiForSystem() / 96.0, 2)
$exeInfo = Get-Item -LiteralPath $exePath

$report = [pscustomobject]@{
    generated_at = (Get-Date).ToString("o")
    extra_args = $ExtraArgs
    executable = [pscustomobject]@{
        path = $exeInfo.FullName
        bytes = $exeInfo.Length
        mib = [Math]::Round($exeInfo.Length / 1MB, 3)
    }
    scale_factor = $scaleFactor
    cold_start = [pscustomobject]@{
        runs = $cold
        p50_ms = Percentile $coldSorted 0.50
        p95_ms = Percentile $coldSorted 0.95
    }
    ime_cold_start = [pscustomobject]@{
        runs = $imeCold
        p50_ms = Percentile $imeColdSorted 0.50
        p95_ms = Percentile $imeColdSorted 0.95
    }
    idle_rss = $rss
    ime_idle_rss = $imeRss
    scroll = $scroll
    virtual_idle = $virtualIdle
    keys = $keys
    key_sent = $keySent
    key_send_ok = $keySendOk
    key_test_error = $keyError
}

$json = $report | ConvertTo-Json -Depth 8
$json | Set-Content -LiteralPath (Join-Path $probeDir $OutFile) -Encoding utf8
Write-Output $json
