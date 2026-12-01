//! Lightweight in-app self-updater backed by GitHub Releases + native WinHTTP.
//!
//! Zero third-party HTTP/TLS dependencies: `winhttp.dll` is delay-loaded so
//! cold start never loads network DLLs. No telemetry is ever sent; network
//! requests only hit GitHub Releases endpoints for `yanxici/Nib` when checking
//! or downloading an update.

use std::collections::HashMap;
use std::ffi::c_void;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Networking::WinHttp::{
    WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpQueryDataAvailable,
    WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest,
    WinHttpSetOption, WinHttpSetTimeouts, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
    WINHTTP_DISABLE_REDIRECTS, WINHTTP_FLAG_SECURE, WINHTTP_OPTION_DISABLE_FEATURE,
    WINHTTP_QUERY_CONTENT_LENGTH, WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_LOCATION,
    WINHTTP_QUERY_STATUS_CODE,
};

pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const REPO_OWNER: &str = "yanxici";
pub const REPO_NAME: &str = "Nib";

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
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

pub fn is_portable_install() -> bool {
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.join("portable.ini").is_file()))
        .unwrap_or(false)
}

pub fn check_latest_release() -> Result<CheckOutcome, String> {
    // Primary path: query GitHub's web `/releases/latest` redirect without
    // touching `api.github.com` (avoids the strict 60 req/hr unauthenticated
    // IP rate limit on shared/proxy networks).
    let latest_web_url = format!("https://github.com/{REPO_OWNER}/{REPO_NAME}/releases/latest");
    match winhttp_head_redirect_location(&latest_web_url) {
        Ok((301 | 302 | 303 | 307 | 308, Some(location))) => {
            if let Some(release) = parse_release_from_redirect(&location) {
                return if is_newer_version(CURRENT_VERSION, &release.version) {
                    Ok(CheckOutcome::Available(release))
                } else {
                    Ok(CheckOutcome::UpToDate {
                        latest: release.version,
                    })
                };
            }
            if location.trim_end_matches('/').ends_with("/releases") {
                return Ok(CheckOutcome::NoRelease);
            }
        }
        Ok((404, _)) => return Ok(CheckOutcome::NoRelease),
        Ok(_) => {}
        Err(err) => return Err(err),
    }

    // Fallback: GitHub REST API (used only if the web redirect format changed).
    let url = format!("https://api.github.com/repos/{REPO_OWNER}/{REPO_NAME}/releases/latest");
    let (status, body) = winhttp_get_bytes(&url, true)?;
    if status == 404 {
        return Ok(CheckOutcome::NoRelease);
    }
    if status == 403 || status == 429 {
        return Err("GitHub API 限流，请稍后再试".to_string());
    }
    if !(200..300).contains(&status) {
        return Err(format!("检查更新失败 (HTTP {status})"));
    }
    let text = String::from_utf8(body).map_err(|_| "更新信息不是有效 UTF-8".to_string())?;
    let release =
        parse_release_json(&text).ok_or_else(|| "无法解析 GitHub Release 信息".to_string())?;
    if is_newer_version(CURRENT_VERSION, &release.version) {
        Ok(CheckOutcome::Available(release))
    } else {
        Ok(CheckOutcome::UpToDate {
            latest: release.version,
        })
    }
}

pub fn parse_release_from_redirect(location: &str) -> Option<ReleaseInfo> {
    let clean = location.split(['?', '#']).next()?.trim_end_matches('/');
    let (_, tag) = clean.rsplit_once("/releases/tag/")?;
    if tag.is_empty() || tag.contains('/') {
        return None;
    }
    let version = tag.trim_start_matches(['v', 'V']).to_string();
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
    })
}

pub fn download_and_verify<F>(
    release: &ReleaseInfo,
    mut on_progress: F,
) -> Result<PreparedUpdate, String>
where
    F: FnMut(u8),
{
    let portable = is_portable_install();
    let asset = select_release_asset(release, portable).ok_or_else(|| {
        if portable {
            format!("发行版 v{} 缺少便携版压缩包资产", release.version)
        } else {
            format!("发行版 v{} 缺少安装包资产", release.version)
        }
    })?;
    if !is_allowed_update_url(&asset.download_url) {
        return Err("更新下载地址不在允许的 GitHub 域名列表内".to_string());
    }

    let update_dir = std::env::temp_dir().join("NibUpdate");
    fs::create_dir_all(&update_dir).map_err(|e| format!("创建临时更新目录失败: {e}"))?;
    let dest_path = update_dir.join(&asset.name);
    let partial_path = update_dir.join(format!("{}.part", asset.name));
    let _ = fs::remove_file(&partial_path);

    on_progress(0);
    winhttp_download_file(&asset.download_url, &partial_path, &mut on_progress)?;

    // Verify SHA-256 against SHA256SUMS.txt when published alongside the release.
    let mut sha256_verified = false;
    if let Some(sums_asset) = release
        .assets
        .iter()
        .find(|item| item.name.eq_ignore_ascii_case("SHA256SUMS.txt"))
    {
        if !is_allowed_update_url(&sums_asset.download_url) {
            let _ = fs::remove_file(&partial_path);
            return Err("校验文件地址不在允许的 GitHub 域名列表内".to_string());
        }
        let (status, bytes) = winhttp_get_bytes(&sums_asset.download_url, false)?;
        if !(200..300).contains(&status) {
            let _ = fs::remove_file(&partial_path);
            return Err(format!("下载 SHA256SUMS.txt 失败 (HTTP {status})"));
        }
        let sums_text = String::from_utf8_lossy(&bytes);
        let sums = parse_sha256sums(&sums_text);
        let expected = sums.get(&asset.name.to_ascii_lowercase()).ok_or_else(|| {
            let _ = fs::remove_file(&partial_path);
            format!("SHA256SUMS.txt 中缺少 {} 的校验值", asset.name)
        })?;
        let actual = sha256_file(&partial_path)?;
        if !actual.eq_ignore_ascii_case(expected) {
            let _ = fs::remove_file(&partial_path);
            return Err("更新包 SHA-256 校验失败，已中止安装".to_string());
        }
        sha256_verified = true;
    }

    let _ = fs::remove_file(&dest_path);
    fs::rename(&partial_path, &dest_path).map_err(|e| format!("落盘更新文件失败: {e}"))?;
    on_progress(100);

    Ok(PreparedUpdate {
        version: release.version.clone(),
        asset_path: dest_path,
        portable,
        sha256_verified,
    })
}

pub fn launch_prepared_update(prepared: &PreparedUpdate) -> Result<(), String> {
    if !prepared.portable {
        Command::new(&prepared.asset_path)
            .args(["/SILENT", "/CLOSEAPPLICATIONS"])
            .spawn()
            .map_err(|e| format!("启动安装程序失败: {e}"))?;
        return Ok(());
    }

    let current_exe = std::env::current_exe().map_err(|e| format!("无法获取当前程序路径: {e}"))?;
    let install_dir = current_exe
        .parent()
        .ok_or_else(|| "无法定位便携目录".to_string())?;
    let pid = std::process::id();
    let script_path = std::env::temp_dir()
        .join("NibUpdate")
        .join("apply_portable_update.ps1");
    let script = build_portable_update_script(pid, &prepared.asset_path, install_dir, &current_exe);
    fs::write(&script_path, script).map_err(|e| format!("写入便携更新脚本失败: {e}"))?;

    let shell = if Command::new("pwsh")
        .arg("-Version")
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .is_ok()
    {
        "pwsh"
    } else {
        "powershell"
    };

    Command::new(shell)
        .args([
            "-NoProfile",
            "-ExecutionPolicy",
            "Bypass",
            "-File",
            &script_path.to_string_lossy(),
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|e| format!("启动便携更新脚本失败: {e}"))?;
    Ok(())
}

fn build_portable_update_script(
    pid: u32,
    zip_path: &Path,
    install_dir: &Path,
    exe_path: &Path,
) -> String {
    let esc = |p: &Path| p.to_string_lossy().replace('\'', "''");
    format!(
        r#"$ErrorActionPreference = 'Stop'
$targetPid = {pid}
$zipPath = '{zip}'
$installDir = '{dir}'
$exePath = '{exe}'
$stageDir = Join-Path ([System.IO.Path]::GetTempPath()) ('NibUpdateStage_' + [guid]::NewGuid().ToString('N'))

for ($i = 0; $i -lt 120; $i++) {{
    if (-not (Get-Process -Id $targetPid -ErrorAction SilentlyContinue)) {{ break }}
    Start-Sleep -Milliseconds 250
}}

try {{
    New-Item -ItemType Directory -Force -Path $stageDir | Out-Null
    Expand-Archive -LiteralPath $zipPath -DestinationPath $stageDir -Force
    $payloadDir = $stageDir
    $subdirs = @(Get-ChildItem -LiteralPath $stageDir -Directory)
    if ($subdirs.Count -eq 1 -and (Test-Path -LiteralPath (Join-Path $subdirs[0].FullName 'Nib.exe'))) {{
        $payloadDir = $subdirs[0].FullName
    }}
    foreach ($item in Get-ChildItem -LiteralPath $payloadDir -Force) {{
        if ($item.Name -ieq 'portable.ini' -or $item.Name -ieq 'NibData') {{
            continue
        }}
        $dest = Join-Path $installDir $item.Name
        Copy-Item -LiteralPath $item.FullName -Destination $dest -Recurse -Force
    }}
    Start-Process -FilePath $exePath
}} finally {{
    Remove-Item -LiteralPath $stageDir -Recurse -Force -ErrorAction SilentlyContinue
    Remove-Item -LiteralPath $zipPath -Force -ErrorAction SilentlyContinue
}}
"#,
        pid = pid,
        zip = esc(zip_path),
        dir = esc(install_dir),
        exe = esc(exe_path),
    )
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

pub fn parse_semver(version: &str) -> Option<(u64, u64, u64)> {
    let clean = version.trim().trim_start_matches(['v', 'V']);
    let core = clean.split(['-', '+']).next()?;
    let mut parts = core.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    let patch = parts.next().unwrap_or("0").parse().ok()?;
    Some((major, minor, patch))
}

pub fn is_newer_version(current: &str, candidate: &str) -> bool {
    match (parse_semver(current), parse_semver(candidate)) {
        (Some(cur), Some(cand)) => cand > cur,
        _ => false,
    }
}

pub fn is_allowed_update_url(url: &str) -> bool {
    let Some((host, _port, _path)) = split_https_url(url) else {
        return false;
    };
    let host = host.to_ascii_lowercase();
    matches!(
        host.as_str(),
        "api.github.com"
            | "github.com"
            | "objects.githubusercontent.com"
            | "release-assets.githubusercontent.com"
    )
}

fn split_https_url(url: &str) -> Option<(String, u16, String)> {
    let rest = url.strip_prefix("https://")?;
    let (authority, path) = match rest.find('/') {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => (rest, "/"),
    };
    if authority.is_empty() || authority.contains('@') {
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
    let mut map = HashMap::new();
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
            map.insert(basename.to_ascii_lowercase(), hash.to_ascii_lowercase());
        }
    }
    map
}

pub fn parse_release_json(json: &str) -> Option<ReleaseInfo> {
    let tag = extract_top_level_string(json, "tag_name")?;
    let version = tag.trim().trim_start_matches(['v', 'V']).to_string();
    let html_url = extract_top_level_string(json, "html_url")
        .unwrap_or_else(|| format!("https://github.com/{REPO_OWNER}/{REPO_NAME}/releases"));
    let assets = extract_assets(json);
    Some(ReleaseInfo {
        tag,
        version,
        html_url,
        assets,
    })
}

fn extract_top_level_string(json: &str, target_key: &str) -> Option<String> {
    let bytes = json.as_bytes();
    let mut i = 0;
    let mut depth = 0usize;
    while i < bytes.len() {
        match bytes[i] {
            b'{' => {
                depth += 1;
                i += 1;
            }
            b'}' => {
                depth = depth.saturating_sub(1);
                i += 1;
            }
            b'[' => {
                depth += 1;
                i += 1;
            }
            b']' => {
                depth = depth.saturating_sub(1);
                i += 1;
            }
            b'"' => {
                let (s, next) = parse_json_string(json, i)?;
                i = next;
                if depth == 1 && s == target_key {
                    let colon = skip_ws(bytes, i);
                    if bytes.get(colon) == Some(&b':') {
                        let val_start = skip_ws(bytes, colon + 1);
                        if bytes.get(val_start) == Some(&b'"') {
                            let (val, _) = parse_json_string(json, val_start)?;
                            return Some(val);
                        }
                    }
                }
            }
            _ => i += 1,
        }
    }
    None
}

fn extract_assets(json: &str) -> Vec<ReleaseAsset> {
    let bytes = json.as_bytes();
    let mut i = 0;
    let mut depth = 0usize;
    let mut array_start = None;
    while i < bytes.len() {
        match bytes[i] {
            b'{' | b'[' => {
                depth += 1;
                i += 1;
            }
            b'}' | b']' => {
                depth = depth.saturating_sub(1);
                i += 1;
            }
            b'"' => {
                let Some((s, next)) = parse_json_string(json, i) else {
                    break;
                };
                i = next;
                if depth == 1 && s == "assets" {
                    let colon = skip_ws(bytes, i);
                    if bytes.get(colon) == Some(&b':') {
                        let start = skip_ws(bytes, colon + 1);
                        if bytes.get(start) == Some(&b'[') {
                            array_start = Some(start);
                            break;
                        }
                    }
                }
            }
            _ => i += 1,
        }
    }
    let Some(mut idx) = array_start else {
        return Vec::new();
    };
    idx += 1; // skip '['
    let mut assets = Vec::new();
    let mut obj_depth = 0usize;
    let mut obj_start = None;
    while idx < bytes.len() {
        match bytes[idx] {
            b'"' => {
                let Some((_, next)) = parse_json_string(json, idx) else {
                    break;
                };
                idx = next;
            }
            b'{' => {
                if obj_depth == 0 {
                    obj_start = Some(idx);
                }
                obj_depth += 1;
                idx += 1;
            }
            b'}' => {
                obj_depth = obj_depth.saturating_sub(1);
                idx += 1;
                if obj_depth == 0 {
                    if let Some(start) = obj_start.take() {
                        let slice = &json[start..idx];
                        if let (Some(name), Some(url)) = (
                            extract_top_level_string(slice, "name"),
                            extract_top_level_string(slice, "browser_download_url"),
                        ) {
                            assets.push(ReleaseAsset {
                                name,
                                download_url: url,
                            });
                        }
                    }
                }
            }
            b']' if obj_depth == 0 => break,
            _ => idx += 1,
        }
    }
    assets
}

fn skip_ws(bytes: &[u8], mut idx: usize) -> usize {
    while idx < bytes.len() && bytes[idx].is_ascii_whitespace() {
        idx += 1;
    }
    idx
}

fn parse_json_string(input: &str, start: usize) -> Option<(String, usize)> {
    let bytes = input.as_bytes();
    if bytes.get(start) != Some(&b'"') {
        return None;
    }
    let mut out = String::new();
    let mut i = start + 1;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'"' {
            return Some((out, i + 1));
        }
        if b == b'\\' {
            i += 1;
            let esc = *bytes.get(i)?;
            match esc {
                b'"' => out.push('"'),
                b'\\' => out.push('\\'),
                b'/' => out.push('/'),
                b'b' => out.push('\u{0008}'),
                b'f' => out.push('\u{000C}'),
                b'n' => out.push('\n'),
                b'r' => out.push('\r'),
                b't' => out.push('\t'),
                b'u' => {
                    let hex = input.get(i + 1..i + 5)?;
                    let code = u32::from_str_radix(hex, 16).ok()?;
                    if let Some(ch) = char::from_u32(code) {
                        out.push(ch);
                    }
                    i += 4;
                }
                other => out.push(other as char),
            }
            i += 1;
        } else {
            let ch = input[i..].chars().next()?;
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    None
}

// --- Native WinHTTP HTTPS client ---

struct HInternetGuard(*mut c_void);

impl Drop for HInternetGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let _ = WinHttpCloseHandle(self.0);
            }
        }
    }
}

fn winhttp_head_redirect_location(url: &str) -> Result<(u32, Option<String>), String> {
    if !is_allowed_update_url(url) {
        return Err("仅允许访问受信任的 GitHub HTTPS 地址".to_string());
    }
    let (host, port, path) = split_https_url(url).ok_or_else(|| "无效 HTTPS 地址".to_string())?;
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
        return Err("初始化 WinHTTP 会话失败".to_string());
    }
    let session = HInternetGuard(session);
    unsafe {
        let _ = WinHttpSetTimeouts(session.0, 8_000, 8_000, 15_000, 20_000);
    }

    let host_w = HSTRING::from(&host);
    let connect = unsafe { WinHttpConnect(session.0, PCWSTR(host_w.as_ptr()), port, 0) };
    if connect.is_null() {
        return Err("连接 GitHub 服务器失败".to_string());
    }
    let connect = HInternetGuard(connect);

    let verb = HSTRING::from("HEAD");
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
        return Err("创建 HTTPS 请求失败".to_string());
    }
    let request = HInternetGuard(request);

    let disable_bytes = WINHTTP_DISABLE_REDIRECTS.to_ne_bytes();
    unsafe {
        let _ = WinHttpSetOption(
            Some(request.0),
            WINHTTP_OPTION_DISABLE_FEATURE,
            Some(&disable_bytes),
        );
    }

    if unsafe { WinHttpSendRequest(request.0, None, None, 0, 0, 0) }.is_err() {
        return Err("网络请求发送失败，请检查网络连接".to_string());
    }
    if unsafe { WinHttpReceiveResponse(request.0, std::ptr::null_mut()) }.is_err() {
        return Err("接收服务器响应失败".to_string());
    }

    let mut status_code: u32 = 0;
    let mut status_len: u32 = std::mem::size_of::<u32>() as u32;
    unsafe {
        let _ = WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some(&mut status_code as *mut u32 as *mut c_void),
            &mut status_len,
            std::ptr::null_mut(),
        );
    }

    let mut loc_buf = [0u16; 1024];
    let mut loc_bytes = (loc_buf.len() * 2) as u32;
    let location = if unsafe {
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_LOCATION,
            PCWSTR::null(),
            Some(loc_buf.as_mut_ptr() as *mut c_void),
            &mut loc_bytes,
            std::ptr::null_mut(),
        )
    }
    .is_ok()
    {
        let units = (loc_bytes as usize / 2).min(loc_buf.len());
        Some(
            String::from_utf16_lossy(&loc_buf[..units])
                .trim()
                .to_string(),
        )
    } else {
        None
    };

    Ok((status_code, location))
}

fn winhttp_open_request(
    url: &str,
    github_api_headers: bool,
) -> Result<
    (
        HInternetGuard,
        HInternetGuard,
        HInternetGuard,
        u32,
        Option<u64>,
    ),
    String,
> {
    if !is_allowed_update_url(url) {
        return Err("仅允许访问受信任的 GitHub HTTPS 地址".to_string());
    }
    let (host, port, path) = split_https_url(url).ok_or_else(|| "无效 HTTPS 地址".to_string())?;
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
        return Err("初始化 WinHTTP 会话失败".to_string());
    }
    let session = HInternetGuard(session);
    unsafe {
        let _ = WinHttpSetTimeouts(session.0, 8_000, 8_000, 15_000, 30_000);
    }

    let host_w = HSTRING::from(&host);
    let connect = unsafe { WinHttpConnect(session.0, PCWSTR(host_w.as_ptr()), port, 0) };
    if connect.is_null() {
        return Err("连接 GitHub 服务器失败".to_string());
    }
    let connect = HInternetGuard(connect);

    let verb = HSTRING::from("GET");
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
        return Err("创建 HTTPS 请求失败".to_string());
    }
    let request = HInternetGuard(request);

    let headers_w: Option<Vec<u16>> = if github_api_headers {
        Some(
            "Accept: application/vnd.github+json\r\nX-GitHub-Api-Version: 2022-11-28\r\n"
                .encode_utf16()
                .collect(),
        )
    } else {
        None
    };
    let send_ok = unsafe { WinHttpSendRequest(request.0, headers_w.as_deref(), None, 0, 0, 0) };
    if send_ok.is_err() {
        return Err("网络请求发送失败，请检查网络连接".to_string());
    }
    if unsafe { WinHttpReceiveResponse(request.0, std::ptr::null_mut()) }.is_err() {
        return Err("接收服务器响应失败".to_string());
    }

    let mut status_code: u32 = 0;
    let mut status_len: u32 = std::mem::size_of::<u32>() as u32;
    unsafe {
        let _ = WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some(&mut status_code as *mut u32 as *mut c_void),
            &mut status_len,
            std::ptr::null_mut(),
        );
    }

    let mut content_len: u32 = 0;
    let mut len_size: u32 = std::mem::size_of::<u32>() as u32;
    let total_bytes = if unsafe {
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_CONTENT_LENGTH | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some(&mut content_len as *mut u32 as *mut c_void),
            &mut len_size,
            std::ptr::null_mut(),
        )
    }
    .is_ok()
    {
        Some(content_len as u64)
    } else {
        None
    };

    Ok((session, connect, request, status_code, total_bytes))
}

fn winhttp_get_bytes(url: &str, github_api_headers: bool) -> Result<(u32, Vec<u8>), String> {
    let (_session, _connect, request, status, _) = winhttp_open_request(url, github_api_headers)?;
    let mut out = Vec::new();
    let mut buf = [0u8; 16 * 1024];
    loop {
        let mut available: u32 = 0;
        if unsafe { WinHttpQueryDataAvailable(request.0, &mut available) }.is_err() {
            return Err("读取响应流失败".to_string());
        }
        if available == 0 {
            break;
        }
        let to_read = (available as usize).min(buf.len()) as u32;
        let mut read: u32 = 0;
        if unsafe {
            WinHttpReadData(
                request.0,
                buf.as_mut_ptr() as *mut c_void,
                to_read,
                &mut read,
            )
        }
        .is_err()
        {
            return Err("读取响应数据失败".to_string());
        }
        if read == 0 {
            break;
        }
        if out.len() + read as usize > MAX_JSON_BYTES {
            return Err("响应体积超过限制".to_string());
        }
        out.extend_from_slice(&buf[..read as usize]);
    }
    Ok((status, out))
}

fn winhttp_download_file<F>(url: &str, dest: &Path, on_progress: &mut F) -> Result<(), String>
where
    F: FnMut(u8),
{
    let (_session, _connect, request, status, total) = winhttp_open_request(url, false)?;
    if !(200..300).contains(&status) {
        return Err(format!("下载更新包失败 (HTTP {status})"));
    }
    let mut file = File::create(dest).map_err(|e| format!("创建临时文件失败: {e}"))?;
    let mut buf = [0u8; 32 * 1024];
    let mut written: u64 = 0;
    let mut last_pct: u8 = 0;
    loop {
        let mut available: u32 = 0;
        if unsafe { WinHttpQueryDataAvailable(request.0, &mut available) }.is_err() {
            return Err("下载流中断".to_string());
        }
        if available == 0 {
            break;
        }
        let to_read = (available as usize).min(buf.len()) as u32;
        let mut read: u32 = 0;
        if unsafe {
            WinHttpReadData(
                request.0,
                buf.as_mut_ptr() as *mut c_void,
                to_read,
                &mut read,
            )
        }
        .is_err()
        {
            return Err("读取下载数据失败".to_string());
        }
        if read == 0 {
            break;
        }
        written += read as u64;
        if written > MAX_DOWNLOAD_BYTES {
            return Err("更新包超过允许大小上限".to_string());
        }
        file.write_all(&buf[..read as usize])
            .map_err(|e| format!("写入更新包失败: {e}"))?;
        if let Some(total) = total {
            if let Some(pct) = written.saturating_mul(99).checked_div(total) {
                let pct = pct.min(99) as u8;
                if pct > last_pct {
                    last_pct = pct;
                    on_progress(pct);
                }
            }
        }
    }
    file.flush().map_err(|e| format!("刷新更新包失败: {e}"))?;
    Ok(())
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
        let mut pad = [0u8; 72];
        pad[0] = 0x80;
        let pad_len = if self.buf_len < 56 {
            56 - self.buf_len
        } else {
            120 - self.buf_len
        };
        let mut tail = Vec::with_capacity(pad_len + 8);
        tail.extend_from_slice(&pad[..pad_len]);
        tail.extend_from_slice(&total_bits.to_be_bytes());
        self.update(&tail);

        let mut hex = String::with_capacity(64);
        for word in self.state {
            use std::fmt::Write as _;
            let _ = write!(&mut hex, "{word:08x}");
        }
        hex
    }
}

#[cfg(test)]
fn sha256_bytes(data: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(data);
    hasher.finalize_hex()
}

pub fn sha256_file(path: &Path) -> Result<String, String> {
    let mut file = File::open(path).map_err(|e| format!("打开校验文件失败: {e}"))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file
            .read(&mut buf)
            .map_err(|e| format!("读取校验文件失败: {e}"))?;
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

    #[test]
    fn sha256_matches_fips_vectors() {
        assert_eq!(
            sha256_bytes(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_bytes(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            sha256_bytes(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
    }

    #[test]
    fn compares_semver_versions_accurately() {
        assert!(is_newer_version("0.1.0", "0.2.0"));
        assert!(is_newer_version("0.1.0", "v0.1.1"));
        assert!(is_newer_version("0.1.2", "0.1.10"));
        assert!(!is_newer_version("0.1.0", "v0.1.0"));
        assert!(!is_newer_version("0.2.0", "0.1.9"));
    }

    #[test]
    fn parses_github_release_json_and_selects_assets() {
        let json = r#"{
            "tag_name": "v0.2.0",
            "html_url": "https://github.com/yanxici/Nib/releases/tag/v0.2.0",
            "assets": [
                {
                    "name": "Nib-Setup-0.2.0.exe",
                    "browser_download_url": "https://github.com/yanxici/Nib/releases/download/v0.2.0/Nib-Setup-0.2.0.exe"
                },
                {
                    "name": "Nib-0.2.0-portable.zip",
                    "browser_download_url": "https://github.com/yanxici/Nib/releases/download/v0.2.0/Nib-0.2.0-portable.zip"
                },
                {
                    "name": "SHA256SUMS.txt",
                    "browser_download_url": "https://github.com/yanxici/Nib/releases/download/v0.2.0/SHA256SUMS.txt"
                }
            ]
        }"#;
        let release = parse_release_json(json).expect("release parsed");
        assert_eq!(release.version, "0.2.0");
        assert_eq!(release.assets.len(), 3);
        assert_eq!(
            select_release_asset(&release, false).unwrap().name,
            "Nib-Setup-0.2.0.exe"
        );
        assert_eq!(
            select_release_asset(&release, true).unwrap().name,
            "Nib-0.2.0-portable.zip"
        );
    }

    #[test]
    fn parses_release_from_redirect_location() {
        let rel = parse_release_from_redirect("https://github.com/yanxici/Nib/releases/tag/v0.1.1")
            .expect("parsed redirect release");
        assert_eq!(rel.tag, "v0.1.1");
        assert_eq!(rel.version, "0.1.1");
        assert_eq!(
            select_release_asset(&rel, false).unwrap().name,
            "Nib-Setup-0.1.1.exe"
        );
        assert_eq!(
            select_release_asset(&rel, true).unwrap().name,
            "Nib-0.1.1-portable.zip"
        );
        assert!(rel.assets.iter().any(|a| a.name == "SHA256SUMS.txt"));
        assert!(parse_release_from_redirect("https://github.com/yanxici/Nib/releases").is_none());
    }

    #[test]
    fn parses_sha256sums_and_enforces_url_allowlist() {
        let text = "\
            2d011db546aab01fd3b611368ca3a3cc9d6fdc38a1e7b36ac9ca49e4fe2c6d45  Nib-Setup-0.2.0.exe\n\
            aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa *dist/Nib-0.2.0-portable.zip\n";
        let sums = parse_sha256sums(text);
        assert_eq!(
            sums.get("nib-setup-0.2.0.exe").map(String::as_str),
            Some("2d011db546aab01fd3b611368ca3a3cc9d6fdc38a1e7b36ac9ca49e4fe2c6d45")
        );
        assert_eq!(
            sums.get("nib-0.2.0-portable.zip").map(String::as_str),
            Some("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")
        );

        assert!(is_allowed_update_url(
            "https://api.github.com/repos/yanxici/Nib/releases/latest"
        ));
        assert!(is_allowed_update_url(
            "https://github.com/yanxici/Nib/releases/download/v0.2.0/Nib-Setup-0.2.0.exe"
        ));
        assert!(is_allowed_update_url(
            "https://objects.githubusercontent.com/github-production-release-asset/foo"
        ));
        assert!(!is_allowed_update_url(
            "http://github.com/yanxici/Nib/releases/latest"
        ));
        assert!(!is_allowed_update_url(
            "https://evil.example.com/Nib-Setup-0.2.0.exe"
        ));
    }
}
