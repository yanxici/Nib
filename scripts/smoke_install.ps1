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

if ([System.IO.Path]::IsPathRooted($Setup)) {
    $setupPath = [System.IO.Path]::GetFullPath($Setup)
} else {
    $setupPath = [System.IO.Path]::GetFullPath((Join-Path $root $Setup))
}
if (-not (Test-Path -LiteralPath $setupPath -PathType Leaf)) {
    throw "installer not found: $setupPath"
}

$installDir = [System.IO.Path]::GetFullPath((Join-Path $root "target\v0.2-install"))
$isolatedAppData = [System.IO.Path]::GetFullPath((Join-Path $root "target\v0.2-install-appdata"))
$targetRoot = [System.IO.Path]::GetFullPath((Join-Path $root "target"))
$targetPrefix = $targetRoot.TrimEnd('\', '/') + [System.IO.Path]::DirectorySeparatorChar
if (-not $installDir.StartsWith($targetPrefix, [System.StringComparison]::OrdinalIgnoreCase)) {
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

# The smoke install shares AppId with a real user installation, so Inno Setup
# would otherwise overwrite and later delete the user's uninstall registry key
# and Start Menu shortcuts. Snapshot both and restore them in `finally`.
$appId = "{A8CBFEC6-3C41-4D68-8BB6-5F3C5A874D5D}_is1"
$uninstallKeys = @(
    "HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\$appId",
    "HKLM\Software\Microsoft\Windows\CurrentVersion\Uninstall\$appId",
    "HKLM\Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall\$appId",
    "HKCU\Software\Classes\*\shell\Nib",
    "HKCU\Software\Classes\Applications\Nib.exe"
)
$snapshotDir = Join-Path $targetRoot "v0.2-install-snapshot"
if (Test-Path -LiteralPath $snapshotDir) {
    Remove-Item -LiteralPath $snapshotDir -Recurse -Force
}
New-Item -ItemType Directory -Force -Path $snapshotDir | Out-Null

$exportedRegFiles = @()
foreach ($key in $uninstallKeys) {
    $prevEap = $ErrorActionPreference
    $ErrorActionPreference = "Continue"
    & reg.exe query $key 2>&1 | Out-Null
    $queryExit = $LASTEXITCODE
    if ($queryExit -eq 0) {
        $regFile = Join-Path $snapshotDir ("key-{0}.reg" -f $exportedRegFiles.Count)
        & reg.exe export $key $regFile /y 2>&1 | Out-Null
        $exportExit = $LASTEXITCODE
        $ErrorActionPreference = $prevEap
        if ($exportExit -ne 0 -or -not (Test-Path -LiteralPath $regFile)) {
            throw "failed to back up registry key $key"
        }
        $exportedRegFiles += $regFile
    } else {
        $ErrorActionPreference = $prevEap
    }
}

$commonDesktop = [Environment]::GetFolderPath("CommonDesktopDirectory")
$shortcutPaths = @(
    (Join-Path $env:APPDATA "Microsoft\Windows\Start Menu\Programs\Nib"),
    (Join-Path $env:ProgramData "Microsoft\Windows\Start Menu\Programs\Nib"),
    (Join-Path $env:USERPROFILE "Desktop\Nib.lnk"),
    (Join-Path $commonDesktop "Nib.lnk")
)
$backedUpShortcuts = @()
for ($i = 0; $i -lt $shortcutPaths.Count; $i++) {
    $scPath = $shortcutPaths[$i]
    if (Test-Path -LiteralPath $scPath) {
        $backupPath = Join-Path $snapshotDir "shortcut-$i"
        Copy-Item -LiteralPath $scPath -Destination $backupPath -Recurse -Force
        $backedUpShortcuts += [pscustomobject]@{ Original = $scPath; Backup = $backupPath }
    }
}

$prevAppData = $env:APPDATA
$prevLocalAppData = $env:LOCALAPPDATA
$installExit = $null
$versionExit = $null
$helpExit = $null
$closedGracefully = $false
$uninstallExit = $null

try {
    $install = Start-Process -FilePath $setupPath `
        -ArgumentList @("/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/NOICONS", "/SP-", "/DIR=`"$installDir`"") `
        -PassThru -Wait
    $installExit = $install.ExitCode
    if ($installExit -ne 0) {
        throw "installer failed with $installExit"
    }

    $installedExe = Join-Path $installDir "Nib.exe"
    if (-not (Test-Path -LiteralPath $installedExe -PathType Leaf)) {
        throw "installed Nib.exe is missing"
    }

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
        -ArgumentList @("/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/NOICONS") `
        -PassThru -Wait
    $uninstallExit = $uninstall.ExitCode
    Start-Sleep -Milliseconds 700
    if (Test-Path -LiteralPath $installedExe) {
        throw "uninstall left Nib.exe behind"
    }
} finally {
    # Clean up any half-installed test copy if a mid-step failure skipped uninstall.
    $leftoverUninstaller = Join-Path $installDir "unins000.exe"
    if (Test-Path -LiteralPath $leftoverUninstaller -PathType Leaf) {
        Start-Process -FilePath $leftoverUninstaller `
            -ArgumentList @("/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/NOICONS") `
            -Wait -ErrorAction SilentlyContinue
    }

    $prevEap = $ErrorActionPreference
    $ErrorActionPreference = "Continue"
    foreach ($key in $uninstallKeys) {
        & reg.exe delete $key /f 2>&1 | Out-Null
    }
    foreach ($regFile in $exportedRegFiles) {
        & reg.exe import $regFile 2>&1 | Out-Null
        $importExit = $LASTEXITCODE
        if ($importExit -ne 0) {
            $ErrorActionPreference = $prevEap
            throw "failed to restore registry snapshot $regFile"
        }
    }
    $ErrorActionPreference = $prevEap

    foreach ($scPath in $shortcutPaths) {
        if (Test-Path -LiteralPath $scPath) {
            Remove-Item -LiteralPath $scPath -Recurse -Force -ErrorAction SilentlyContinue
        }
    }
    foreach ($entry in $backedUpShortcuts) {
        Copy-Item -LiteralPath $entry.Backup -Destination $entry.Original -Recurse -Force
    }

    if (Test-Path -LiteralPath $snapshotDir) {
        Remove-Item -LiteralPath $snapshotDir -Recurse -Force -ErrorAction SilentlyContinue
    }
}

[pscustomobject]@{
    setup = $setupPath
    install_exit = $installExit
    version_exit = $versionExit
    help_exit = $helpExit
    gui_closed_gracefully = $closedGracefully
    uninstall_exit = $uninstallExit
    install_dir_removed = -not (Test-Path -LiteralPath (Join-Path $installDir "Nib.exe"))
} | ConvertTo-Json
