use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NameError {
    Empty,
    ContainsSeparator,
    DotSegment,
    InvalidChars,
    ReservedWindowsName,
}

/// Validates a single file or directory name (not a full path).
pub fn validate_entry_name(name: &str) -> std::result::Result<(), NameError> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err(NameError::Empty);
    }
    if trimmed == "." || trimmed == ".." {
        return Err(NameError::DotSegment);
    }
    if trimmed.contains('/') || trimmed.contains('\\') {
        return Err(NameError::ContainsSeparator);
    }
    if name.ends_with(['.', ' '])
        || name
            .chars()
            .any(|c| c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*'))
    {
        return Err(NameError::InvalidChars);
    }
    let stem = trimmed
        .split('.')
        .next()
        .unwrap_or(trimmed)
        .trim_end_matches(' ')
        .to_ascii_uppercase();
    if matches!(
        stem.as_str(),
        "CON"
            | "CONIN$"
            | "CONOUT$"
            | "COM¹"
            | "COM²"
            | "COM³"
            | "LPT¹"
            | "LPT²"
            | "LPT³"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    ) {
        return Err(NameError::ReservedWindowsName);
    }
    Ok(())
}

pub fn create_file_in(dir: &Path, name: &str) -> Result<PathBuf> {
    validate_entry_name(name).map_err(|e| anyhow::anyhow!("invalid file name: {e:?}"))?;
    let target = dir.join(name.trim());
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&target)
        .map_err(|e| {
            if e.kind() == std::io::ErrorKind::AlreadyExists {
                anyhow::anyhow!("already exists: {}", target.display())
            } else {
                anyhow::Error::new(e).context(format!("create file {}", target.display()))
            }
        })?;
    Ok(target)
}

pub fn create_dir_in(dir: &Path, name: &str) -> Result<PathBuf> {
    validate_entry_name(name).map_err(|e| anyhow::anyhow!("invalid folder name: {e:?}"))?;
    let target = dir.join(name.trim());
    fs::create_dir(&target).map_err(|e| {
        if e.kind() == std::io::ErrorKind::AlreadyExists {
            anyhow::anyhow!("already exists: {}", target.display())
        } else {
            anyhow::Error::new(e).context(format!("create dir {}", target.display()))
        }
    })?;
    Ok(target)
}

pub fn rename_entry(path: &Path, new_name: &str) -> Result<PathBuf> {
    validate_entry_name(new_name).map_err(|e| anyhow::anyhow!("invalid name: {e:?}"))?;
    let parent = path
        .parent()
        .with_context(|| format!("missing parent directory for {}", path.display()))?;
    let target = parent.join(new_name.trim());
    fs::symlink_metadata(path)?;
    if target == path {
        return Ok(target);
    }
    match fs::symlink_metadata(&target) {
        Ok(_) => {
            #[cfg(windows)]
            let case_only = path
                .file_name()
                .zip(target.file_name())
                .is_some_and(|(old, new)| {
                    old.eq_ignore_ascii_case(new)
                        || old
                            .to_str()
                            .zip(new.to_str())
                            .is_some_and(|(a, b)| a.to_lowercase() == b.to_lowercase())
                })
                && same_link_identity(path, &target);
            #[cfg(not(windows))]
            let case_only = false;
            if !case_only {
                bail!("target already exists: {}", target.display());
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e.into()),
    }
    #[cfg(windows)]
    rename_no_replace(path, &target)?;
    #[cfg(not(windows))]
    fs::rename(path, &target)
        .with_context(|| format!("rename {} -> {}", path.display(), target.display()))?;
    Ok(target)
}

#[cfg(windows)]
fn same_link_identity(a: &Path, b: &Path) -> bool {
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, CreateFileW, FILE_FLAG_BACKUP_SEMANTICS,
        FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_READ,
        FILE_SHARE_WRITE, GetFileInformationByHandle, OPEN_EXISTING,
    };
    use windows::core::PCWSTR;

    struct HandleGuard(HANDLE);
    impl Drop for HandleGuard {
        fn drop(&mut self) {
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }

    fn file_id(path: &Path) -> Option<(u32, u32, u32)> {
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        let handle = unsafe {
            CreateFileW(
                PCWSTR(wide.as_ptr()),
                FILE_READ_ATTRIBUTES.0,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                None,
                OPEN_EXISTING,
                FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS,
                None,
            )
        }
        .ok()?;
        let guard = HandleGuard(handle);
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        unsafe { GetFileInformationByHandle(guard.0, &mut info) }.ok()?;
        Some((
            info.dwVolumeSerialNumber,
            info.nFileIndexHigh,
            info.nFileIndexLow,
        ))
    }

    matches!((file_id(a), file_id(b)), (Some(x), Some(y)) if x == y)
}

#[cfg(windows)]
fn rename_no_replace(src: &Path, dst: &Path) -> Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::Storage::FileSystem::{MOVE_FILE_FLAGS, MoveFileExW};
    use windows::core::PCWSTR;

    let src_w: Vec<u16> = src.as_os_str().encode_wide().chain(Some(0)).collect();
    let dst_w: Vec<u16> = dst.as_os_str().encode_wide().chain(Some(0)).collect();
    // Omit MOVEFILE_REPLACE_EXISTING so concurrent creation cannot be silently overwritten.
    unsafe {
        MoveFileExW(
            PCWSTR(src_w.as_ptr()),
            PCWSTR(dst_w.as_ptr()),
            MOVE_FILE_FLAGS(0),
        )
    }
    .map_err(|e| anyhow::anyhow!("rename {} -> {}: {e}", src.display(), dst.display()))
}

/// Moves a file or directory to the Windows Recycle Bin (`SHFileOperationW` + `FOF_ALLOWUNDO`).
/// Falls back to direct deletion on non-Windows platforms.
pub fn delete_entry_to_trash(path: &Path) -> Result<()> {
    if fs::symlink_metadata(path).is_err() {
        bail!("path does not exist: {}", path.display());
    }
    #[cfg(target_os = "windows")]
    {
        delete_to_windows_recycle_bin(path)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let meta = fs::symlink_metadata(path)?;
        if meta.is_dir() {
            fs::remove_dir_all(path)?;
        } else {
            fs::remove_file(path)?;
        }
        Ok(())
    }
}

#[cfg(target_os = "windows")]
fn shell_path(path: &Path) -> Result<PathBuf> {
    use std::path::{Component, Prefix};

    // Keep the final symlink intact, especially when moving it to the recycle bin.
    let absolute = std::path::absolute(path)?;
    let mut components = absolute.components();
    let Some(Component::Prefix(prefix)) = components.next() else {
        bail!("missing Windows path prefix");
    };
    let mut result = match prefix.kind() {
        Prefix::VerbatimDisk(letter) => PathBuf::from(format!("{}:\\", char::from(letter))),
        Prefix::VerbatimUNC(server, share) => {
            let mut unc = PathBuf::from(r"\\");
            unc.push(server);
            unc.push(share);
            unc
        }
        Prefix::Disk(_) | Prefix::UNC(_, _) => return Ok(absolute),
        _ => bail!("unsupported shell path: {}", path.display()),
    };
    for component in components {
        if component != Component::RootDir {
            result.push(component);
        }
    }
    if result.as_os_str().encode_wide_len() >= 260 {
        return Ok(absolute);
    }
    Ok(result)
}

#[cfg(target_os = "windows")]
trait WideLenExt {
    fn encode_wide_len(&self) -> usize;
}

#[cfg(target_os = "windows")]
impl WideLenExt for std::ffi::OsStr {
    fn encode_wide_len(&self) -> usize {
        use std::os::windows::ffi::OsStrExt;
        self.encode_wide().count()
    }
}

#[cfg(target_os = "windows")]
fn ensure_recycle_bin_supported(path: &Path) -> Result<()> {
    use std::path::{Component, Prefix};
    use windows::Win32::Storage::FileSystem::GetDriveTypeW;
    use windows::core::PCWSTR;

    // DRIVE_FIXED from Win32 (Win32_System_WindowsProgramming feature not enabled).
    const DRIVE_FIXED: u32 = 3;

    let Some(Component::Prefix(prefix)) = path.components().next() else {
        bail!("recycle bin unavailable for path: {}", path.display());
    };
    let drive_letter = match prefix.kind() {
        Prefix::Disk(letter) | Prefix::VerbatimDisk(letter) => char::from(letter),
        Prefix::UNC(_, _) | Prefix::VerbatimUNC(_, _) => {
            bail!(
                "recycle bin is unavailable for network paths: {}",
                path.display()
            );
        }
        _ => bail!("recycle bin unavailable for path: {}", path.display()),
    };
    let root: Vec<u16> = format!("{drive_letter}:\\")
        .encode_utf16()
        .chain(Some(0))
        .collect();
    let drive_type = unsafe { GetDriveTypeW(PCWSTR(root.as_ptr())) };
    if drive_type != DRIVE_FIXED {
        bail!(
            "recycle bin is unavailable on drive {drive_letter}:\\ (type {drive_type}): {}",
            path.display()
        );
    }
    Ok(())
}

#[cfg(target_os = "windows")]
fn delete_to_windows_recycle_bin(path: &Path) -> Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::Shell::{
        FO_DELETE, FOF_ALLOWUNDO, FOF_SILENT, FOF_WANTNUKEWARNING, SHFILEOPSTRUCTW,
        SHFileOperationW,
    };
    use windows::core::PCWSTR;

    let path = shell_path(path)?;
    ensure_recycle_bin_supported(&path)?;
    let mut wide: Vec<u16> = path.as_os_str().encode_wide().collect();
    wide.push(0);
    wide.push(0); // Double-NUL terminated list required by SHFileOperationW.

    let mut op = SHFILEOPSTRUCTW {
        hwnd: HWND::default(),
        wFunc: FO_DELETE,
        pFrom: PCWSTR(wide.as_ptr()),
        pTo: PCWSTR::null(),
        // Omit FOF_NOCONFIRMATION/FOF_NOERRORUI and set FOF_WANTNUKEWARNING so Windows
        // never silently permanently deletes if Recycle Bin cannot accept the item.
        fFlags: (FOF_ALLOWUNDO | FOF_SILENT | FOF_WANTNUKEWARNING).0 as u16,
        ..Default::default()
    };
    let rc = unsafe { SHFileOperationW(&mut op) };
    if rc != 0 || op.fAnyOperationsAborted.as_bool() {
        bail!(
            "SHFileOperationW failed with code {rc} for {}",
            path.display()
        );
    }
    Ok(())
}

/// Opens a file or directory using the operating system's default registered application.
pub fn open_with_default_app(path: &Path) -> Result<()> {
    #[cfg(target_os = "windows")]
    {
        use std::ffi::OsStr;
        use std::os::windows::ffi::OsStrExt;
        use windows::Win32::UI::Shell::ShellExecuteW;
        use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
        use windows::core::PCWSTR;

        let verb: Vec<u16> = OsStr::new("open").encode_wide().chain(Some(0)).collect();
        let path = shell_path(path)?;
        let target: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        let res = unsafe {
            ShellExecuteW(
                None,
                PCWSTR(verb.as_ptr()),
                PCWSTR(target.as_ptr()),
                PCWSTR::null(),
                PCWSTR::null(),
                SW_SHOWNORMAL,
            )
        };
        if (res.0 as usize) <= 32 {
            bail!(
                "ShellExecuteW failed with code {} for {}",
                res.0 as usize,
                path.display()
            );
        }
        Ok(())
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = path;
        bail!("open_with_default_app is only implemented on Windows")
    }
}

#[cfg(target_os = "windows")]
fn explorer_select_raw_arg(path: &Path) -> std::ffi::OsString {
    let mut raw = std::ffi::OsString::from("/select,\"");
    raw.push(path.as_os_str());
    raw.push("\"");
    raw
}

/// Reveals a file or directory in the OS file explorer.
pub fn reveal_in_explorer(path: &Path) -> Result<()> {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        use std::process::Command;
        let path = shell_path(path)?;
        let system_root = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
        let explorer_abs = PathBuf::from(system_root).join("explorer.exe");
        let explorer = if explorer_abs.is_file() {
            explorer_abs
        } else {
            PathBuf::from("explorer.exe")
        };
        if path.is_dir() {
            Command::new(&explorer)
                .arg(&path)
                .spawn()
                .with_context(|| format!("launch explorer for {}", path.display()))?;
        } else {
            Command::new(&explorer)
                .raw_arg(explorer_select_raw_arg(&path))
                .spawn()
                .with_context(|| format!("reveal {} in explorer", path.display()))?;
        }
        Ok(())
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = path;
        bail!("reveal_in_explorer is only implemented on Windows")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_invalid_and_reserved_names() {
        for name in [
            "",
            "  ",
            ".",
            "..",
            "/",
            "a\\b",
            "x.",
            "x ",
            "a:b",
            "a\t",
            "a?",
            "CON.txt",
            "nul.md",
            "COM1.tar.gz",
            "lpt²",
            "AUX .txt",
            "PRN",
        ] {
            assert!(validate_entry_name(name).is_err(), "{name:?}");
        }
        for name in [".gitignore", "CONtent", "COM10", "中文.txt"] {
            assert_eq!(validate_entry_name(name), Ok(()));
        }
    }

    #[test]
    fn create_and_case_rename_preserve_existing_files() {
        let root = std::env::temp_dir();
        let name = format!("nib_ops_{}", std::process::id());
        let dir = create_dir_in(&root, &name).unwrap();
        assert!(create_dir_in(&root, &name).is_err());
        let file = create_file_in(&dir, "note.txt").unwrap();
        fs::write(&file, b"original").unwrap();
        assert!(create_file_in(&dir, "note.txt").is_err());
        let renamed = rename_entry(&file, "Note.txt").unwrap();
        assert_eq!(
            fs::read_dir(&dir)
                .unwrap()
                .next()
                .unwrap()
                .unwrap()
                .file_name(),
            "Note.txt"
        );
        let other = create_file_in(&dir, "other.txt").unwrap();
        assert!(rename_entry(&renamed, "other.txt").is_err());
        assert_eq!(fs::read(renamed).unwrap(), b"original");
        assert!(fs::read(other).unwrap().is_empty());
        fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn shell_accepts_absolute_drive_and_unc_paths() {
        assert!(shell_path(Path::new("relative.txt")).unwrap().is_absolute());
        for (input, expected) in [
            (r"\\?\C:\目录\a", r"C:\目录\a"),
            (r"\\?\UNC\server\share\dir\a", r"\\server\share\dir\a"),
        ] {
            assert_eq!(shell_path(Path::new(input)).unwrap(), Path::new(expected));
        }
        let long_name = "a".repeat(265);
        let long_input = format!(r"\\?\C:\{long_name}.txt");
        assert_eq!(
            shell_path(Path::new(&long_input)).unwrap(),
            Path::new(&long_input)
        );
        assert!(ensure_recycle_bin_supported(Path::new(r"\\server\share\file.txt")).is_err());
        assert_eq!(
            explorer_select_raw_arg(Path::new(r"C:\My Notes\doc 1.wps")),
            std::ffi::OsString::from(r#"/select,"C:\My Notes\doc 1.wps""#)
        );
    }

    #[cfg(windows)]
    #[test]
    fn rename_broken_symlink_case_only_uses_link_identity() {
        use std::process::Command;
        let dir = std::env::temp_dir().join(format!("nib_rename_sym_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let target = dir.join("missing_target_dir");
        fs::create_dir_all(&target).unwrap();
        let link = dir.join("my_link");
        let st = Command::new("cmd")
            .args([
                "/C",
                "mklink",
                "/J",
                &link.to_string_lossy(),
                &target.to_string_lossy(),
            ])
            .output()
            .unwrap();
        if st.status.success() {
            fs::remove_dir(&target).unwrap();
            assert!(same_link_identity(&link, &dir.join("MY_LINK")));
            let renamed = rename_entry(&link, "My_Link").unwrap();
            assert_eq!(renamed.file_name().unwrap(), "My_Link");
        }
        let _ = fs::remove_dir_all(&dir);
    }
}
