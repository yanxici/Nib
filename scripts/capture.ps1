param(
    [ValidateSet("light", "dark")]
    [string]$Theme = "light",
    [ValidateSet("code", "welcome", "multitab", "palette", "settings", "tree")]
    [string]$Scene = "code",
    [ValidateSet("1.0", "1.25", "1.5", "native")]
    [string]$Scale = "native",
    [string]$Out = "",
    [string]$Exe = "target\release\nib-app.exe"
)

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

if (-not (Test-Path $Exe)) {
    throw "Missing $Exe. Run: cargo build -p nib-app --release"
}

if ($Scale -eq "native") {
    Remove-Item Env:SLINT_SCALE_FACTOR -ErrorAction SilentlyContinue
    Remove-Item Env:NIB_SPIKE_SCALE -ErrorAction SilentlyContinue
} else {
    $env:SLINT_SCALE_FACTOR = $Scale
    $env:NIB_SPIKE_SCALE = $Scale
}

$suffix = switch ($Scale) {
    "1.0" { "100" }
    "1.25" { "125" }
    "1.5" { "150" }
    default { "native" }
}

if ([string]::IsNullOrWhiteSpace($Out)) {
    $Out = if ($Scene -eq "code") {
        "docs/ui/nib-$Theme-$suffix.png"
    } else {
        "docs/ui/nib-$Theme-$Scene-$suffix.png"
    }
}

$process = Start-Process -FilePath $Exe `
    -ArgumentList @("--probe=capture", "--theme=$Theme", "--scene=$Scene", "--out=$Out") `
    -PassThru -Wait
if ($process.ExitCode -ne 0) {
    throw "capture failed with exit code $($process.ExitCode)"
}

Write-Output "saved $Out (scale=$Scale)"

