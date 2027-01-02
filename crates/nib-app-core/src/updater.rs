//! Lightweight in-app self-updater backed by GitHub Releases + native WinHTTP.
//!
//! Zero third-party HTTP/TLS dependencies: `winhttp.dll` is delay-loaded in
//! `nib-desktop` so cold start never loads network DLLs. No telemetry is ever
//! sent; network requests only contact trusted GitHub HTTPS hosts for
//! `yanxici/Nib` when checking or downloading an update.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

use serde::Deserialize;

#[cfg(target_os = "windows")]
use std::ffi::c_void;
#[cfg(target_os = "windows")]
use std::fs;
#[cfg(target_os = "windows")]
use std::io::{BufWriter, Write};
#[cfg(target_os = "windows")]
use std::os::windows::process::CommandExt;
#[cfg(target_os = "windows")]
use std::process::Command;
#[cfg(target_os = "windows")]
use std::rc::Rc;
#[cfg(target_os = "windows")]
use std::sync::{Mutex, OnceLock};

#[cfg(target_os = "windows")]
use windows::Win32::Networking::WinHttp::{
    WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_DISABLE_REDIRECTS, WINHTTP_FLAG_SECURE,
    WINHTTP_OPTION_DISABLE_FEATURE, WINHTTP_QUERY_CONTENT_LENGTH, WINHTTP_QUERY_FLAG_NUMBER,
    WINHTTP_QUERY_LOCATION, WINHTTP_QUERY_STATUS_CODE, WinHttpCloseHandle, WinHttpConnect,
    WinHttpOpen, WinHttpOpenRequest, WinHttpQueryDataAvailable, WinHttpQueryHeaders,
    WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest, WinHttpSetOption,
    WinHttpSetTimeouts,
};
#[cfg(target_os = "windows")]
use windows::core::{HSTRING, PCWSTR};

pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const REPO_OWNER: &str = "yanxici";
pub const REPO_NAME: &str = "Nib";

#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
#[cfg(target_os = "windows")]
const MAX_REDIRECTS: usize = 5;
#[cfg(target_os = "windows")]
const MAX_JSON_BYTES: usize = 2 * 1024 * 1024;
const MAX_DOWNLOAD_BYTES: u64 = 128 * 1024 * 1024;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ReleaseAsset {
    pub name: String,
    pub download_url: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ReleaseInfo {
    pub tag: String,
    pub version: String,
    pub html_url: String,
    pub assets: Vec<ReleaseAsset>,
    pub synthesized_from_redirect: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum CheckOutcome {
    NoRelease,
    UpToDate { latest: String },
    Available(ReleaseInfo),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PreparedUpdate {
    pub version: String,
    pub asset_path: PathBuf,
    pub portable: bool,
    pub sha256_verified: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum UpdateError {
    RateLimited,
    HttpStatus { status: u32 },
    UntrustedUrl,
    InvalidPayload,
    AssetMissing { version: String, portable: bool },
    DownloadTooLarge,
    ChecksumDownloadFailed { status: u32 },
    ChecksumMissingEntry { asset: String },
    ChecksumMismatch,
    Network(String),
    Io(String),
    UnsupportedPlatform,
}

impl fmt::Display for UpdateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::RateLimited => write!(f, "GitHub API rate limit exceeded"),
            Self::HttpStatus { status } => write!(f, "HTTP status {status}"),
            Self::UntrustedUrl => write!(f, "untrusted update URL"),
            Self::InvalidPayload => write!(f, "invalid GitHub release payload"),
            Self::AssetMissing { version, portable } => write!(
                f,
                "release v{version} is missing {} asset",
                if *portable { "portable" } else { "installer" }
            ),
            Self::DownloadTooLarge => write!(f, "update package exceeds size limit"),
            Self::ChecksumDownloadFailed { status } => {
                write!(f, "SHA256SUMS.txt HTTP status {status}")
            }
            Self::ChecksumMissingEntry { asset } => {
                write!(f, "SHA256SUMS.txt missing entry for {asset}")
            }
            Self::ChecksumMismatch => write!(f, "SHA-256 checksum mismatch"),
            Self::Network(detail) => write!(f, "network error: {detail}"),
            Self::Io(detail) => write!(f, "io error: {detail}"),
            Self::UnsupportedPlatform => write!(f, "unsupported platform"),
        }
    }
}

impl std::error::Error for UpdateError {}

pub fn auto_check_disabled_by_env() -> bool {
    std::env::var_os("NIB_NO_UPDATE_CHECK").is_some()
}

pub use crate::settings::is_portable_install_dir;

pub fn is_portable_install() -> bool {
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(is_portable_install_dir))
        .unwrap_or(false)
}

#[cfg(target_os = "windows")]
fn verified_asset_hashes() -> &'static Mutex<HashMap<PathBuf, String>> {
    static MAP: OnceLock<Mutex<HashMap<PathBuf, String>>> = OnceLock::new();
    MAP.get_or_init(|| Mutex::new(HashMap::new()))
}

#[cfg(target_os = "windows")]
fn is_reparse_point(path: &Path) -> bool {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
    fs::symlink_metadata(path)
        .map(|m| m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0)
        .unwrap_or(false)
}

#[cfg(target_os = "windows")]
fn create_unique_staging_dir() -> Result<PathBuf, UpdateError> {
    use std::collections::hash_map::RandomState;
    use std::hash::{BuildHasher, Hasher};
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    static SEQ: AtomicU64 = AtomicU64::new(0);
    let temp = std::env::temp_dir();
    if is_reparse_point(&temp) {
        return Err(UpdateError::Io("temp directory is a reparse point".into()));
    }
    for _ in 0..16 {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0);
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let r1 = RandomState::new().build_hasher().finish();
        let mut h2 = RandomState::new().build_hasher();
        h2.write_u64(nanos);
        h2.write_u64(seq);
        h2.write_u32(std::process::id());
        let r2 = h2.finish();
        let dir = temp.join(format!("NibUpdate-{r1:016x}{r2:016x}"));
        match fs::create_dir(&dir) {
            Ok(()) => {
                if is_reparse_point(&dir) {
                    let _ = fs::remove_dir(&dir);
                    return Err(UpdateError::Io(
                        "update staging directory is a reparse point".into(),
                    ));
                }
                return Ok(dir);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(UpdateError::Io(e.to_string())),
        }
    }
    Err(UpdateError::Io(
        "failed to create unique update staging directory".into(),
    ))
}

#[cfg(target_os = "windows")]
fn asset_hash_key(path: &Path) -> PathBuf {
    fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

#[cfg(target_os = "windows")]
fn verify_recorded_sha256(asset_path: &Path) -> Result<PathBuf, UpdateError> {
    let key = asset_hash_key(asset_path);
    let expected = verified_asset_hashes()
        .lock()
        .ok()
        .and_then(|map| map.get(&key).cloned())
        .ok_or(UpdateError::ChecksumMismatch)?;
    let actual = sha256_file(asset_path)?;
    if !actual.eq_ignore_ascii_case(&expected) {
        return Err(UpdateError::ChecksumMismatch);
    }
    Ok(key)
}

#[cfg(target_os = "windows")]
pub fn check_latest_release() -> Result<CheckOutcome, UpdateError> {
    // Primary path: query GitHub's web `/releases/latest` redirect without
    // touching `api.github.com` (avoids the strict 60 req/hr unauthenticated
    // IP rate limit on shared/proxy networks).
    let latest_web_url = format!("https://github.com/{REPO_OWNER}/{REPO_NAME}/releases/latest");
    match winhttp_head_redirect_location(&latest_web_url) {
        Ok((301 | 302 | 303 | 307 | 308, Some(location))) => {
            let resolved = resolve_redirect_url(&latest_web_url, &location)
                .ok_or(UpdateError::UntrustedUrl)?;
            if let Some(release) = parse_release_from_redirect(&resolved) {
                return if is_newer_version(CURRENT_VERSION, &release.version) {
                    Ok(CheckOutcome::Available(release))
                } else {
                    Ok(CheckOutcome::UpToDate {
                        latest: release.version,
                    })
                };
            }
            let clean = resolved.split(['?', '#']).next().unwrap_or("");
            if clean.trim_end_matches('/').ends_with("/releases") {
                return Ok(CheckOutcome::NoRelease);
            }
        }
        Ok((404, _)) => return Ok(CheckOutcome::NoRelease),
        Ok(_) | Err(_) => {}
    }

    // Fallback: GitHub REST API (used if HEAD fails or the web redirect format changed).
    let url = format!("https://api.github.com/repos/{REPO_OWNER}/{REPO_NAME}/releases/latest");
    let (status, body) = winhttp_get_bytes(&url, true)?;
    if status == 404 {
        return Ok(CheckOutcome::NoRelease);
    }
    if status == 403 || status == 429 {
        return Err(UpdateError::RateLimited);
    }
    if !(200..300).contains(&status) {
        return Err(UpdateError::HttpStatus { status });
    }
    let text = String::from_utf8(body).map_err(|_| UpdateError::InvalidPayload)?;
    let release = parse_release_json(&text).ok_or(UpdateError::InvalidPayload)?;
    if is_newer_version(CURRENT_VERSION, &release.version) {
        Ok(CheckOutcome::Available(release))
    } else {
        Ok(CheckOutcome::UpToDate {
            latest: release.version,
        })
    }
}

#[cfg(not(target_os = "windows"))]
pub fn check_latest_release() -> Result<CheckOutcome, UpdateError> {
    Err(UpdateError::UnsupportedPlatform)
}

#[cfg(target_os = "windows")]
pub fn download_and_verify<F>(
    release: &ReleaseInfo,
    mut on_progress: F,
) -> Result<PreparedUpdate, UpdateError>
where
    F: FnMut(u8),
{
    let portable = is_portable_install();
    let asset =
        select_release_asset(release, portable).ok_or_else(|| UpdateError::AssetMissing {
            version: release.version.clone(),
            portable,
        })?;
    if !is_allowed_update_url(&asset.download_url) {
        return Err(UpdateError::UntrustedUrl);
    }
    if !is_safe_asset_filename(&asset.name) {
        return Err(UpdateError::InvalidPayload);
    }

    let update_dir = create_unique_staging_dir()?;
    let dest_path = update_dir.join(&asset.name);
    let partial_path = update_dir.join(format!("{}.part", asset.name));

    struct PartialCleanup {
        partial: Option<PathBuf>,
        dir: Option<PathBuf>,
    }
    impl Drop for PartialCleanup {
        fn drop(&mut self) {
            if let Some(path) = self.partial.take() {
                let _ = fs::remove_file(path);
            }
            if let Some(dir) = self.dir.take() {
                let _ = fs::remove_dir(dir);
            }
        }
    }
    let mut cleanup = PartialCleanup {
        partial: Some(partial_path.clone()),
        dir: Some(update_dir.clone()),
    };

    let mut client = WinHttpClient::new(30_000)?;
    on_progress(0);
    let actual_sha = winhttp_download_file(
        &mut client,
        &asset.download_url,
        &partial_path,
        &mut on_progress,
    )?;

    let sums_fetch = if let Some(sums_asset) = release
        .assets
        .iter()
        .find(|item| item.name.eq_ignore_ascii_case("SHA256SUMS.txt"))
    {
        if !is_allowed_update_url(&sums_asset.download_url) {
            return Err(UpdateError::UntrustedUrl);
        }
        Some(winhttp_get_bytes_with_client(
            &mut client,
            &sums_asset.download_url,
            false,
        )?)
    } else {
        None
    };

    let sha256_verified = verify_checksum_against_sums(
        &asset.name,
        &actual_sha,
        sums_fetch.as_ref().map(|(s, b)| (*s, b.as_slice())),
        release.synthesized_from_redirect,
    )?;

    if fs::symlink_metadata(&dest_path).is_ok() {
        return Err(UpdateError::Io("update target already exists".into()));
    }
    fs::rename(&partial_path, &dest_path).map_err(|e| UpdateError::Io(e.to_string()))?;
    if sha256_verified && let Ok(mut map) = verified_asset_hashes().lock() {
        map.insert(asset_hash_key(&dest_path), actual_sha);
    }
    cleanup.partial = None;
    cleanup.dir = None;
    on_progress(100);

    Ok(PreparedUpdate {
        version: release.version.clone(),
        asset_path: dest_path,
        portable,
        sha256_verified,
    })
}

#[cfg(not(target_os = "windows"))]
pub fn download_and_verify<F>(
    _release: &ReleaseInfo,
    _on_progress: F,
) -> Result<PreparedUpdate, UpdateError>
where
    F: FnMut(u8),
{
    Err(UpdateError::UnsupportedPlatform)
}

#[cfg(target_os = "windows")]
pub fn launch_prepared_update(prepared: &PreparedUpdate) -> Result<(), UpdateError> {
    if is_reparse_point(&prepared.asset_path) {
        return Err(UpdateError::Io("update asset is a reparse point".into()));
    }
    if let Some(parent) = prepared.asset_path.parent()
        && is_reparse_point(parent)
    {
        return Err(UpdateError::Io(
            "update staging directory is a reparse point".into(),
        ));
    }
    let verified_key = if prepared.sha256_verified {
        Some(verify_recorded_sha256(&prepared.asset_path)?)
    } else {
        None
    };

    if !prepared.portable {
        let install_dir = current_install_dir()?;
        Command::new(&prepared.asset_path)
            .args(installer_update_args(&install_dir))
            .spawn()
            .map_err(|e| UpdateError::Io(e.to_string()))?;
        if let Some(key) = verified_key
            && let Ok(mut map) = verified_asset_hashes().lock()
        {
            map.remove(&key);
        }
        return Ok(());
    }

    let current_exe = std::env::current_exe().map_err(|e| UpdateError::Io(e.to_string()))?;
    let install_dir = current_exe
        .parent()
        .ok_or_else(|| UpdateError::Io("unable to locate portable directory".into()))?;
    let pid = std::process::id();
    let update_dir = create_unique_staging_dir()?;
    let script_path = update_dir.join("apply_portable_update.ps1");
    let script = build_portable_update_script();
    let mut script_file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&script_path)
        .map_err(|e| UpdateError::Io(e.to_string()))?;
    script_file
        .write_all(script.as_bytes())
        .and_then(|_| script_file.sync_all())
        .map_err(|e| UpdateError::Io(e.to_string()))?;

    let system_root = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
    let ps_abs = PathBuf::from(system_root).join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
    let shell = if ps_abs.is_file() {
        ps_abs
    } else {
        PathBuf::from("powershell.exe")
    };

    Command::new(&shell)
        .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
        .arg(&script_path)
        .arg("-TargetPid")
        .arg(pid.to_string())
        .arg("-ZipPath")
        .arg(&prepared.asset_path)
        .arg("-InstallDir")
        .arg(install_dir)
        .arg("-ExePath")
        .arg(&current_exe)
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|e| {
            let _ = fs::remove_file(&script_path);
            let _ = fs::remove_dir(&update_dir);
            UpdateError::Io(e.to_string())
        })?;
    if let Some(key) = verified_key
        && let Ok(mut map) = verified_asset_hashes().lock()
    {
        map.remove(&key);
    }
    Ok(())
}

pub fn current_install_dir() -> Result<PathBuf, UpdateError> {
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf))
        .ok_or_else(|| UpdateError::Io("unable to locate current install directory".into()))
}

/// Build Inno Setup arguments for an in-app update of an installed copy.
///
/// Never pass `/SILENT` or `/VERYSILENT`: the wizard's directory page must stay
/// visible so the user can confirm or change the target folder. `/DIR=` overrides
/// both `DefaultDirName` and any stale registry uninstall path.
pub fn installer_update_args(install_dir: &Path) -> Vec<std::ffi::OsString> {
    let mut dir_arg = std::ffi::OsString::from("/DIR=");
    dir_arg.push(install_dir.as_os_str());
    vec![dir_arg, std::ffi::OsString::from("/CLOSEAPPLICATIONS")]
}

#[cfg(not(target_os = "windows"))]
pub fn launch_prepared_update(_prepared: &PreparedUpdate) -> Result<(), UpdateError> {
    Err(UpdateError::UnsupportedPlatform)
}

pub fn build_portable_update_script() -> String {
    r#"param(
    [Parameter(Mandatory = $true)][int]$TargetPid,
    [Parameter(Mandatory = $true)][string]$ZipPath,
    [Parameter(Mandatory = $true)][string]$InstallDir,
    [Parameter(Mandatory = $true)][string]$ExePath
)

$ErrorActionPreference = 'Stop'
$stageDir = Join-Path ([System.IO.Path]::GetTempPath()) ('NibUpdateStage_' + [guid]::NewGuid().ToString('N'))
$backupDir = Join-Path ([System.IO.Path]::GetTempPath()) ('NibUpdateBackup_' + [guid]::NewGuid().ToString('N'))
$copied = @()

try {
    $exited = $false
    for ($i = 0; $i -lt 120; $i++) {
        if (-not (Get-Process -Id $TargetPid -ErrorAction SilentlyContinue)) {
            $exited = $true
            break
        }
        Start-Sleep -Milliseconds 250
    }
    if (-not $exited) {
        throw "Target process $TargetPid did not exit in time."
    }

    Add-Type -AssemblyName System.IO.Compression.FileSystem
    New-Item -ItemType Directory -Force -Path $stageDir | Out-Null
    $stageRoot = [System.IO.Path]::GetFullPath($stageDir)
    $stageRootTrimmed = $stageRoot.TrimEnd('\')
    if (-not $stageRoot.EndsWith('\')) { $stageRoot += '\' }
    $maxBytes = 536870912L
    $totalBytes = 0L

    $zip = [System.IO.Compression.ZipFile]::OpenRead($ZipPath)
    try {
        foreach ($entry in $zip.Entries) {
            $destFile = [System.IO.Path]::GetFullPath([System.IO.Path]::Combine($stageRoot, $entry.FullName))
            if (-not $destFile.Equals($stageRootTrimmed, [System.StringComparison]::OrdinalIgnoreCase) -and -not $destFile.StartsWith($stageRoot, [System.StringComparison]::OrdinalIgnoreCase)) {
                throw "Unsafe zip entry path: $($entry.FullName)"
            }
            $totalBytes += $entry.Length
            if ($totalBytes -gt $maxBytes) {
                throw 'Zip archive exceeds uncompressed size limit.'
            }
        }
        foreach ($entry in $zip.Entries) {
            $destFile = [System.IO.Path]::GetFullPath([System.IO.Path]::Combine($stageRoot, $entry.FullName))
            if ($destFile.Equals($stageRootTrimmed, [System.StringComparison]::OrdinalIgnoreCase)) {
                continue
            }
            if ([string]::IsNullOrEmpty($entry.Name) -and ($entry.FullName.EndsWith('/') -or $entry.FullName.EndsWith('\'))) {
                New-Item -ItemType Directory -Force -Path $destFile | Out-Null
                continue
            }
            $destParent = [System.IO.Path]::GetDirectoryName($destFile)
            if (-not [string]::IsNullOrEmpty($destParent)) {
                New-Item -ItemType Directory -Force -Path $destParent | Out-Null
            }
            [System.IO.Compression.ZipFileExtensions]::ExtractToFile($entry, $destFile, $true)
        }
    } finally {
        $zip.Dispose()
    }

    $payloadDir = $stageDir
    $subdirs = @(Get-ChildItem -LiteralPath $stageDir -Directory)
    if ($subdirs.Count -eq 1 -and (Test-Path -LiteralPath (Join-Path $subdirs[0].FullName 'Nib.exe'))) {
        $payloadDir = $subdirs[0].FullName
    }

    New-Item -ItemType Directory -Force -Path $backupDir | Out-Null
    try {
        foreach ($item in Get-ChildItem -LiteralPath $payloadDir -Force) {
            if ($item.Name -ieq 'portable.ini' -or $item.Name -ieq 'NibData') {
                continue
            }
            $dest = Join-Path $InstallDir $item.Name
            $hadExisting = Test-Path -LiteralPath $dest
            $bak = Join-Path $backupDir $item.Name
            if ($hadExisting) {
                Copy-Item -LiteralPath $dest -Destination $bak -Recurse -Force
            }
            $copied += [pscustomobject]@{ Dest = $dest; Backup = $bak; HadExisting = $hadExisting }
            for ($attempt = 0; $attempt -lt 15; $attempt++) {
                try {
                    Copy-Item -LiteralPath $item.FullName -Destination $dest -Recurse -Force
                    break
                } catch {
                    if ($attempt -eq 14) { throw }
                    Start-Sleep -Milliseconds 250
                }
            }
        }
    } catch {
        foreach ($rec in $copied) {
            try {
                if ($rec.HadExisting) {
                    Remove-Item -LiteralPath $rec.Dest -Recurse -Force -ErrorAction SilentlyContinue
                    Copy-Item -LiteralPath $rec.Backup -Destination $rec.Dest -Recurse -Force
                } else {
                    Remove-Item -LiteralPath $rec.Dest -Recurse -Force -ErrorAction SilentlyContinue
                }
            } catch {}
        }
        throw
    }

    Start-Process -FilePath $ExePath
} finally {
    Remove-Item -LiteralPath $stageDir -Recurse -Force -ErrorAction SilentlyContinue
    Remove-Item -LiteralPath $backupDir -Recurse -Force -ErrorAction SilentlyContinue
    $zipParent = $null
    if ($ZipPath) {
        $zipParent = Split-Path -Parent $ZipPath
        Remove-Item -LiteralPath $ZipPath -Force -ErrorAction SilentlyContinue
    }
    if ($PSCommandPath) {
        $scriptParent = Split-Path -Parent $PSCommandPath
        Remove-Item -LiteralPath $PSCommandPath -Force -ErrorAction SilentlyContinue
        if ($scriptParent -and (Test-Path -LiteralPath $scriptParent)) {
            $remaining = @(Get-ChildItem -LiteralPath $scriptParent -Force -ErrorAction SilentlyContinue)
            if ($remaining.Count -eq 0) {
                Remove-Item -LiteralPath $scriptParent -Force -ErrorAction SilentlyContinue
            }
        }
    }
    if ($zipParent -and (Test-Path -LiteralPath $zipParent)) {
        $remaining = @(Get-ChildItem -LiteralPath $zipParent -Force -ErrorAction SilentlyContinue)
        if ($remaining.Count -eq 0) {
            Remove-Item -LiteralPath $zipParent -Force -ErrorAction SilentlyContinue
        }
    }
}
"#
    .to_owned()
}

pub fn is_safe_asset_filename(name: &str) -> bool {
    if name.is_empty()
        || name == "."
        || name == ".."
        || name.contains(['/', '\\', ':'])
        || name.bytes().any(|b| b == 0 || b.is_ascii_control())
    {
        return false;
    }
    let mut comps = Path::new(name).components();
    matches!(comps.next(), Some(std::path::Component::Normal(_))) && comps.next().is_none()
}

pub fn validate_download_total(total: Option<u64>) -> Result<(), UpdateError> {
    if let Some(total) = total
        && total > MAX_DOWNLOAD_BYTES
    {
        return Err(UpdateError::DownloadTooLarge);
    }
    Ok(())
}

pub fn validate_download_written(total: Option<u64>, written: u64) -> Result<(), UpdateError> {
    if written == 0 {
        return Err(UpdateError::Network("empty download response".into()));
    }
    if let Some(expected) = total
        && written != expected
    {
        return Err(UpdateError::Network(format!(
            "download truncated ({written} of {expected} bytes)"
        )));
    }
    Ok(())
}

pub fn parse_release_from_redirect(location: &str) -> Option<ReleaseInfo> {
    let clean = location.split(['?', '#']).next()?.trim_end_matches('/');
    let (host, port, path) = split_https_url(clean)?;
    if port != 443 || !host.eq_ignore_ascii_case("github.com") {
        return None;
    }
    let expected_prefix = format!("/{REPO_OWNER}/{REPO_NAME}/releases/tag/");
    let tag = path
        .get(..expected_prefix.len())
        .filter(|p| p.eq_ignore_ascii_case(&expected_prefix))
        .map(|_| &path[expected_prefix.len()..])?;
    let tag_lower = tag.to_ascii_lowercase();
    if tag.is_empty()
        || tag.contains(['/', '\\'])
        || tag.contains("..")
        || tag_lower.contains("%2f")
        || tag_lower.contains("%5c")
        || tag_lower.contains("%2e%2e")
        || tag
            .bytes()
            .any(|b| b.is_ascii_whitespace() || b.is_ascii_control())
    {
        return None;
    }
    let version = strip_single_v(tag).to_string();
    parse_semver(&version)?;
    let base = format!("https://github.com/{REPO_OWNER}/{REPO_NAME}/releases/download/{tag}");
    let html_url = format!("https://github.com/{REPO_OWNER}/{REPO_NAME}/releases/tag/{tag}");
    let assets = vec![
        ReleaseAsset {
            name: format!("Nib-Setup-{version}.exe"),
            download_url: format!("{base}/Nib-Setup-{version}.exe"),
        },
        ReleaseAsset {
            name: format!("Nib-{version}-portable.zip"),
            download_url: format!("{base}/Nib-{version}-portable.zip"),
        },
        ReleaseAsset {
            name: "SHA256SUMS.txt".to_string(),
            download_url: format!("{base}/SHA256SUMS.txt"),
        },
    ];
    Some(ReleaseInfo {
        tag: tag.to_string(),
        version,
        html_url,
        assets,
        synthesized_from_redirect: true,
    })
}

fn strip_single_v(s: &str) -> &str {
    s.strip_prefix(['v', 'V']).unwrap_or(s)
}

#[derive(Deserialize)]
struct GhReleasePayload {
    tag_name: String,
    html_url: Option<String>,
    #[serde(default)]
    assets: Vec<GhReleaseAsset>,
}

#[derive(Deserialize)]
struct GhReleaseAsset {
    name: String,
    browser_download_url: String,
}

pub fn parse_release_json(json: &str) -> Option<ReleaseInfo> {
    let payload: GhReleasePayload = serde_json::from_str(json).ok()?;
    let version = strip_single_v(&payload.tag_name).to_string();
    parse_semver(&version)?;
    let html_url = payload
        .html_url
        .filter(|u| {
            let trimmed = u.trim();
            !trimmed.is_empty() && is_allowed_update_url(trimmed)
        })
        .unwrap_or_else(|| format!("https://github.com/{REPO_OWNER}/{REPO_NAME}/releases"));
    let assets = payload
        .assets
        .into_iter()
        .map(|a| ReleaseAsset {
            name: a.name,
            download_url: a.browser_download_url,
        })
        .collect();
    Some(ReleaseInfo {
        tag: payload.tag_name,
        version,
        html_url,
        assets,
        synthesized_from_redirect: false,
    })
}

pub fn select_release_asset(release: &ReleaseInfo, portable: bool) -> Option<&ReleaseAsset> {
    if portable {
        release.assets.iter().find(|asset| {
            let lower = asset.name.to_ascii_lowercase();
            lower.contains("portable") && lower.ends_with(".zip")
        })
    } else {
        release.assets.iter().find(|asset| {
            let lower = asset.name.to_ascii_lowercase();
            lower.contains("setup") && lower.ends_with(".exe")
        })
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum PreId {
    Numeric(u64),
    AlphaNum(String),
}

impl Ord for PreId {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        match (self, other) {
            (Self::Numeric(a), Self::Numeric(b)) => a.cmp(b),
            (Self::Numeric(_), Self::AlphaNum(_)) => std::cmp::Ordering::Less,
            (Self::AlphaNum(_), Self::Numeric(_)) => std::cmp::Ordering::Greater,
            (Self::AlphaNum(a), Self::AlphaNum(b)) => a.cmp(b),
        }
    }
}

impl PartialOrd for PreId {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct SemVer {
    major: u64,
    minor: u64,
    patch: u64,
    pre: Vec<PreId>,
}

fn parse_semver_full(version: &str) -> Option<SemVer> {
    let clean = strip_single_v(version.trim());
    let without_build = clean.split('+').next()?;
    let (core, pre_str) = match without_build.split_once('-') {
        Some((c, p)) => (c, Some(p)),
        None => (without_build, None),
    };
    let mut parts = core.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    let patch = match parts.next() {
        Some(p) => p.parse().ok()?,
        None => 0,
    };
    if parts.next().is_some() {
        return None;
    }
    let mut pre = Vec::new();
    if let Some(p) = pre_str {
        if p.is_empty() {
            return None;
        }
        for ident in p.split('.') {
            if ident.is_empty()
                || !ident
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
            {
                return None;
            }
            if ident.bytes().all(|b| b.is_ascii_digit()) {
                pre.push(PreId::Numeric(ident.parse().ok()?));
            } else {
                pre.push(PreId::AlphaNum(ident.to_owned()));
            }
        }
    }
    Some(SemVer {
        major,
        minor,
        patch,
        pre,
    })
}

pub fn parse_semver(version: &str) -> Option<(u64, u64, u64)> {
    let parsed = parse_semver_full(version)?;
    Some((parsed.major, parsed.minor, parsed.patch))
}

pub fn is_newer_version(current: &str, candidate: &str) -> bool {
    let (Some(cur), Some(cand)) = (parse_semver_full(current), parse_semver_full(candidate)) else {
        return false;
    };
    // Do not offer prerelease builds to users running a stable release.
    if cur.pre.is_empty() && !cand.pre.is_empty() {
        return false;
    }
    match (cur.major, cur.minor, cur.patch).cmp(&(cand.major, cand.minor, cand.patch)) {
        std::cmp::Ordering::Less => true,
        std::cmp::Ordering::Greater => false,
        std::cmp::Ordering::Equal => match (cur.pre.is_empty(), cand.pre.is_empty()) {
            (true, true) => false,
            (false, true) => true,
            (true, false) => false,
            (false, false) => cand.pre > cur.pre,
        },
    }
}

pub fn is_allowed_update_url(url: &str) -> bool {
    let Some((host, port, path)) = split_https_url(url) else {
        return false;
    };
    if port != 443 {
        return false;
    }
    let host = host.to_ascii_lowercase();
    match host.as_str() {
        "api.github.com" => {
            let prefix = format!("/repos/{REPO_OWNER}/{REPO_NAME}/");
            path.len() >= prefix.len() && path[..prefix.len()].eq_ignore_ascii_case(&prefix)
        }
        "github.com" => {
            let prefix = format!("/{REPO_OWNER}/{REPO_NAME}/");
            path.len() >= prefix.len() && path[..prefix.len()].eq_ignore_ascii_case(&prefix)
        }
        "objects.githubusercontent.com"
        | "release-assets.githubusercontent.com"
        | "github-releases.githubusercontent.com" => true,
        _ => false,
    }
}

pub fn resolve_redirect_url(base_url: &str, location: &str) -> Option<String> {
    let loc = location.trim();
    if loc.is_empty() || loc.starts_with("//") {
        return None;
    }
    let candidate = if loc.starts_with('/') {
        let (host, port, _) = split_https_url(base_url)?;
        if port == 443 {
            format!("https://{host}{loc}")
        } else {
            format!("https://{host}:{port}{loc}")
        }
    } else {
        loc.to_owned()
    };
    is_allowed_update_url(&candidate).then_some(candidate)
}

fn split_https_url(url: &str) -> Option<(String, u16, String)> {
    if !url
        .get(..8)
        .is_some_and(|p| p.eq_ignore_ascii_case("https://"))
    {
        return None;
    }
    let rest = &url[8..];
    if rest.bytes().any(|b| b.is_ascii_control() || b == b' ') {
        return None;
    }
    let (authority, path) = match rest.find('/') {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => (rest, "/"),
    };
    if authority.is_empty() || authority.contains(['@', '\\']) {
        return None;
    }
    let (host, port) = match authority.rsplit_once(':') {
        Some((h, p)) => (h, p.parse::<u16>().ok()?),
        None => (authority, 443),
    };
    if host.is_empty() {
        return None;
    }
    Some((host.to_string(), port, path.to_string()))
}

pub fn parse_sha256sums(text: &str) -> HashMap<String, String> {
    let mut map: HashMap<String, String> = HashMap::new();
    let mut conflicted: HashSet<String> = HashSet::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut parts = line.splitn(2, char::is_whitespace);
        let Some(hash) = parts.next() else {
            continue;
        };
        let Some(rest) = parts.next() else {
            continue;
        };
        let hash = hash.trim();
        let file = rest.trim().trim_start_matches('*');
        if hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()) && !file.is_empty() {
            let basename = Path::new(file)
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or(file);
            let key = basename.to_ascii_lowercase();
            let val = hash.to_ascii_lowercase();
            if conflicted.contains(&key) {
                continue;
            }
            if let Some(existing) = map.get(&key) {
                if existing != &val {
                    map.remove(&key);
                    conflicted.insert(key);
                }
            } else {
                map.insert(key, val);
            }
        }
    }
    map
}

pub fn verify_checksum_against_sums(
    asset_name: &str,
    actual_sha256: &str,
    sums_fetch: Option<(u32, &[u8])>,
    synthesized_from_redirect: bool,
) -> Result<bool, UpdateError> {
    let Some((status, bytes)) = sums_fetch else {
        return Ok(false);
    };
    if status == 404 && synthesized_from_redirect {
        return Ok(false);
    }
    if !(200..300).contains(&status) {
        return Err(UpdateError::ChecksumDownloadFailed { status });
    }
    let sums_text = String::from_utf8_lossy(bytes);
    let sums = parse_sha256sums(&sums_text);
    let expected = sums.get(&asset_name.to_ascii_lowercase()).ok_or_else(|| {
        UpdateError::ChecksumMissingEntry {
            asset: asset_name.to_owned(),
        }
    })?;
    if !actual_sha256.eq_ignore_ascii_case(expected) {
        return Err(UpdateError::ChecksumMismatch);
    }
    Ok(true)
}

// --- Native WinHTTP HTTPS client ---

#[cfg(target_os = "windows")]
struct HInternetGuard(*mut c_void);

#[cfg(target_os = "windows")]
impl Drop for HInternetGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let _ = WinHttpCloseHandle(self.0);
            }
        }
    }
}

#[cfg(target_os = "windows")]
fn winhttp_query_location(request: *mut c_void) -> Option<String> {
    let mut byte_len: u32 = 0;
    let _ = unsafe {
        WinHttpQueryHeaders(
            request,
            WINHTTP_QUERY_LOCATION,
            PCWSTR::null(),
            None,
            &mut byte_len,
            std::ptr::null_mut(),
        )
    };
    if byte_len == 0 || byte_len > 32 * 1024 {
        return None;
    }
    let mut buf = vec![0u16; (byte_len as usize).div_ceil(2) + 1];
    let mut out_bytes = (buf.len() * 2) as u32;
    if unsafe {
        WinHttpQueryHeaders(
            request,
            WINHTTP_QUERY_LOCATION,
            PCWSTR::null(),
            Some(buf.as_mut_ptr() as *mut c_void),
            &mut out_bytes,
            std::ptr::null_mut(),
        )
    }
    .is_ok()
    {
        let units = (out_bytes as usize / 2).min(buf.len());
        let loc = String::from_utf16_lossy(&buf[..units])
            .trim_end_matches('\0')
            .trim()
            .to_string();
        (!loc.is_empty()).then_some(loc)
    } else {
        None
    }
}

#[cfg(target_os = "windows")]
fn winhttp_query_content_length(request: *mut c_void) -> Option<u64> {
    let mut buf = [0u16; 64];
    let mut out_bytes = (buf.len() * 2) as u32;
    if unsafe {
        WinHttpQueryHeaders(
            request,
            WINHTTP_QUERY_CONTENT_LENGTH,
            PCWSTR::null(),
            Some(buf.as_mut_ptr() as *mut c_void),
            &mut out_bytes,
            std::ptr::null_mut(),
        )
    }
    .is_ok()
    {
        let units = (out_bytes as usize / 2).min(buf.len());
        String::from_utf16_lossy(&buf[..units])
            .trim_end_matches('\0')
            .trim()
            .parse::<u64>()
            .ok()
    } else {
        None
    }
}

#[cfg(target_os = "windows")]
struct WinHttpClient {
    // Field drop order is declaration order: close connect before session.
    connect: Option<(String, u16, Rc<HInternetGuard>)>,
    session: Rc<HInternetGuard>,
}

#[cfg(target_os = "windows")]
impl WinHttpClient {
    fn new(receive_timeout_ms: i32) -> Result<Self, UpdateError> {
        let agent = HSTRING::from(format!("Nib/{CURRENT_VERSION}"));
        let session = unsafe {
            WinHttpOpen(
                PCWSTR(agent.as_ptr()),
                WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
                PCWSTR::null(),
                PCWSTR::null(),
                0,
            )
        };
        if session.is_null() {
            return Err(UpdateError::Network("WinHttpOpen failed".into()));
        }
        let session = Rc::new(HInternetGuard(session));
        unsafe {
            let _ = WinHttpSetTimeouts(session.0, 8_000, 8_000, 15_000, receive_timeout_ms);
        }
        Ok(Self {
            session,
            connect: None,
        })
    }

    fn get_connect(&mut self, host: &str, port: u16) -> Result<Rc<HInternetGuard>, UpdateError> {
        if let Some((cached_host, cached_port, conn)) = self.connect.as_ref()
            && *cached_port == port
            && cached_host.eq_ignore_ascii_case(host)
        {
            return Ok(Rc::clone(conn));
        }
        let host_w = HSTRING::from(host);
        let connect = unsafe { WinHttpConnect(self.session.0, PCWSTR(host_w.as_ptr()), port, 0) };
        if connect.is_null() {
            return Err(UpdateError::Network("WinHttpConnect failed".into()));
        }
        let conn = Rc::new(HInternetGuard(connect));
        self.connect = Some((host.to_ascii_lowercase(), port, Rc::clone(&conn)));
        Ok(conn)
    }

    fn single_request(
        &mut self,
        verb_str: &str,
        url: &str,
        github_api_headers: bool,
    ) -> Result<WinHttpResponse, UpdateError> {
        if !is_allowed_update_url(url) {
            return Err(UpdateError::UntrustedUrl);
        }
        let (host, port, path) = split_https_url(url).ok_or(UpdateError::UntrustedUrl)?;
        let connect = self.get_connect(&host, port)?;

        let verb = HSTRING::from(verb_str);
        let path_w = HSTRING::from(&path);
        let request = unsafe {
            WinHttpOpenRequest(
                connect.0,
                PCWSTR(verb.as_ptr()),
                PCWSTR(path_w.as_ptr()),
                PCWSTR::null(),
                PCWSTR::null(),
                std::ptr::null(),
                WINHTTP_FLAG_SECURE,
            )
        };
        if request.is_null() {
            return Err(UpdateError::Network("WinHttpOpenRequest failed".into()));
        }
        let request = HInternetGuard(request);

        // Disable automatic redirects so every hop is validated against our HTTPS host allowlist.
        let disable_bytes = WINHTTP_DISABLE_REDIRECTS.to_ne_bytes();
        unsafe {
            WinHttpSetOption(
                Some(request.0),
                WINHTTP_OPTION_DISABLE_FEATURE,
                Some(&disable_bytes),
            )
        }
        .map_err(|_| UpdateError::Network("WinHttpSetOption(DISABLE_REDIRECTS) failed".into()))?;

        let send_api_headers = github_api_headers && host.eq_ignore_ascii_case("api.github.com");
        let headers_w: Option<Vec<u16>> = if send_api_headers {
            Some(
                "Accept: application/vnd.github+json\r\nX-GitHub-Api-Version: 2022-11-28\r\n"
                    .encode_utf16()
                    .collect(),
            )
        } else {
            None
        };

        if unsafe { WinHttpSendRequest(request.0, headers_w.as_deref(), None, 0, 0, 0) }.is_err() {
            return Err(UpdateError::Network("WinHttpSendRequest failed".into()));
        }
        if unsafe { WinHttpReceiveResponse(request.0, std::ptr::null_mut()) }.is_err() {
            return Err(UpdateError::Network("WinHttpReceiveResponse failed".into()));
        }

        let mut status_code: u32 = 0;
        let mut status_len: u32 = std::mem::size_of::<u32>() as u32;
        unsafe {
            WinHttpQueryHeaders(
                request.0,
                WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                PCWSTR::null(),
                Some(&mut status_code as *mut u32 as *mut c_void),
                &mut status_len,
                std::ptr::null_mut(),
            )
        }
        .map_err(|_| UpdateError::Network("WinHttpQueryHeaders(STATUS_CODE) failed".into()))?;

        let location = winhttp_query_location(request.0);
        let total_bytes = winhttp_query_content_length(request.0);
        Ok(WinHttpResponse {
            request,
            _connect: connect,
            _session: Rc::clone(&self.session),
            status: status_code,
            location,
            total_bytes,
        })
    }
}

#[cfg(target_os = "windows")]
struct WinHttpResponse {
    // Field drop order is declaration order: close request -> connect -> session.
    request: HInternetGuard,
    _connect: Rc<HInternetGuard>,
    _session: Rc<HInternetGuard>,
    status: u32,
    location: Option<String>,
    total_bytes: Option<u64>,
}

#[cfg(target_os = "windows")]
fn winhttp_head_redirect_location(url: &str) -> Result<(u32, Option<String>), UpdateError> {
    let mut client = WinHttpClient::new(20_000)?;
    let resp = client.single_request("HEAD", url, false)?;
    Ok((resp.status, resp.location))
}

#[cfg(target_os = "windows")]
fn winhttp_open_get_following_redirects(
    client: &mut WinHttpClient,
    url: &str,
    github_api_headers: bool,
) -> Result<WinHttpResponse, UpdateError> {
    let mut current_url = url.to_owned();
    for _ in 0..=MAX_REDIRECTS {
        let resp = client.single_request("GET", &current_url, github_api_headers)?;
        if matches!(resp.status, 301 | 302 | 303 | 307 | 308) {
            let Some(loc) = resp.location else {
                return Err(UpdateError::HttpStatus {
                    status: resp.status,
                });
            };
            current_url =
                resolve_redirect_url(&current_url, &loc).ok_or(UpdateError::UntrustedUrl)?;
            continue;
        }
        return Ok(resp);
    }
    Err(UpdateError::Network("too many redirects".into()))
}

#[cfg(target_os = "windows")]
fn winhttp_get_bytes(url: &str, github_api_headers: bool) -> Result<(u32, Vec<u8>), UpdateError> {
    let mut client = WinHttpClient::new(30_000)?;
    winhttp_get_bytes_with_client(&mut client, url, github_api_headers)
}

#[cfg(target_os = "windows")]
fn winhttp_get_bytes_with_client(
    client: &mut WinHttpClient,
    url: &str,
    github_api_headers: bool,
) -> Result<(u32, Vec<u8>), UpdateError> {
    let resp = winhttp_open_get_following_redirects(client, url, github_api_headers)?;
    let is_ok_status = (200..300).contains(&resp.status);
    if is_ok_status && resp.total_bytes.is_some_and(|n| n > MAX_JSON_BYTES as u64) {
        return Err(UpdateError::DownloadTooLarge);
    }
    let mut out = Vec::new();
    let mut buf = [0u8; 16 * 1024];
    loop {
        let mut available: u32 = 0;
        if unsafe { WinHttpQueryDataAvailable(resp.request.0, &mut available) }.is_err() {
            return Err(UpdateError::Network(
                "WinHttpQueryDataAvailable failed".into(),
            ));
        }
        if available == 0 {
            break;
        }
        let to_read = (available as usize).min(buf.len()) as u32;
        let mut read: u32 = 0;
        if unsafe {
            WinHttpReadData(
                resp.request.0,
                buf.as_mut_ptr() as *mut c_void,
                to_read,
                &mut read,
            )
        }
        .is_err()
        {
            return Err(UpdateError::Network("WinHttpReadData failed".into()));
        }
        if read == 0 {
            break;
        }
        if out.len() + read as usize > MAX_JSON_BYTES {
            if is_ok_status {
                return Err(UpdateError::DownloadTooLarge);
            }
            let remain = MAX_JSON_BYTES.saturating_sub(out.len());
            out.extend_from_slice(&buf[..remain]);
            break;
        }
        out.extend_from_slice(&buf[..read as usize]);
    }
    Ok((resp.status, out))
}

#[cfg(target_os = "windows")]
fn winhttp_download_file<F>(
    client: &mut WinHttpClient,
    url: &str,
    dest: &Path,
    on_progress: &mut F,
) -> Result<String, UpdateError>
where
    F: FnMut(u8),
{
    let resp = winhttp_open_get_following_redirects(client, url, false)?;
    if !(200..300).contains(&resp.status) {
        return Err(UpdateError::HttpStatus {
            status: resp.status,
        });
    }
    validate_download_total(resp.total_bytes)?;
    let raw_file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(dest)
        .map_err(|e| UpdateError::Io(e.to_string()))?;
    let mut file = BufWriter::with_capacity(128 * 1024, raw_file);
    let mut buf = vec![0u8; 128 * 1024];
    let mut hasher = Sha256::new();
    let mut written: u64 = 0;
    let mut last_pct: u8 = 0;
    loop {
        let mut available: u32 = 0;
        if unsafe { WinHttpQueryDataAvailable(resp.request.0, &mut available) }.is_err() {
            return Err(UpdateError::Network("download stream interrupted".into()));
        }
        if available == 0 {
            break;
        }
        let to_read = (available as usize).min(buf.len()) as u32;
        let mut read: u32 = 0;
        if unsafe {
            WinHttpReadData(
                resp.request.0,
                buf.as_mut_ptr() as *mut c_void,
                to_read,
                &mut read,
            )
        }
        .is_err()
        {
            return Err(UpdateError::Network("download read failed".into()));
        }
        if read == 0 {
            break;
        }
        written += read as u64;
        if written > MAX_DOWNLOAD_BYTES {
            return Err(UpdateError::DownloadTooLarge);
        }
        let chunk = &buf[..read as usize];
        hasher.update(chunk);
        file.write_all(chunk)
            .map_err(|e| UpdateError::Io(e.to_string()))?;
        if let Some(total) = resp.total_bytes
            && let Some(pct) = written.saturating_mul(99).checked_div(total)
        {
            let pct = pct.min(99) as u8;
            if pct > last_pct {
                last_pct = pct;
                on_progress(pct);
            }
        }
    }
    file.flush().map_err(|e| UpdateError::Io(e.to_string()))?;
    let inner = file
        .into_inner()
        .map_err(|e| UpdateError::Io(e.to_string()))?;
    inner
        .sync_all()
        .map_err(|e| UpdateError::Io(e.to_string()))?;
    validate_download_written(resp.total_bytes, written)?;
    Ok(hasher.finalize_hex())
}

// --- Pure-Rust SHA-256 (FIPS 180-4) ---

const SHA256_K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

struct Sha256 {
    state: [u32; 8],
    buffer: [u8; 64],
    buf_len: usize,
    total_bits: u64,
}

impl Sha256 {
    fn new() -> Self {
        Self {
            state: [
                0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
                0x5be0cd19,
            ],
            buffer: [0; 64],
            buf_len: 0,
            total_bits: 0,
        }
    }

    fn update(&mut self, mut data: &[u8]) {
        self.total_bits = self.total_bits.wrapping_add((data.len() as u64) * 8);
        if self.buf_len > 0 {
            let need = 64 - self.buf_len;
            let take = need.min(data.len());
            self.buffer[self.buf_len..self.buf_len + take].copy_from_slice(&data[..take]);
            self.buf_len += take;
            data = &data[take..];
            if self.buf_len == 64 {
                let block = self.buffer;
                self.compress(&block);
                self.buf_len = 0;
            }
        }
        while data.len() >= 64 {
            let mut block = [0u8; 64];
            block.copy_from_slice(&data[..64]);
            self.compress(&block);
            data = &data[64..];
        }
        if !data.is_empty() {
            self.buffer[..data.len()].copy_from_slice(data);
            self.buf_len = data.len();
        }
    }

    fn compress(&mut self, block: &[u8; 64]) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                block[i * 4],
                block[i * 4 + 1],
                block[i * 4 + 2],
                block[i * 4 + 3],
            ]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = self.state;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = h
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(SHA256_K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);

            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }
        self.state[0] = self.state[0].wrapping_add(a);
        self.state[1] = self.state[1].wrapping_add(b);
        self.state[2] = self.state[2].wrapping_add(c);
        self.state[3] = self.state[3].wrapping_add(d);
        self.state[4] = self.state[4].wrapping_add(e);
        self.state[5] = self.state[5].wrapping_add(f);
        self.state[6] = self.state[6].wrapping_add(g);
        self.state[7] = self.state[7].wrapping_add(h);
    }

    fn finalize_hex(mut self) -> String {
        let total_bits = self.total_bits;
        let pad_len = if self.buf_len < 56 {
            56 - self.buf_len
        } else {
            120 - self.buf_len
        };
        let mut tail = [0u8; 128];
        tail[0] = 0x80;
        tail[pad_len..pad_len + 8].copy_from_slice(&total_bits.to_be_bytes());
        self.update(&tail[..pad_len + 8]);

        let mut hex = String::with_capacity(64);
        for word in self.state {
            use std::fmt::Write as _;
            let _ = write!(&mut hex, "{word:08x}");
        }
        hex
    }
}

pub fn sha256_file(path: &Path) -> Result<String, UpdateError> {
    let mut file = File::open(path).map_err(|e| UpdateError::Io(e.to_string()))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file
            .read(&mut buf)
            .map_err(|e| UpdateError::Io(e.to_string()))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher.finalize_hex())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static TEST_SEQ: AtomicUsize = AtomicUsize::new(0);

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            let path = std::env::temp_dir().join(format!(
                "nib_updater_test_{tag}_{}_{}",
                std::process::id(),
                TEST_SEQ.fetch_add(1, Ordering::Relaxed)
            ));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn sha256_file_matches_fips_vectors() {
        let dir = TempDir::new("sha256");
        let empty = dir.0.join("empty.bin");
        fs::write(&empty, b"").unwrap();
        assert_eq!(
            sha256_file(&empty).unwrap(),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );

        let abc = dir.0.join("abc.bin");
        fs::write(&abc, b"abc").unwrap();
        assert_eq!(
            sha256_file(&abc).unwrap(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );

        let multi = dir.0.join("multi.bin");
        fs::write(
            &multi,
            b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq",
        )
        .unwrap();
        assert_eq!(
            sha256_file(&multi).unwrap(),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
    }

    #[test]
    fn compares_semver_versions_accurately() {
        assert_eq!(parse_semver("v0.2.4"), Some((0, 2, 4)));
        assert_eq!(parse_semver("V1.2"), Some((1, 2, 0)));
        assert_eq!(parse_semver("0.2.4-rc.1"), Some((0, 2, 4)));
        assert_eq!(parse_semver("not-a-version"), None);
        assert!(is_newer_version("0.2.3", "0.2.4"));
        assert!(is_newer_version("0.2.3", "v0.3.0"));
        assert!(is_newer_version("0.2.3", "0.2.10"));
        assert!(!is_newer_version("0.2.3", "v0.2.3"));
        assert!(!is_newer_version("0.2.3", "0.2.2"));
    }

    #[test]
    fn parses_github_release_json_and_selects_assets() {
        let json = r#"{
            "tag_name": "v0.2.4",
            "html_url": "https://github.com/yanxici/Nib/releases/tag/v0.2.4",
            "assets": [
                {
                    "name": "Nib-Setup-0.2.4.exe",
                    "browser_download_url": "https://github.com/yanxici/Nib/releases/download/v0.2.4/Nib-Setup-0.2.4.exe"
                },
                {
                    "name": "Nib-0.2.4-portable.zip",
                    "browser_download_url": "https://github.com/yanxici/Nib/releases/download/v0.2.4/Nib-0.2.4-portable.zip"
                },
                {
                    "name": "SHA256SUMS.txt",
                    "browser_download_url": "https://github.com/yanxici/Nib/releases/download/v0.2.4/SHA256SUMS.txt"
                }
            ]
        }"#;
        let release = parse_release_json(json).expect("release parsed");
        assert_eq!(release.version, "0.2.4");
        assert!(!release.synthesized_from_redirect);
        assert_eq!(release.assets.len(), 3);
        assert_eq!(
            select_release_asset(&release, false).unwrap().name,
            "Nib-Setup-0.2.4.exe"
        );
        assert_eq!(
            select_release_asset(&release, true).unwrap().name,
            "Nib-0.2.4-portable.zip"
        );
        assert!(parse_release_json(r#"{"tag_name":"draft"}"#).is_none());
    }

    #[test]
    fn parses_release_from_redirect_location() {
        let rel = parse_release_from_redirect("https://github.com/yanxici/Nib/releases/tag/v0.2.4")
            .expect("parsed redirect release");
        assert_eq!(rel.tag, "v0.2.4");
        assert_eq!(rel.version, "0.2.4");
        assert!(rel.synthesized_from_redirect);
        assert_eq!(
            select_release_asset(&rel, false).unwrap().name,
            "Nib-Setup-0.2.4.exe"
        );
        assert_eq!(
            select_release_asset(&rel, true).unwrap().name,
            "Nib-0.2.4-portable.zip"
        );
        assert!(rel.assets.iter().any(|a| a.name == "SHA256SUMS.txt"));
        assert!(parse_release_from_redirect("https://github.com/yanxici/Nib/releases").is_none());
    }

    #[test]
    fn enforces_url_allowlist_and_redirect_safety() {
        assert!(is_allowed_update_url(
            "https://api.github.com/repos/yanxici/Nib/releases/latest"
        ));
        assert!(is_allowed_update_url(
            "https://github.com/yanxici/Nib/releases/download/v0.2.4/Nib-Setup-0.2.4.exe"
        ));
        assert!(is_allowed_update_url(
            "https://objects.githubusercontent.com/github-production-release-asset/foo"
        ));
        assert!(is_allowed_update_url(
            "https://release-assets.githubusercontent.com/github-production-release-asset/foo"
        ));
        assert!(is_allowed_update_url(
            "https://github-releases.githubusercontent.com/foo"
        ));
        assert!(!is_allowed_update_url(
            "http://github.com/yanxici/Nib/releases/latest"
        ));
        assert!(!is_allowed_update_url(
            "https://evil.example.com/Nib-Setup-0.2.4.exe"
        ));
        assert!(!is_allowed_update_url(
            "https://github.com@evil.example.com/Nib-Setup-0.2.4.exe"
        ));

        let base = "https://github.com/yanxici/Nib/releases/download/v0.2.4/Nib-Setup-0.2.4.exe";
        assert_eq!(
            resolve_redirect_url(
                base,
                "https://release-assets.githubusercontent.com/asset?sig=1"
            )
            .as_deref(),
            Some("https://release-assets.githubusercontent.com/asset?sig=1")
        );
        assert_eq!(
            resolve_redirect_url(base, "/yanxici/Nib/releases/tag/v0.2.4").as_deref(),
            Some("https://github.com/yanxici/Nib/releases/tag/v0.2.4")
        );
        assert_eq!(
            resolve_redirect_url(base, "http://objects.githubusercontent.com/downgrade"),
            None
        );
        assert_eq!(
            resolve_redirect_url(base, "https://evil.example.com/payload.exe"),
            None
        );
        assert_eq!(
            resolve_redirect_url(base, "//evil.example.com/payload.exe"),
            None
        );
    }

    #[test]
    fn checksum_verification_handles_match_mismatch_missing_and_404() {
        let valid_hash = "2d011db546aab01fd3b611368ca3a3cc9d6fdc38a1e7b36ac9ca49e4fe2c6d45";
        let sums_body = format!(
            "{valid_hash}  Nib-Setup-0.2.4.exe\n\
             aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa *dist/Nib-0.2.4-portable.zip\n"
        );
        let sums = parse_sha256sums(&sums_body);
        assert_eq!(
            sums.get("nib-setup-0.2.4.exe").map(String::as_str),
            Some(valid_hash)
        );
        assert_eq!(
            sums.get("nib-0.2.4-portable.zip").map(String::as_str),
            Some("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")
        );

        assert_eq!(
            verify_checksum_against_sums(
                "Nib-Setup-0.2.4.exe",
                valid_hash,
                Some((200, sums_body.as_bytes())),
                true
            ),
            Ok(true)
        );
        assert_eq!(
            verify_checksum_against_sums(
                "Nib-Setup-0.2.4.exe",
                "0000000000000000000000000000000000000000000000000000000000000000",
                Some((200, sums_body.as_bytes())),
                true
            ),
            Err(UpdateError::ChecksumMismatch)
        );
        assert_eq!(
            verify_checksum_against_sums(
                "Nib-Other.exe",
                valid_hash,
                Some((200, sums_body.as_bytes())),
                true
            ),
            Err(UpdateError::ChecksumMissingEntry {
                asset: "Nib-Other.exe".into()
            })
        );
        assert_eq!(
            verify_checksum_against_sums("Nib-Setup-0.2.4.exe", valid_hash, Some((404, b"")), true),
            Ok(false)
        );
        assert_eq!(
            verify_checksum_against_sums(
                "Nib-Setup-0.2.4.exe",
                valid_hash,
                Some((404, b"")),
                false
            ),
            Err(UpdateError::ChecksumDownloadFailed { status: 404 })
        );
        assert_eq!(
            verify_checksum_against_sums("Nib-Setup-0.2.4.exe", valid_hash, None, false),
            Ok(false)
        );
    }

    #[test]
    fn detects_portable_install_via_nibdata_dir_or_legacy_portable_ini() {
        let installer_dir = TempDir::new("installer");
        assert!(!is_portable_install_dir(&installer_dir.0));

        let v2_portable = TempDir::new("v2_portable");
        fs::create_dir_all(v2_portable.0.join("NibData")).unwrap();
        assert!(is_portable_install_dir(&v2_portable.0));

        let v1_portable = TempDir::new("v1_portable");
        fs::write(v1_portable.0.join("portable.ini"), "portable=1\n").unwrap();
        assert!(is_portable_install_dir(&v1_portable.0));
    }

    #[test]
    fn installer_update_args_preselect_current_dir_without_silent_flags() {
        let target = Path::new(r"D:\Tools\Nib Editor");
        let args = installer_update_args(target);
        assert_eq!(args.len(), 2);
        assert_eq!(
            args[0],
            std::ffi::OsString::from(r"/DIR=D:\Tools\Nib Editor")
        );
        assert_eq!(args[1], std::ffi::OsString::from("/CLOSEAPPLICATIONS"));
        for arg in &args {
            let text = arg.to_string_lossy();
            assert_ne!(text, "/SILENT");
            assert_ne!(text, "/VERYSILENT");
        }
    }

    #[test]
    fn portable_update_script_is_pure_ascii_parameterized_without_embedded_paths() {
        let script = build_portable_update_script();
        assert!(
            script.is_ascii(),
            "PowerShell script must be pure ASCII so Windows PowerShell 5.1 never hits codepage mojibake"
        );
        assert!(script.contains("param("));
        assert!(script.contains("[int]$TargetPid"));
        assert!(script.contains("[string]$ZipPath"));
        assert!(script.contains("[string]$InstallDir"));
        assert!(script.contains("[string]$ExePath"));
        assert!(script.contains("'NibData'"));
        assert!(script.contains("'portable.ini'"));
        assert!(script.contains("Copy-Item"));
        assert!(script.contains("for ($attempt = 0;"));
    }

    #[test]
    fn validate_download_length_rejects_oversized_empty_and_truncated_bodies() {
        assert_eq!(validate_download_total(Some(1024)), Ok(()));
        assert_eq!(validate_download_total(None), Ok(()));
        assert_eq!(
            validate_download_total(Some(MAX_DOWNLOAD_BYTES + 1)),
            Err(UpdateError::DownloadTooLarge)
        );

        assert_eq!(validate_download_written(Some(100), 100), Ok(()));
        assert_eq!(validate_download_written(None, 1), Ok(()));
        assert!(matches!(
            validate_download_written(None, 0),
            Err(UpdateError::Network(_))
        ));
        assert!(matches!(
            validate_download_written(Some(100), 99),
            Err(UpdateError::Network(_))
        ));
        assert!(matches!(
            validate_download_written(Some(100), 101),
            Err(UpdateError::Network(_))
        ));
    }

    #[test]
    fn rejects_unsafe_asset_filenames_and_backslash_redirect_tags() {
        assert!(is_safe_asset_filename("Nib-Setup-0.2.4.exe"));
        assert!(is_safe_asset_filename("Nib-0.2.4-portable.zip"));
        assert!(!is_safe_asset_filename(""));
        assert!(!is_safe_asset_filename(".."));
        assert!(!is_safe_asset_filename(r"..\Nib-Setup-0.2.4.exe"));
        assert!(!is_safe_asset_filename("sub/Nib-Setup-0.2.4.exe"));
        assert!(!is_safe_asset_filename(r"C:\Temp\Nib-Setup-0.2.4.exe"));
        assert!(!is_safe_asset_filename("bad:name.exe"));

        assert!(
            parse_release_from_redirect(
                r"https://github.com/yanxici/Nib/releases/tag/v0.2.4-\..\..\evil"
            )
            .is_none()
        );
        assert!(
            parse_release_from_redirect(
                "https://github.com/yanxici/Nib/releases/tag/v0.2.4-beta.1"
            )
            .is_some()
        );
        assert!(
            parse_release_from_redirect(
                "https://github.com/yanxici/Nib/releases/tag/v0.2.4-beta%201"
            )
            .is_none()
        );
        assert!(
            parse_release_from_redirect(
                "https://github.com/yanxici/Nib/releases/tag/v0.2.4-bad tag"
            )
            .is_none()
        );
        assert!(
            parse_release_from_redirect("https://github.com/other/Nib/releases/tag/v0.2.4")
                .is_none()
        );
        assert!(
            parse_release_from_redirect(
                "https://github.com/yanxici/Nib/releases/tag/v0.2.4%2f..%2f..%2fevil"
            )
            .is_none()
        );
        assert!(
            parse_release_from_redirect(
                "https://github.com/yanxici/Nib/releases/tag/v0.2.4%5cevil"
            )
            .is_none()
        );
        assert!(
            parse_release_from_redirect("https://github.com/yanxici/Nib/releases/tag/v0.2.4%2E%2E")
                .is_none()
        );
    }

    #[test]
    fn enforces_url_port_repo_and_uppercase_scheme_plus_prerelease_and_dup_sums() {
        assert!(is_allowed_update_url(
            "HTTPS://api.github.com/repos/yanxici/Nib/releases/latest"
        ));
        assert!(!is_allowed_update_url(
            "https://github.com:8443/yanxici/Nib/releases/latest"
        ));
        assert!(!is_allowed_update_url(
            "https://github.com/other/repo/releases/latest"
        ));
        assert!(!is_allowed_update_url(
            "https://api.github.com/repos/other/repo/releases/latest"
        ));

        let bad_html = r#"{
            "tag_name": "v0.3.8",
            "html_url": "https://evil.example.com/phish",
            "assets": []
        }"#;
        let rel = parse_release_json(bad_html).unwrap();
        assert_eq!(rel.html_url, "https://github.com/yanxici/Nib/releases");

        assert!(is_newer_version("0.3.7-rc.1", "0.3.7"));
        assert!(is_newer_version("0.3.7-rc.1", "0.3.7-rc.2"));
        assert!(!is_newer_version("0.3.7", "0.3.7-rc.1"));
        assert!(!is_newer_version("0.3.7", "0.4.0-rc.1"));
        assert_eq!(parse_semver("vv0.3.7"), None);

        let conflict = format!(
            "{}  Nib-Setup-0.3.7.exe\n{}  sub/Nib-Setup-0.3.7.exe\n",
            "a".repeat(64),
            "b".repeat(64)
        );
        assert!(parse_sha256sums(&conflict).is_empty());
        assert_eq!(
            verify_checksum_against_sums(
                "Nib-Setup-0.3.7.exe",
                &"a".repeat(64),
                Some((200, conflict.as_bytes())),
                false
            ),
            Err(UpdateError::ChecksumMissingEntry {
                asset: "Nib-Setup-0.3.7.exe".into()
            })
        );
        let script = build_portable_update_script();
        assert!(script.contains("ZipFile]::OpenRead"));
        assert!(script.contains("Zip archive exceeds uncompressed size limit."));
        assert!(script.contains("did not exit in time."));
        assert!(script.contains("NibUpdateBackup_"));
        assert!(script.contains("$PSCommandPath"));
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn launch_prepared_update_rejects_unverified_or_tampered_sha_record() {
        let dir = create_unique_staging_dir().unwrap();
        let asset = dir.join("Nib-Setup-9.9.9.exe");
        fs::write(&asset, b"original").unwrap();
        let key = asset_hash_key(&asset);
        verified_asset_hashes()
            .lock()
            .unwrap()
            .insert(key.clone(), "0".repeat(64));
        let prepared = PreparedUpdate {
            version: "9.9.9".into(),
            asset_path: asset.clone(),
            portable: false,
            sha256_verified: true,
        };
        assert_eq!(
            launch_prepared_update(&prepared),
            Err(UpdateError::ChecksumMismatch)
        );
        verified_asset_hashes().lock().unwrap().remove(&key);
        let _ = fs::remove_file(&asset);
        let _ = fs::remove_dir(&dir);
    }
}
