param(
    [string]$Baseline = "docs\metrics\v0.2-bench-baseline.json",
    [string]$Samples = "docs\metrics\v0.2-bench-samples.json",
    [double]$Threshold = 0.10,
    [ValidateRange(1, 9)]
    [int]$Runs = 3,
    [int]$Affinity = 1,
    [ValidateSet("minimum", "median")]
    [string]$Aggregate = "median",
    [int]$CooldownSeconds = 30,
    [switch]$WriteBaseline
)

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

$cargoHome = if (-not [string]::IsNullOrWhiteSpace($env:CARGO_HOME)) {
    $env:CARGO_HOME
} else {
    Join-Path $env:USERPROFILE ".cargo"
}
$cargo = Join-Path $cargoHome "bin\cargo.exe"
if (-not (Test-Path -LiteralPath $cargo)) {
    $cmd = Get-Command cargo -ErrorAction Stop
    $cargo = $cmd.Source
}

$benches = @(
    @("-p", "nib-core", "--bench", "buffer"),
    @("-p", "nib-core", "--bench", "search")
)

function Get-ActiveBenchNames {
    $names = [System.Collections.Generic.HashSet[string]]::new([System.StringComparer]::Ordinal)
    foreach ($target in $benches) {
        $listArgs = @("bench") + $target + @("--", "--list")
        $lines = & $cargo @listArgs
        if ($LASTEXITCODE -ne 0) {
            throw "criterion bench --list failed ($LASTEXITCODE): $($target -join ' ')"
        }
        foreach ($line in $lines) {
            if ($line -match '^(?<name>.+?):\s+benchmark\s*$') {
                $null = $names.Add($Matches["name"].Trim())
            }
        }
    }
    if ($names.Count -eq 0) {
        throw "no active criterion benchmarks discovered"
    }
    return $names
}

function Get-CriterionMeasurements {
    param(
        [System.Collections.Generic.HashSet[string]]$ActiveNames
    )
    $criterionRoot = [System.IO.Path]::GetFullPath((Join-Path $root "target\criterion"))
    $criterionPrefix = $criterionRoot.TrimEnd('\', '/') + [System.IO.Path]::DirectorySeparatorChar
    if (-not (Test-Path -LiteralPath $criterionRoot)) {
        throw "missing criterion output directory: $criterionRoot"
    }
    $values = [ordered]@{}
    foreach ($file in (Get-ChildItem -LiteralPath $criterionRoot -Filter "estimates.json" -Recurse | Sort-Object FullName)) {
        if ($file.Directory.Name -ne "new") {
            continue
        }
        $benchDir = $file.Directory.Parent.FullName
        if (-not $benchDir.StartsWith($criterionPrefix, [System.StringComparison]::OrdinalIgnoreCase)) {
            continue
        }
        $relName = $benchDir.Substring($criterionRoot.Length).TrimStart('\', '/').Replace('\', '/')
        if (-not $ActiveNames.Contains($relName)) {
            continue
        }
        $data = Get-Content -LiteralPath $file.FullName -Raw | ConvertFrom-Json
        $values[$relName] = [double]$data.median.point_estimate
    }
    foreach ($expected in $ActiveNames) {
        if (-not $values.Contains($expected)) {
            throw "missing criterion measurement for active benchmark: $expected"
        }
    }
    return $values
}

function Get-Median {
    param([double[]]$Values)
    $sorted = @($Values | Sort-Object)
    $middle = [int][Math]::Floor($sorted.Count / 2)
    if (($sorted.Count % 2) -eq 1) {
        return $sorted[$middle]
    }
    return ($sorted[$middle - 1] + $sorted[$middle]) / 2.0
}

function Get-Aggregate {
    param([double[]]$Values)
    if ($Aggregate -eq "minimum") {
        return ($Values | Measure-Object -Minimum).Minimum
    }
    return Get-Median $Values
}

$activeBenchNames = Get-ActiveBenchNames

$runSamples = @()
for ($run = 1; $run -le $Runs; $run++) {
    if ($run -gt 1 -and $CooldownSeconds -gt 0) {
        Write-Output "cooldown $CooldownSeconds s before run $run/$Runs"
        Start-Sleep -Seconds $CooldownSeconds
    }
    Write-Output "benchmark run $run/$Runs"
    foreach ($target in $benches) {
        $arguments = @("bench") + $target + @(
            "--",
            "--noplot",
            "--sample-size",
            "60",
            "--measurement-time",
            "6"
        )
        $startInfo = [System.Diagnostics.ProcessStartInfo]::new()
        $startInfo.FileName = $cargo
        $startInfo.Arguments = ($arguments | ForEach-Object {
            if ($_ -match "\s") { '"' + ($_ -replace '"', '\"') + '"' } else { $_ }
        }) -join " "
        $startInfo.UseShellExecute = $false
        $startInfo.CreateNoWindow = $false
        $process = [System.Diagnostics.Process]::Start($startInfo)
        try {
            if ($null -eq $process) {
                throw "failed to start cargo process: $($target -join ' ')"
            }
            try {
                $process.PriorityClass = "High"
                if ($Affinity -gt 0) {
                    $process.ProcessorAffinity = [IntPtr]$Affinity
                }
            } catch {
                Write-Warning "could not set benchmark priority/affinity: $($_.Exception.Message)"
            }
            $process.WaitForExit()
            if ($process.ExitCode -ne 0) {
                throw "criterion bench failed ($($process.ExitCode)): $($target -join ' ')"
            }
        } finally {
            if ($null -ne $process) {
                $process.Dispose()
            }
        }
    }
    $runSamples += [pscustomobject]@{
        run = $run
        measurements = Get-CriterionMeasurements -ActiveNames $activeBenchNames
    }
}

$names = @($runSamples[0].measurements.Keys)
$measurements = [ordered]@{}
foreach ($name in $names) {
    $values = @($runSamples | ForEach-Object { [double]$_.measurements[$name] })
    $measurements[$name] = Get-Aggregate $values
}

$sampleReport = [pscustomobject]@{
    generated_at = (Get-Date).ToString("o")
    runs = $Runs
    sample_size = 60
    measurement_time_seconds = 6
    affinity_mask = $Affinity
    aggregate = $Aggregate
    cooldown_seconds = $CooldownSeconds
    measurements = $runSamples
    aggregate_ns = $measurements
}
$samplesPath = Join-Path $root $Samples
$samplesDirectory = Split-Path -Parent $samplesPath
if ($samplesDirectory) {
    New-Item -ItemType Directory -Force -Path $samplesDirectory | Out-Null
}
$sampleReport | ConvertTo-Json -Depth 8 | Set-Content -LiteralPath $samplesPath -Encoding utf8

$baselinePath = Join-Path $root $Baseline
if ($WriteBaseline -or -not (Test-Path -LiteralPath $baselinePath)) {
    $baselineReport = [pscustomobject]@{
        generated_at = (Get-Date).ToString("o")
        runs = $Runs
        sample_size = 60
        measurement_time_seconds = 6
        affinity_mask = $Affinity
        aggregate = $Aggregate
        cooldown_seconds = $CooldownSeconds
        measurements = $measurements
    }
    $baselineReport | ConvertTo-Json -Depth 5 | Set-Content -LiteralPath $baselinePath -Encoding utf8
    Write-Output "baseline created: $baselinePath"
    $measurements | ConvertTo-Json
    exit 0
}

$previous = Get-Content -LiteralPath $baselinePath -Raw | ConvertFrom-Json
if ($null -ne $previous.PSObject.Properties["measurements"]) {
    $previous = $previous.measurements
}
$failures = @()
$rows = @()
foreach ($name in $measurements.Keys) {
    $oldProperty = $previous.PSObject.Properties[$name]
    if ($null -eq $oldProperty) {
        continue
    }
    $old = [double]$oldProperty.Value
    $new = [double]$measurements[$name]
    $change = if ($old -eq 0) { 0.0 } else { ($new - $old) / $old }
    $rows += [pscustomobject]@{
        name = $name
        baseline_ns = [Math]::Round($old, 2)
        current_ns = [Math]::Round($new, 2)
        change = [Math]::Round($change * 100.0, 2)
    }
    if ($change -gt $Threshold) {
        $failures += "$name regressed $([Math]::Round($change * 100.0, 2))%"
    }
}
$rows | Sort-Object name | Format-Table -AutoSize
if ($failures.Count -gt 0) {
    throw ($failures -join "; ")
}
Write-Output "bench gate passed (threshold $([Math]::Round($Threshold * 100.0, 0))%)"
