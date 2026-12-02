param(
    [switch]$SkipBuild,
    [switch]$SkipPortableSmoke
)

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

$cargo = Join-Path $env:USERPROFILE ".cargo\bin\cargo.exe"
if (-not (Test-Path -LiteralPath $cargo)) {
    $cargo = "cargo"
}
if (-not $SkipBuild) {
    & $cargo build -p nib-app --release
    if ($LASTEXITCODE -ne 0) {
        throw "release build failed"
    }
}

$exe = Join-Path $root "target\release\nib-app.exe"
if (-not (Test-Path -LiteralPath $exe)) {
    throw "missing $exe"
}

$version = "0.1.5"
$dist = Join-Path $root "dist"
$portableDir = Join-Path $dist "Nib-$version-portable"
$portableZip = Join-Path $dist "Nib-$version-portable.zip"
if (Test-Path -LiteralPath $portableDir) {
    Remove-Item -LiteralPath $portableDir -Recurse -Force
}
if (Test-Path -LiteralPath $portableZip) {
    Remove-Item -LiteralPath $portableZip -Force
}
New-Item -ItemType Directory -Force -Path $portableDir | Out-Null
New-Item -ItemType Directory -Force -Path (Join-Path $portableDir "NibData") | Out-Null
Copy-Item -LiteralPath $exe -Destination (Join-Path $portableDir "Nib.exe") -Force
Copy-Item -LiteralPath (Join-Path $root "README.md") -Destination $portableDir -Force
Copy-Item -LiteralPath (Join-Path $root "LICENSE-MIT") -Destination $portableDir -Force
Copy-Item -LiteralPath (Join-Path $root "LICENSE-APACHE") -Destination $portableDir -Force
Set-Content -LiteralPath (Join-Path $portableDir "portable.ini") -Value "[Nib]`nportable = true`n" -Encoding ascii
Set-Content -LiteralPath (Join-Path $portableDir "NibData\README.txt") `
    -Value "Nib portable data. settings.toml and session.toml are created here.`r`n" -Encoding ascii

function Invoke-Sign {
    param([string]$Path)
    if ([string]::IsNullOrWhiteSpace($env:NIB_SIGNTOOL)) {
        return
    }
    $signArgs = @("sign", "/fd", "SHA256")
    $timestamp = if ([string]::IsNullOrWhiteSpace($env:NIB_TIMESTAMP_URL)) {
        "http://timestamp.digicert.com"
    } else {
        $env:NIB_TIMESTAMP_URL
    }
    $signArgs += @("/td", "SHA256", "/tr", $timestamp)
    if (-not [string]::IsNullOrWhiteSpace($env:NIB_CERT_SHA1)) {
        $signArgs += @("/sha1", $env:NIB_CERT_SHA1)
    } elseif (-not [string]::IsNullOrWhiteSpace($env:NIB_PFX_PATH)) {
        $signArgs += @("/f", $env:NIB_PFX_PATH)
        if (-not [string]::IsNullOrWhiteSpace($env:NIB_PFX_PASSWORD)) {
            $signArgs += @("/p", $env:NIB_PFX_PASSWORD)
        }
    } else {
        return
    }
    $signArgs += $Path
    & $env:NIB_SIGNTOOL @signArgs
    if ($LASTEXITCODE -ne 0) {
        throw "signing failed for $Path"
    }
}

Invoke-Sign $exe
Copy-Item -LiteralPath $exe -Destination (Join-Path $portableDir "Nib.exe") -Force
Compress-Archive -Path $portableDir -DestinationPath $portableZip -CompressionLevel Optimal

$isccCandidates = @(
    (Join-Path $env:LOCALAPPDATA "Programs\Inno Setup 6\ISCC.exe"),
    (Join-Path ${env:ProgramFiles(x86)} "Inno Setup 6\ISCC.exe"),
    (Join-Path $env:ProgramFiles "Inno Setup 6\ISCC.exe")
)
$iscc = $isccCandidates | Where-Object { Test-Path -LiteralPath $_ } | Select-Object -First 1
if ($null -eq $iscc) {
    $command = Get-Command ISCC.exe -ErrorAction SilentlyContinue
    if ($null -ne $command) {
        $iscc = $command.Source
    }
}
$setup = Join-Path $dist "Nib-Setup-$version.exe"
if ($null -ne $iscc) {
    & $iscc (Join-Path $root "packaging\nib.iss")
    if ($LASTEXITCODE -ne 0) {
        throw "Inno Setup failed"
    }
    Invoke-Sign $setup
} else {
    Write-Warning "ISCC.exe not found; installer was not generated"
}

$portableSmoke = $null
if (-not $SkipPortableSmoke) {
    $smoke = Join-Path $root "target\m4-portable-smoke.json"
    $portableExe = Join-Path $portableDir "Nib.exe"
    powershell -NoProfile -ExecutionPolicy Bypass -File (Join-Path $root "scripts\smoke_m4.ps1") `
        -Exe $portableExe -Portable -KeepWork | Set-Content -LiteralPath $smoke -Encoding utf8
    $portableSmoke = Get-Content -LiteralPath $smoke -Raw | ConvertFrom-Json
}

function Get-FileReport {
    param([string]$Path)
    if (-not (Test-Path -LiteralPath $Path)) {
        return $null
    }
    $item = Get-Item -LiteralPath $Path
    $signature = Get-AuthenticodeSignature -LiteralPath $Path
    [pscustomobject]@{
        path = $item.FullName
        bytes = $item.Length
        sha256 = (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash
        signature = $signature.Status.ToString()
    }
}

$sha256Path = Join-Path $dist "SHA256SUMS.txt"
$sumLines = @()
foreach ($artifact in @($setup, $portableZip)) {
    if (Test-Path -LiteralPath $artifact) {
        $hash = (Get-FileHash -LiteralPath $artifact -Algorithm SHA256).Hash.ToLowerInvariant()
        $name = [System.IO.Path]::GetFileName($artifact)
        $sumLines += "$hash  $name"
    }
}
Set-Content -LiteralPath $sha256Path -Value ($sumLines -join "`n") -Encoding ascii

$report = [pscustomobject]@{
    generated_at = (Get-Date).ToString("o")
    version = $version
    exe = Get-FileReport $exe
    portable_zip = Get-FileReport $portableZip
    installer = Get-FileReport $setup
    sha256sums = Get-FileReport $sha256Path
    inno_setup = $iscc
    signing_interface = [pscustomobject]@{
        sign_tool_env = "NIB_SIGNTOOL"
        certificate_sha1_env = "NIB_CERT_SHA1"
        pfx_path_env = "NIB_PFX_PATH"
        timestamp_url_env = "NIB_TIMESTAMP_URL"
        signed = -not [string]::IsNullOrWhiteSpace($env:NIB_CERT_SHA1) -or
            -not [string]::IsNullOrWhiteSpace($env:NIB_PFX_PATH)
    }
    portable_smoke = $portableSmoke
}
$reportPath = Join-Path $root "docs\metrics\m4-package.json"
$report | ConvertTo-Json -Depth 8 | Set-Content -LiteralPath $reportPath -Encoding utf8
$report | ConvertTo-Json -Depth 8
