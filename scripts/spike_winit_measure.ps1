param(
    [string]$Exe = "target\spike-winit\release\nib-spike-winit.exe",
    [int]$ColdRuns = 10,
    [int]$IdleSeconds = 8,
    [int]$ScrollSeconds = 10
)

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

if (-not (Test-Path $Exe)) {
    throw "Missing $Exe. Build the winit spike in release mode first."
}

$probeDir = Join-Path $root "target\spike-winit"
New-Item -ItemType Directory -Force -Path $probeDir | Out-Null

Add-Type @'
using System.Runtime.InteropServices;
public static class NibSpikeDisplayMetrics {
    [DllImport("user32.dll")] public static extern bool SetProcessDpiAwarenessContext(System.IntPtr value);
    [DllImport("user32.dll")] public static extern uint GetDpiForSystem();
    [DllImport("user32.dll")] public static extern int GetSystemMetrics(int index);
}
'@
[NibSpikeDisplayMetrics]::SetProcessDpiAwarenessContext([System.IntPtr](-4)) | Out-Null

function Invoke-Probe {
    param(
        [string]$Name,
        [string[]]$Arguments,
        [int]$WaitSeconds = 0
    )
    $summary = Join-Path $probeDir "$Name-$([DateTimeOffset]::Now.ToUnixTimeMilliseconds()).json"
    $env:NIB_PROBE_SUMMARY = $summary
    $process = Start-Process -FilePath $Exe -ArgumentList $Arguments -PassThru -WindowStyle Normal
    $started = [DateTimeOffset]$process.StartTime
    if ($WaitSeconds -gt 0) {
        Start-Sleep -Seconds $WaitSeconds
    }
    $process.WaitForExit()
    $env:NIB_PROBE_SUMMARY = $null
    if (-not (Test-Path $summary)) {
        throw "Probe $Name did not write $summary (exit $($process.ExitCode))."
    }
    $data = Get-Content -LiteralPath $summary -Raw | ConvertFrom-Json
    if ($null -ne $data.first_frame_unix_ms) {
        $firstFrame = [DateTimeOffset]::FromUnixTimeMilliseconds([long]$data.first_frame_unix_ms)
        $data | Add-Member -NotePropertyName cold_start_ms -NotePropertyValue ([int]($firstFrame - $started).TotalMilliseconds)
    }
    return $data
}

$cold = @()
for ($i = 0; $i -lt $ColdRuns; $i++) {
    $result = Invoke-Probe -Name "cold-$i" -Arguments @("--probe=shell", "--seconds=4")
    if ($null -ne $result -and $null -ne $result.cold_start_ms) {
        $cold += [double]$result.cold_start_ms
    }
}

$rss = @()
for ($i = 0; $i -lt 3; $i++) {
    $process = Start-Process -FilePath $Exe -ArgumentList @("--probe=shell", "--seconds=20") -PassThru
    Start-Sleep -Seconds $IdleSeconds
    $process.Refresh()
    $rss += [pscustomobject]@{
        WorkingSetMB = [Math]::Round($process.WorkingSet64 / 1MB, 1)
        PrivateMB = [Math]::Round($process.PrivateMemorySize64 / 1MB, 1)
    }
    $process.Kill()
    $process.WaitForExit()
}

$scroll = Invoke-Probe -Name "scroll" -Arguments @("--probe=virtual", "--seconds=$ScrollSeconds", "--auto-scroll")
$virtualIdle = Invoke-Probe -Name "virtual-idle" -Arguments @("--probe=virtual", "--seconds=2")

$coldSorted = @($cold | Sort-Object)
function Percentile {
    param([double[]]$Values, [double]$Q)
    if ($Values.Count -eq 0) { return 0 }
    $index = [Math]::Min($Values.Count - 1, [Math]::Round(($Values.Count - 1) * $Q))
    return $Values[$index]
}

$scaleFactor = [Math]::Round([NibSpikeDisplayMetrics]::GetDpiForSystem() / 96.0, 2)
$screenWidth = [NibSpikeDisplayMetrics]::GetSystemMetrics(0)
$screenHeight = [NibSpikeDisplayMetrics]::GetSystemMetrics(1)
$exeInfo = Get-Item -LiteralPath $Exe

$report = [pscustomobject]@{
    generated_at = (Get-Date).ToString("o")
    executable = [pscustomobject]@{
        path = $exeInfo.FullName
        bytes = $exeInfo.Length
        mib = [Math]::Round($exeInfo.Length / 1MB, 2)
    }
    scale_factor = $scaleFactor
    screen = [pscustomobject]@{
        width = $screenWidth
        height = $screenHeight
        logical_width = [Math]::Round($screenWidth / $scaleFactor)
        logical_height = [Math]::Round($screenHeight / $scaleFactor)
    }
    cold_start = [pscustomobject]@{
        runs = $cold
        p50_ms = Percentile $coldSorted 0.50
        p95_ms = Percentile $coldSorted 0.95
    }
    idle_rss = $rss
    scroll = $scroll
    virtual_idle = $virtualIdle
}

$json = $report | ConvertTo-Json -Depth 6
$json | Set-Content -LiteralPath (Join-Path $probeDir "measure.json") -Encoding utf8
Write-Output $json
