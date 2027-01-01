//! Windows shell integration: per-user "Open with Nib" / "Open with" context menu
//! entries (HKCU only, no admin required) and a single-instance named pipe relay
//! so opening files from Explorer reuses an existing Nib window's tabs.

use std::path::{Path, PathBuf};

pub const SHELL_MENU_SUBKEY: &str = r"Software\Classes\*\shell\Nib";
pub const OPEN_WITH_COMMAND_SUBKEY: &str =
    r"Software\Classes\Applications\Nib.exe\shell\open\command";

/// Build the command Explorer runs: quotes around `%1` keep paths with spaces intact.
pub fn context_menu_command_line(exe: &Path) -> String {
    format!("\"{}\" \"%1\"", exe.display())
}

pub fn is_shell_integration_installed(exe: &Path) -> bool {
    #[cfg(target_os = "windows")]
    {
        windows_impl::read_hkcu_string(r"Software\Classes\*\shell\Nib\command", None)
            .is_some_and(|cmd| cmd.eq_ignore_ascii_case(&context_menu_command_line(exe)))
            && windows_impl::read_hkcu_string(OPEN_WITH_COMMAND_SUBKEY, None)
                .is_some_and(|cmd| cmd.eq_ignore_ascii_case(&context_menu_command_line(exe)))
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = exe;
        false
    }
}

pub fn install_shell_integration(exe: &Path) -> anyhow::Result<()> {
    #[cfg(target_os = "windows")]
    {
        let menu_cmd = context_menu_command_line(exe);
        windows_impl::write_hkcu_string(SHELL_MENU_SUBKEY, None, "用 Nib 打开")?;
        windows_impl::write_hkcu_string(
            SHELL_MENU_SUBKEY,
            Some("Icon"),
            &format!("\"{}\",0", exe.display()),
        )?;
        windows_impl::write_hkcu_string(r"Software\Classes\*\shell\Nib\command", None, &menu_cmd)?;

        // Register under Applications\Nib.exe so Win11 "Open with" lists Nib
        // without hijacking the user's default file association.
        windows_impl::write_hkcu_string(
            r"Software\Classes\Applications\Nib.exe",
            Some("FriendlyAppName"),
            "Nib",
        )?;
        windows_impl::write_hkcu_string(OPEN_WITH_COMMAND_SUBKEY, None, &menu_cmd)?;
        for ext in [
            ".txt",
            ".log",
            ".md",
            ".markdown",
            ".text",
            ".ini",
            ".cfg",
            ".conf",
            ".toml",
            ".yaml",
            ".yml",
            ".json",
            ".xml",
            ".csv",
            ".tsv",
            ".html",
            ".css",
            ".js",
            ".ts",
            ".py",
            ".rs",
            ".bat",
            ".cmd",
            ".ps1",
            ".sh",
        ] {
            windows_impl::write_hkcu_string(
                r"Software\Classes\Applications\Nib.exe\SupportedTypes",
                Some(ext),
                "",
            )?;
        }
        Ok(())
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = exe;
        anyhow::bail!("shell integration is only supported on Windows")
    }
}

pub fn uninstall_shell_integration() -> anyhow::Result<()> {
    #[cfg(target_os = "windows")]
    {
        windows_impl::delete_hkcu_tree(r"Software\Classes\*\shell\Nib")?;
        windows_impl::delete_hkcu_tree(r"Software\Classes\Applications\Nib.exe")?;
        Ok(())
    }
    #[cfg(not(target_os = "windows"))]
    {
        Ok(())
    }
}

const MAX_RELAY_PAYLOAD_BYTES: usize = 256 * 1024;

/// Encode a list of paths into length-prefixed UTF-8 lines.
/// Returns an empty vector if the encoded payload exceeds 256 KiB.
pub fn encode_relay_payload(paths: &[PathBuf]) -> Vec<u8> {
    let joined = paths
        .iter()
        .map(|p| p.to_string_lossy().replace(['\r', '\n'], ""))
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("\n");
    let bytes = joined.into_bytes();
    if bytes.len() > MAX_RELAY_PAYLOAD_BYTES {
        return Vec::new();
    }
    let mut out = Vec::with_capacity(4 + bytes.len());
    out.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
    out.extend_from_slice(&bytes);
    out
}

/// Decode a relay payload. Rejects payloads above 256 KiB to bound memory use.
pub fn decode_relay_payload(buf: &[u8]) -> Option<Vec<PathBuf>> {
    if buf.len() < 4 || buf.len() > 256 * 1024 + 4 {
        return None;
    }
    let len = u32::from_le_bytes([buf[0], buf[1], buf[2], buf[3]]) as usize;
    if buf.len() != 4 + len {
        return None;
    }
    let text = std::str::from_utf8(&buf[4..]).ok()?;
    if text.is_empty() {
        return Some(Vec::new());
    }
    Some(text.lines().map(PathBuf::from).collect())
}

#[cfg(target_os = "windows")]
pub fn local_timestamp_now() -> String {
    use windows::Win32::Foundation::SYSTEMTIME;
    use windows::Win32::System::SystemInformation::GetLocalTime;
    unsafe {
        let t: SYSTEMTIME = GetLocalTime();
        crate::editor_text::format_timestamp_local(
            t.wHour as u32,
            t.wMinute as u32,
            t.wYear as u32,
            t.wMonth as u32,
            t.wDay as u32,
        )
    }
}

#[cfg(not(target_os = "windows"))]
pub fn local_timestamp_now() -> String {
    crate::editor_text::format_timestamp_local(12, 0, 2026, 1, 1)
}

#[cfg(target_os = "windows")]
pub fn start_single_instance_server<F>(on_paths: F)
where
    F: Fn(Vec<PathBuf>) + Send + Sync + 'static,
{
    windows_impl::start_single_instance_server(on_paths)
}

#[cfg(not(target_os = "windows"))]
pub fn start_single_instance_server<F>(_on_paths: F)
where
    F: Fn(Vec<PathBuf>) + Send + Sync + 'static,
{
}

#[cfg(target_os = "windows")]
pub fn forward_paths_to_running_instance(paths: &[PathBuf]) -> bool {
    windows_impl::forward_paths_to_running_instance(paths)
}

#[cfg(not(target_os = "windows"))]
pub fn forward_paths_to_running_instance(_paths: &[PathBuf]) -> bool {
    false
}

#[cfg(target_os = "windows")]
mod windows_impl {
    use std::mem::size_of;
    use std::path::PathBuf;
    use std::sync::{Arc, OnceLock};

    use windows::Win32::Foundation::{
        CloseHandle, ERROR_FILE_NOT_FOUND, ERROR_PIPE_BUSY, ERROR_PIPE_CONNECTED, GENERIC_READ,
        GENERIC_WRITE, HANDLE, HLOCAL, LocalFree,
    };
    use windows::Win32::Security::Authorization::{
        ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
        SDDL_REVISION_1,
    };
    use windows::Win32::Security::{
        GetTokenInformation, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER,
        TokenUser,
    };
    use windows::Win32::Storage::FileSystem::{
        CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_MODE, FlushFileBuffers, OPEN_EXISTING,
        PIPE_ACCESS_DUPLEX, ReadFile, SYNCHRONIZE, WriteFile,
    };
    use windows::Win32::System::Pipes::{
        ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_REJECT_REMOTE_CLIENTS,
        PIPE_TYPE_BYTE, PIPE_WAIT, WaitNamedPipeW,
    };
    use windows::Win32::System::Registry::{
        HKEY, HKEY_CURRENT_USER, KEY_READ, KEY_WRITE, REG_EXPAND_SZ, REG_OPTION_NON_VOLATILE,
        REG_SZ, REG_VALUE_TYPE, RegCloseKey, RegCreateKeyExW, RegDeleteTreeW, RegOpenKeyExW,
        RegQueryValueExW, RegSetValueExW,
    };
    use windows::Win32::System::Threading::{
        CreateMutexW, GetCurrentProcess, OpenProcessToken, SYNCHRONIZATION_ACCESS_RIGHTS,
    };
    use windows::core::{PCWSTR, PWSTR};

    struct HandleGuard(HANDLE);
    impl Drop for HandleGuard {
        fn drop(&mut self) {
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }

    struct HKeyGuard(HKEY);
    impl Drop for HKeyGuard {
        fn drop(&mut self) {
            unsafe {
                let _ = RegCloseKey(self.0);
            }
        }
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    pub(super) fn write_hkcu_string(
        subkey: &str,
        value_name: Option<&str>,
        value: &str,
    ) -> anyhow::Result<()> {
        let sub_w = wide(subkey);
        let mut hkey = HKEY::default();
        let rc = unsafe {
            RegCreateKeyExW(
                HKEY_CURRENT_USER,
                PCWSTR(sub_w.as_ptr()),
                None,
                PCWSTR::null(),
                REG_OPTION_NON_VOLATILE,
                KEY_WRITE,
                None,
                &mut hkey,
                None,
            )
        };
        if rc.0 != 0 {
            anyhow::bail!("RegCreateKeyExW({subkey}) failed with {}", rc.0);
        }
        let key_guard = HKeyGuard(hkey);
        let name_w = value_name.map(wide);
        let name_ptr = name_w
            .as_ref()
            .map(|v| PCWSTR(v.as_ptr()))
            .unwrap_or(PCWSTR::null());
        let data_w = wide(value);
        let bytes =
            unsafe { std::slice::from_raw_parts(data_w.as_ptr() as *const u8, data_w.len() * 2) };
        let rc = unsafe { RegSetValueExW(key_guard.0, name_ptr, None, REG_SZ, Some(bytes)) };
        if rc.0 != 0 {
            anyhow::bail!("RegSetValueExW({subkey}) failed with {}", rc.0);
        }
        Ok(())
    }

    pub(super) fn read_hkcu_string(subkey: &str, value_name: Option<&str>) -> Option<String> {
        unsafe {
            let sub_w = wide(subkey);
            let mut hkey = HKEY::default();
            let rc = RegOpenKeyExW(
                HKEY_CURRENT_USER,
                PCWSTR(sub_w.as_ptr()),
                None,
                KEY_READ,
                &mut hkey,
            );
            if rc.0 != 0 {
                return None;
            }
            let key_guard = HKeyGuard(hkey);
            let name_w = value_name.map(wide);
            let name_ptr = name_w
                .as_ref()
                .map(|v| PCWSTR(v.as_ptr()))
                .unwrap_or(PCWSTR::null());
            let mut ty = REG_VALUE_TYPE(0);
            let mut size = 0u32;
            let rc = RegQueryValueExW(
                key_guard.0,
                name_ptr,
                None,
                Some(&mut ty),
                None,
                Some(&mut size),
            );
            if rc.0 != 0
                || (ty != REG_SZ && ty != REG_EXPAND_SZ)
                || size < 2
                || !size.is_multiple_of(2)
            {
                return None;
            }
            let mut buf = vec![0u16; (size / 2) as usize];
            let rc = RegQueryValueExW(
                key_guard.0,
                name_ptr,
                None,
                Some(&mut ty),
                Some(buf.as_mut_ptr() as *mut u8),
                Some(&mut size),
            );
            if rc.0 != 0 || (ty != REG_SZ && ty != REG_EXPAND_SZ) {
                return None;
            }
            Some(
                String::from_utf16_lossy(&buf)
                    .trim_end_matches('\0')
                    .to_owned(),
            )
        }
    }

    pub(super) fn delete_hkcu_tree(subkey: &str) -> anyhow::Result<()> {
        let sub_w = wide(subkey);
        let rc = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, PCWSTR(sub_w.as_ptr())) };
        if rc.0 != 0 && rc.0 != ERROR_FILE_NOT_FOUND.0 {
            anyhow::bail!("RegDeleteTreeW({subkey}) failed with {}", rc.0);
        }
        Ok(())
    }

    struct ImmutableSd(*mut std::ffi::c_void);
    // SAFETY: The self-relative SECURITY_DESCRIPTOR allocated by
    // ConvertStringSecurityDescriptorToSecurityDescriptorW is never mutated
    // or freed for the lifetime of the process.
    unsafe impl Send for ImmutableSd {}
    unsafe impl Sync for ImmutableSd {}

    fn query_current_user_sid_string() -> anyhow::Result<String> {
        unsafe {
            let mut token = HANDLE::default();
            OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token)?;
            let token_guard = HandleGuard(token);
            let mut needed = 0u32;
            let _ = GetTokenInformation(token_guard.0, TokenUser, None, 0, &mut needed);
            if needed == 0 {
                anyhow::bail!("GetTokenInformation size query failed");
            }
            let mut buf = vec![0u8; needed as usize];
            GetTokenInformation(
                token_guard.0,
                TokenUser,
                Some(buf.as_mut_ptr() as *mut _),
                needed,
                &mut needed,
            )?;
            let token_user: &TOKEN_USER = &*(buf.as_ptr() as *const TOKEN_USER);
            let mut sid_str = PWSTR::null();
            ConvertSidToStringSidW(token_user.User.Sid, &mut sid_str)?;
            let s = sid_str.to_string()?;
            let _ = LocalFree(Some(HLOCAL(sid_str.0 as *mut _)));
            Ok(s)
        }
    }

    fn current_user_sid_string() -> anyhow::Result<&'static str> {
        static USER_SID: OnceLock<Option<String>> = OnceLock::new();
        USER_SID
            .get_or_init(|| query_current_user_sid_string().ok())
            .as_deref()
            .ok_or_else(|| anyhow::anyhow!("failed to query current user SID"))
    }

    fn user_only_security_descriptor() -> anyhow::Result<*mut std::ffi::c_void> {
        static USER_SD: OnceLock<Option<ImmutableSd>> = OnceLock::new();
        let entry = USER_SD.get_or_init(|| unsafe {
            let sid = current_user_sid_string().ok()?;
            let sddl = wide(&format!("D:P(A;;GA;;;{sid})"));
            let mut sd: PSECURITY_DESCRIPTOR = PSECURITY_DESCRIPTOR::default();
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                PCWSTR(sddl.as_ptr()),
                SDDL_REVISION_1,
                &mut sd,
                None,
            )
            .ok()?;
            Some(ImmutableSd(sd.0))
        });
        entry.as_ref().map(|sd| sd.0).ok_or_else(|| {
            anyhow::anyhow!("ConvertStringSecurityDescriptorToSecurityDescriptorW failed")
        })
    }

    fn pipe_full_path() -> String {
        let sid = current_user_sid_string().unwrap_or("fallback");
        format!(r"\\.\pipe\Nib.SingleInstance.{sid}")
    }

    fn create_user_only_pipe(pipe_path: &str) -> anyhow::Result<HANDLE> {
        unsafe {
            let sd_ptr = user_only_security_descriptor()?;
            let sa = SECURITY_ATTRIBUTES {
                nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
                lpSecurityDescriptor: sd_ptr,
                bInheritHandle: false.into(),
            };
            let path_w = wide(pipe_path);
            let handle = CreateNamedPipeW(
                PCWSTR(path_w.as_ptr()),
                PIPE_ACCESS_DUPLEX,
                PIPE_TYPE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                4,
                8192,
                65536,
                1000,
                Some(&sa),
            );
            if handle.is_invalid() {
                anyhow::bail!("CreateNamedPipeW failed");
            }
            Ok(handle)
        }
    }

    pub fn start_single_instance_server<F>(on_paths: F)
    where
        F: Fn(Vec<PathBuf>) + Send + Sync + 'static,
    {
        start_ipc_server_with_identity(pipe_full_path(), true, on_paths);
    }

    pub(super) fn start_ipc_server_with_identity<F>(
        pipe_path: String,
        enforce_mutex: bool,
        on_paths: F,
    ) where
        F: Fn(Vec<PathBuf>) + Send + Sync + 'static,
    {
        let callback = Arc::new(on_paths);
        std::thread::Builder::new()
            .name("nib-ipc-server".into())
            .spawn(move || {
                if !enforce_mutex {
                    run_pipe_accept_loop(pipe_path, callback);
                    return;
                }
                let sid = match current_user_sid_string() {
                    Ok(s) => s,
                    Err(_) => return,
                };
                let mutex_name = wide(&format!("Local\\Nib.SingleInstance.Mutex.{sid}"));
                let mutex = unsafe { CreateMutexW(None, true, PCWSTR(mutex_name.as_ptr())) };
                let Ok(mutex) = mutex else { return };
                if unsafe { windows::Win32::Foundation::GetLastError() }.0
                    == windows::Win32::Foundation::ERROR_ALREADY_EXISTS.0
                {
                    unsafe {
                        let _ = CloseHandle(mutex);
                    }
                    return;
                }
                // Keep the named mutex handle alive for the lifetime of this thread.
                let _mutex_guard = HandleGuard(mutex);
                run_pipe_accept_loop(pipe_path, callback);
            })
            .ok();
    }

    fn run_pipe_accept_loop<F>(pipe_path: String, callback: Arc<F>)
    where
        F: Fn(Vec<PathBuf>) + Send + Sync + 'static,
    {
        loop {
            let handle = match create_user_only_pipe(&pipe_path) {
                Ok(h) => h,
                Err(_) => {
                    std::thread::sleep(std::time::Duration::from_millis(500));
                    continue;
                }
            };
            let h = HandleGuard(handle);
            // Reuse the resident pipe instance across connections to eliminate close/recreate gaps.
            loop {
                let connected = unsafe { ConnectNamedPipe(h.0, None) };
                if connected.is_err() {
                    let err = unsafe { windows::Win32::Foundation::GetLastError() };
                    if err != ERROR_PIPE_CONNECTED {
                        unsafe {
                            let _ = DisconnectNamedPipe(h.0);
                        }
                        break;
                    }
                }
                let mut payload = Vec::new();
                let mut tmp = [0u8; 8192];
                let mut expected: Option<usize> = None;
                loop {
                    let mut read = 0u32;
                    let r = unsafe { ReadFile(h.0, Some(&mut tmp), Some(&mut read), None) };
                    if r.is_err() || read == 0 {
                        break;
                    }
                    payload.extend_from_slice(&tmp[..read as usize]);
                    if expected.is_none() && payload.len() >= 4 {
                        expected = Some(u32::from_le_bytes([
                            payload[0], payload[1], payload[2], payload[3],
                        ]) as usize);
                        if expected.unwrap() > super::MAX_RELAY_PAYLOAD_BYTES {
                            payload.clear();
                            break;
                        }
                    }
                    if let Some(len) = expected
                        && payload.len() >= 4 + len
                    {
                        payload.truncate(4 + len);
                        break;
                    }
                    if payload.len() >= super::MAX_RELAY_PAYLOAD_BYTES + 4 {
                        payload.clear();
                        break;
                    }
                }
                // Signal the client we finished reading so its ack never hangs.
                let dummy = [1u8];
                let mut written = 0u32;
                unsafe {
                    let _ = WriteFile(h.0, Some(&dummy), Some(&mut written), None);
                    let _ = FlushFileBuffers(h.0);
                    let _ = DisconnectNamedPipe(h.0);
                }
                if let Some(paths) = super::decode_relay_payload(&payload)
                    && !paths.is_empty()
                {
                    callback(paths);
                }
            }
        }
    }

    pub fn forward_paths_to_running_instance(paths: &[PathBuf]) -> bool {
        forward_paths_to_named_pipe(&pipe_full_path(), true, paths)
    }

    pub(super) fn forward_paths_to_named_pipe(
        pipe_full_path: &str,
        check_mutex: bool,
        paths: &[PathBuf],
    ) -> bool {
        if paths.is_empty() {
            return false;
        }
        let pipe_w = wide(pipe_full_path);
        unsafe {
            let sid = match current_user_sid_string() {
                Ok(s) => s,
                Err(_) => return false,
            };
            let mutex_name = wide(&format!("Local\\Nib.SingleInstance.Mutex.{sid}"));
            if check_mutex {
                if let Ok(existing_mutex) = windows::Win32::System::Threading::OpenMutexW(
                    SYNCHRONIZATION_ACCESS_RIGHTS(SYNCHRONIZE.0),
                    false,
                    PCWSTR(mutex_name.as_ptr()),
                ) {
                    let _ = CloseHandle(existing_mutex);
                } else {
                    return false;
                }
            }

            let deadline = std::time::Instant::now() + std::time::Duration::from_millis(2500);
            let handle = loop {
                match CreateFileW(
                    PCWSTR(pipe_w.as_ptr()),
                    GENERIC_READ.0 | GENERIC_WRITE.0,
                    FILE_SHARE_MODE(0),
                    None,
                    OPEN_EXISTING,
                    FILE_ATTRIBUTE_NORMAL,
                    None,
                ) {
                    Ok(h) => break h,
                    Err(_) => {
                        let err = windows::Win32::Foundation::GetLastError();
                        let now = std::time::Instant::now();
                        if now >= deadline
                            || (err != ERROR_PIPE_BUSY && err != ERROR_FILE_NOT_FOUND)
                        {
                            return false;
                        }
                        let wait_ms = deadline
                            .saturating_duration_since(now)
                            .as_millis()
                            .clamp(20, 500) as u32;
                        if err == ERROR_PIPE_BUSY {
                            let _ = WaitNamedPipeW(PCWSTR(pipe_w.as_ptr()), wait_ms);
                        } else {
                            std::thread::sleep(std::time::Duration::from_millis(10));
                        }
                    }
                }
            };
            let h = HandleGuard(handle);
            let payload = super::encode_relay_payload(paths);
            if payload.is_empty() {
                return false;
            }
            let mut offset = 0usize;
            while offset < payload.len() {
                let mut written = 0u32;
                if WriteFile(h.0, Some(&payload[offset..]), Some(&mut written), None).is_err()
                    || written == 0
                {
                    return false;
                }
                offset += written as usize;
            }
            let _ = FlushFileBuffers(h.0);
            let mut ack = [0u8; 1];
            let mut read = 0u32;
            ReadFile(h.0, Some(&mut ack), Some(&mut read), None).is_ok() && read == 1
        }
    }
}

#[cfg(test)]
mod windows_ipc_tests {
    use std::path::PathBuf;
    use std::sync::mpsc;
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    #[test]
    fn named_pipe_relay_delivers_unicode_paths_to_listener() {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let pipe_name = format!(
            r"\\.\pipe\Nib.SingleInstance.Test.{}.{}",
            std::process::id(),
            stamp
        );
        let (tx, rx) = mpsc::channel::<Vec<PathBuf>>();
        super::windows_impl::start_ipc_server_with_identity(pipe_name.clone(), false, move |p| {
            let _ = tx.send(p);
        });
        std::thread::sleep(Duration::from_millis(150));

        let expected = vec![
            PathBuf::from(r"D:\测试 目录\日志文件.txt"),
            PathBuf::from(r"D:\notes\chapter 2.md"),
        ];
        assert!(super::windows_impl::forward_paths_to_named_pipe(
            &pipe_name, false, &expected
        ));
        let received = rx
            .recv_timeout(Duration::from_secs(5))
            .expect("ipc timeout");
        assert_eq!(received, expected);
    }

    #[test]
    fn named_pipe_relay_handles_concurrent_burst() {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let pipe_name = format!(
            r"\\.\pipe\Nib.SingleInstance.Burst.{}.{}",
            std::process::id(),
            stamp
        );
        let (tx, rx) = mpsc::channel::<Vec<PathBuf>>();
        super::windows_impl::start_ipc_server_with_identity(pipe_name.clone(), false, move |p| {
            let _ = tx.send(p);
        });
        std::thread::sleep(Duration::from_millis(150));

        let n = 6;
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(n));
        let mut handles = Vec::new();
        for i in 0..n {
            let pipe = pipe_name.clone();
            let b = barrier.clone();
            handles.push(std::thread::spawn(move || {
                let p = vec![PathBuf::from(format!(r"D:\burst\文件_{i}.md"))];
                b.wait();
                super::windows_impl::forward_paths_to_named_pipe(&pipe, false, &p)
            }));
        }
        for h in handles {
            assert!(h.join().unwrap(), "concurrent relay client failed");
        }
        let mut got = Vec::new();
        for _ in 0..n {
            got.extend(
                rx.recv_timeout(Duration::from_secs(5))
                    .expect("burst timeout"),
            );
        }
        got.sort();
        let mut expected: Vec<PathBuf> = (0..n)
            .map(|i| PathBuf::from(format!(r"D:\burst\文件_{i}.md")))
            .collect();
        expected.sort();
        assert_eq!(got, expected);
    }
}
