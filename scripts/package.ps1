param(
    [switch]$SkipBuild,
    [ValidateSet("dist", "release")]
    [string]$Profile = "dist"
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
    $cargo = "cargo"
}

$cargoTomlPath = Join-Path $root "Cargo.toml"
if (-not (Test-Path -LiteralPath $cargoTomlPath)) {
    throw "missing $cargoTomlPath"
}
$cargoToml = Get-Content -LiteralPath $cargoTomlPath -Raw
$workspacePackageMatch = [regex]::Match(
    $cargoToml,
    '(?ms)^[ \t]*\[workspace\.package\][ \t]*\r?\n(?<body>.*?)(?=^[ \t]*\[|\z)'
)
if (-not $workspacePackageMatch.Success) {
    throw "could not find [workspace.package] in $cargoTomlPath"
}
$versionMatch = [regex]::Match(
    $workspacePackageMatch.Groups["body"].Value,
    '(?m)^[ \t]*version[ \t]*=[ \t]*"(?<version>[^"]+)"'
)
if (-not $versionMatch.Success) {
    throw "could not parse [workspace.package].version from $cargoTomlPath"
}
$version = $versionMatch.Groups["version"].Value.Trim()
if ([string]::IsNullOrWhiteSpace($version)) {
    throw "parsed empty [workspace.package].version from $cargoTomlPath"
}

if (-not $SkipBuild) {
    if ($Profile -eq "release") {
        $buildArgs = @("build", "-p", "nib-desktop", "--release")
    } else {
        $buildArgs = @("build", "-p", "nib-desktop", "--profile", "dist")
    }
    & $cargo @buildArgs
    if ($LASTEXITCODE -ne 0) {
        throw "$Profile build failed"
    }
}

$exe = Join-Path $root "target\$Profile\Nib.exe"
if (-not (Test-Path -LiteralPath $exe -PathType Leaf)) {
    throw "missing $exe"
}
$exeItem = Get-Item -LiteralPath $exe
if ($exeItem.Length -le 0) {
    throw "empty executable: $exe"
}
$fileVersion = $exeItem.VersionInfo.FileVersion
Write-Host "Executable: $exe"
Write-Host "Size: $($exeItem.Length) bytes"
Write-Host "VersionInfo.FileVersion: $fileVersion"
if ([string]::IsNullOrWhiteSpace($fileVersion) -or $fileVersion.Trim() -ne $version) {
    throw "Executable FileVersion '$fileVersion' does not match workspace version '$version'"
}

$icaclsOutput = (& icacls $exe 2>&1) -join "`n"
if ($LASTEXITCODE -eq 0) {
    if ($icaclsOutput -match '(?i)Low Mandatory Level|Untrusted Mandatory Level') {
        Write-Host "Low integrity level detected on $exe; resetting to Medium"
        & icacls $exe /setintegritylevel Medium | Out-Null
        if ($LASTEXITCODE -ne 0) {
            throw "failed to set Medium integrity level on $exe"
        }
        $icaclsOutput = (& icacls $exe 2>&1) -join "`n"
        if ($LASTEXITCODE -ne 0 -or $icaclsOutput -match '(?i)Low Mandatory Level|Untrusted Mandatory Level') {
            throw "integrity level is still low on $exe after repair"
        }
    }
} else {
    Write-Warning "icacls returned exit code $LASTEXITCODE; skipping integrity level check"
}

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
Copy-Item -LiteralPath (Join-Path $root "README.en.md") -Destination $portableDir -Force
Copy-Item -LiteralPath (Join-Path $root "LICENSE-MIT") -Destination $portableDir -Force
Copy-Item -LiteralPath (Join-Path $root "LICENSE-APACHE") -Destination $portableDir -Force
Copy-Item -LiteralPath (Join-Path $root "crates\nib-desktop\assets\fonts\OFL-JetBrainsMono.txt") -Destination $portableDir -Force
Set-Content -LiteralPath (Join-Path $portableDir "NibData\README.txt") `
    -Value "Nib portable data. settings.json and session.json are created here.`r`n" -Encoding ascii
Compress-Archive -Path $portableDir -DestinationPath $portableZip -CompressionLevel Optimal

$isccCandidates = @()
if (-not [string]::IsNullOrWhiteSpace($env:LOCALAPPDATA)) {
    $isccCandidates += Join-Path $env:LOCALAPPDATA "Programs\Inno Setup 6\ISCC.exe"
}
if (-not [string]::IsNullOrWhiteSpace(${env:ProgramFiles(x86)})) {
    $isccCandidates += Join-Path ${env:ProgramFiles(x86)} "Inno Setup 6\ISCC.exe"
}
if (-not [string]::IsNullOrWhiteSpace($env:ProgramFiles)) {
    $isccCandidates += Join-Path $env:ProgramFiles "Inno Setup 6\ISCC.exe"
}
$iscc = $isccCandidates | Where-Object { Test-Path -LiteralPath $_ } | Select-Object -First 1
if ($null -eq $iscc) {
    $command = Get-Command ISCC.exe -ErrorAction SilentlyContinue
    if ($null -ne $command) {
        $iscc = $command.Source
    }
}
$setup = Join-Path $dist "Nib-Setup-$version.exe"
if (Test-Path -LiteralPath $setup) {
    Remove-Item -LiteralPath $setup -Force
}
if ($null -ne $iscc) {
    & $iscc "/DAppVersion=$version" "/DExeSource=$exe" (Join-Path $root "packaging\nib.iss")
    if ($LASTEXITCODE -ne 0) {
        throw "Inno Setup failed"
    }
    Invoke-Sign $setup
} else {
    Write-Warning "ISCC.exe not found; installer was not generated"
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

$exeReport = Get-FileReport $exe
$portableZipReport = Get-FileReport $portableZip
$setupReport = Get-FileReport $setup
$sha256Report = Get-FileReport $sha256Path
$signedArtifacts = @($exeReport)
if ($null -ne $setupReport) {
    $signedArtifacts += $setupReport
}
$allSignedValid = -not [string]::IsNullOrWhiteSpace($env:NIB_SIGNTOOL) -and
    @($signedArtifacts | Where-Object { $_.signature -ne "Valid" }).Count -eq 0

$report = [pscustomobject]@{
    generated_at = (Get-Date).ToString("o")
    version = $version
    profile = $Profile
    file_version = $fileVersion
    exe = $exeReport
    portable_zip = $portableZipReport
    installer = $setupReport
    sha256sums = $sha256Report
    inno_setup = $iscc
    signing_interface = [pscustomobject]@{
        sign_tool_env = "NIB_SIGNTOOL"
        certificate_sha1_env = "NIB_CERT_SHA1"
        pfx_path_env = "NIB_PFX_PATH"
        timestamp_url_env = "NIB_TIMESTAMP_URL"
        signed = $allSignedValid
    }
}
$report | ConvertTo-Json -Depth 8
