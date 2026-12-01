param(
    [string]$Exe = "target\release\nib-app.exe",
    [int]$ColdRuns = 10,
    [int]$IdleSeconds = 8,
    [int]$ScrollSeconds = 10
)

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

if (-not (Test-Path $Exe)) {
    throw "Missing $Exe. Run: cargo build -p nib-app --release"
}

$probeDir = Join-Path $root "target\m0"
New-Item -ItemType Directory -Force -Path $probeDir | Out-Null

Add-Type @'
using System.Runtime.InteropServices;
public static class NibDisplayMetrics {
    [DllImport("user32.dll")] public static extern bool SetProcessDpiAwarenessContext(System.IntPtr value);
    [DllImport("user32.dll")] public static extern uint GetDpiForSystem();
    [DllImport("user32.dll")] public static extern int GetSystemMetrics(int index);
}
'@
[NibDisplayMetrics]::SetProcessDpiAwarenessContext([System.IntPtr](-4)) | Out-Null

function Invoke-Probe {
    param(
        [string]$Name,
        [string[]]$Arguments,
        [int]$WaitSeconds = 2
    )
    $summary = Join-Path $probeDir "$Name.json"
    Remove-Item -LiteralPath $summary -ErrorAction SilentlyContinue
    $env:NIB_PROBE_SUMMARY = $summary
    $process = Start-Process -FilePath $Exe -ArgumentList $Arguments -PassThru -WindowStyle Normal
    $started = [DateTimeOffset]$process.StartTime
    if ($WaitSeconds -gt 0) {
        Start-Sleep -Seconds $WaitSeconds
    }
    if (-not $process.HasExited) {
        $process.WaitForExit()
    }
    if (-not (Test-Path $summary)) {
        return $null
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
    $result = Invoke-Probe -Name "cold-$i" -Arguments @("--probe=shell", "--seconds=1") -WaitSeconds 0
    if ($null -ne $result) {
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

$scroll = Invoke-Probe -Name "scroll" -Arguments @("--probe=virtual", "--seconds=$ScrollSeconds", "--auto-scroll") -WaitSeconds 0
$mode = Invoke-Probe -Name "virtual-idle" -Arguments @("--probe=virtual", "--seconds=2") -WaitSeconds 0

$coldSorted = $cold | Sort-Object
function Percentile {
    param([double[]]$Values, [double]$Q)
    if ($Values.Count -eq 0) { return 0 }
    $index = [Math]::Min($Values.Count - 1, [Math]::Round(($Values.Count - 1) * $Q))
    return $Values[$index]
}

$scaleFactor = [Math]::Round([NibDisplayMetrics]::GetDpiForSystem() / 96.0, 2)
$screenWidth = [NibDisplayMetrics]::GetSystemMetrics(0)
$screenHeight = [NibDisplayMetrics]::GetSystemMetrics(1)

$report = [pscustomobject]@{
    generated_at = (Get-Date).ToString("o")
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
    virtual_idle = $mode
}

$json = $report | ConvertTo-Json -Depth 6
$json | Set-Content -LiteralPath (Join-Path $probeDir "measure.json") -Encoding utf8
Write-Output $json

