param(
    [string]$Setup = ""
)

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

if ([string]::IsNullOrWhiteSpace($Setup)) {
    $cargoTomlPath = Join-Path $root "Cargo.toml"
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
    $Setup = "dist\Nib-Setup-$version.exe"
}

$setupPath = [System.IO.Path]::GetFullPath((Join-Path $root $Setup))
if (-not (Test-Path -LiteralPath $setupPath -PathType Leaf)) {
    throw "installer not found: $setupPath"
}

$installDir = [System.IO.Path]::GetFullPath((Join-Path $root "target\v0.2-install"))
$isolatedAppData = [System.IO.Path]::GetFullPath((Join-Path $root "target\v0.2-install-appdata"))
$targetRoot = [System.IO.Path]::GetFullPath((Join-Path $root "target"))
if (-not $installDir.StartsWith($targetRoot, [System.StringComparison]::OrdinalIgnoreCase)) {
    throw "install dir escaped target: $installDir"
}
if (Test-Path -LiteralPath $installDir) {
    Remove-Item -LiteralPath $installDir -Recurse -Force
}
if (Test-Path -LiteralPath $isolatedAppData) {
    Remove-Item -LiteralPath $isolatedAppData -Recurse -Force
}
New-Item -ItemType Directory -Force -Path $installDir | Out-Null
New-Item -ItemType Directory -Force -Path $isolatedAppData | Out-Null

$install = Start-Process -FilePath $setupPath `
    -ArgumentList @("/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/SP-", "/DIR=$installDir") `
    -PassThru -Wait
if ($install.ExitCode -ne 0) {
    throw "installer failed with $($install.ExitCode)"
}
$installedExe = Join-Path $installDir "Nib.exe"
if (-not (Test-Path -LiteralPath $installedExe -PathType Leaf)) {
    throw "installed Nib.exe is missing"
}

$prevAppData = $env:APPDATA
$prevLocalAppData = $env:LOCALAPPDATA
try {
    $env:APPDATA = $isolatedAppData
    $env:LOCALAPPDATA = $isolatedAppData

    & $installedExe --version | Out-Null
    $versionExit = $LASTEXITCODE
    if ($versionExit -ne 0) {
        throw "installed Nib.exe --version failed with exit code $versionExit"
    }

    & $installedExe --help | Out-Null
    $helpExit = $LASTEXITCODE
    if ($helpExit -ne 0) {
        throw "installed Nib.exe --help failed with exit code $helpExit"
    }

    $app = Start-Process -FilePath $installedExe -PassThru
    Start-Sleep -Milliseconds 1500
    if ($app.HasExited) {
        throw "installed Nib.exe exited prematurely with code $($app.ExitCode)"
    }
    $closedGracefully = $app.CloseMainWindow()
    if (-not $app.WaitForExit(5000)) {
        $app.Kill()
        $app.WaitForExit()
    }
} finally {
    $env:APPDATA = $prevAppData
    $env:LOCALAPPDATA = $prevLocalAppData
    if (Test-Path -LiteralPath $isolatedAppData) {
        Remove-Item -LiteralPath $isolatedAppData -Recurse -Force -ErrorAction SilentlyContinue
    }
}

$uninstaller = Join-Path $installDir "unins000.exe"
if (-not (Test-Path -LiteralPath $uninstaller -PathType Leaf)) {
    throw "uninstaller is missing"
}
$uninstall = Start-Process -FilePath $uninstaller `
    -ArgumentList @("/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART") `
    -PassThru -Wait
Start-Sleep -Milliseconds 700
if (Test-Path -LiteralPath $installedExe) {
    throw "uninstall left Nib.exe behind"
}

[pscustomobject]@{
    setup = $setupPath
    install_exit = $install.ExitCode
    version_exit = $versionExit
    help_exit = $helpExit
    gui_closed_gracefully = $closedGracefully
    uninstall_exit = $uninstall.ExitCode
    install_dir_removed = -not (Test-Path -LiteralPath $installedExe)
} | ConvertTo-Json
