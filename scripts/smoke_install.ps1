param(
    [string]$Setup = "dist\Nib-Setup-0.1.0.exe"
)

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root
$setupPath = [System.IO.Path]::GetFullPath((Join-Path $root $Setup))
$installDir = [System.IO.Path]::GetFullPath((Join-Path $root "target\m4-install"))
$targetRoot = [System.IO.Path]::GetFullPath((Join-Path $root "target"))
if (-not $installDir.StartsWith($targetRoot, [System.StringComparison]::OrdinalIgnoreCase)) {
    throw "install dir escaped target: $installDir"
}
if (Test-Path -LiteralPath $installDir) {
    Remove-Item -LiteralPath $installDir -Recurse -Force
}
New-Item -ItemType Directory -Force -Path $installDir | Out-Null

$install = Start-Process -FilePath $setupPath `
    -ArgumentList @("/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/SP-", "/DIR=$installDir") `
    -PassThru -Wait
if ($install.ExitCode -ne 0) {
    throw "installer failed with $($install.ExitCode)"
}
$installedExe = Join-Path $installDir "Nib.exe"
if (-not (Test-Path -LiteralPath $installedExe)) {
    throw "installed Nib.exe is missing"
}

$summary = Join-Path $root "target\m4-install-summary.json"
Remove-Item -LiteralPath $summary -ErrorAction SilentlyContinue
$env:NIB_PROBE_SUMMARY = $summary
$app = Start-Process -FilePath $installedExe -ArgumentList @("--seconds=1", "--english") -PassThru
if (-not $app.WaitForExit(10000)) {
    $app.Kill()
    throw "installed app did not exit"
}
Remove-Item Env:\NIB_PROBE_SUMMARY -ErrorAction SilentlyContinue
if (-not (Test-Path -LiteralPath $summary)) {
    throw "installed app did not write a probe summary"
}
$probe = Get-Content -LiteralPath $summary -Raw | ConvertFrom-Json

$uninstaller = Join-Path $installDir "unins000.exe"
if (-not (Test-Path -LiteralPath $uninstaller)) {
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
    uninstall_exit = $uninstall.ExitCode
    installed_startup_ms = $probe.startup_ms
    installed_first_frame_unix_ms = $probe.first_frame_unix_ms
    install_dir_removed = -not (Test-Path -LiteralPath $installedExe)
} | ConvertTo-Json
