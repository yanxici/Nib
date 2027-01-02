use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
};

fn parse_win_version(version: &str) -> (u16, u16, u16, u16) {
    let core = version.split(['-', '+']).next().unwrap_or("0.0.0");
    let mut parts = core.split('.').map(|part| part.parse::<u16>().unwrap_or(0));
    (
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
    )
}

fn parse_sdk_version(name: &str) -> Option<(u64, u64, u64, u64)> {
    let mut parts = name.split('.');
    let a = parts.next()?.parse::<u64>().ok()?;
    let b = parts.next()?.parse::<u64>().ok()?;
    let c = parts.next()?.parse::<u64>().ok()?;
    let d = parts.next()?.parse::<u64>().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some((a, b, c, d))
}

fn strip_windows_verbatim_prefix(path: &Path) -> String {
    let s = path.to_string_lossy();
    if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{rest}")
    } else if let Some(rest) = s.strip_prefix(r"\\?\") {
        rest.to_owned()
    } else {
        s.into_owned()
    }
}

fn sdk_arch_dir() -> &'static str {
    match env::var("CARGO_CFG_TARGET_ARCH").as_deref() {
        Ok("aarch64") => "arm64",
        Ok("x86") => "x86",
        _ => "x64",
    }
}

fn main() {
    println!("cargo:rerun-if-changed=../../packaging/nib.ico");
    println!("cargo:rerun-if-changed=Cargo.toml");
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=CARGO_PKG_VERSION");
    println!("cargo:rerun-if-env-changed=PROFILE");
    println!("cargo:rerun-if-env-changed=WindowsSdkDir");
    println!("cargo:rerun-if-env-changed=ProgramFiles(x86)");
    println!("cargo:rerun-if-env-changed=CARGO_CFG_TARGET_ARCH");

    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let strict = matches!(env::var("PROFILE").as_deref(), Ok("release" | "dist"));
    let is_msvc = env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc");
    let is_gnu = env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("gnu");
    if is_msvc {
        println!("cargo:rustc-link-arg-bins=/STACK:8388608");
        println!("cargo:rustc-link-arg-bins=/DELAYLOAD:winhttp.dll");
        println!("cargo:rustc-link-arg-bins=delayimp.lib");
    }

    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let icon = manifest_dir.join("../../packaging/nib.ico");
    let icon = match fs::canonicalize(&icon) {
        Ok(p) => p,
        Err(err) => {
            report_or_fail(
                strict,
                format!("Icon file not found at {}: {err}", icon.display()),
            );
            return;
        }
    };
    let icon_str = strip_windows_verbatim_prefix(&icon).replace('\\', "\\\\");

    let pkg_version = env::var("CARGO_PKG_VERSION").unwrap_or_else(|_| "0.3.8".into());
    let (maj, min, pat, build) = parse_win_version(&pkg_version);
    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());
    let rc_path = out_dir.join("nib.rc");
    let res_path = out_dir.join("nib.res");
    let rc = format!(
        r#"1 ICON "{icon_str}"
1 VERSIONINFO
FILEVERSION {maj},{min},{pat},{build}
PRODUCTVERSION {maj},{min},{pat},{build}
FILEOS 0x40004
FILETYPE 0x1
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904B0"
    BEGIN
      VALUE "ProductName", "Nib"
      VALUE "FileDescription", "Nib - Native Rust GPUI Markdown & Text Workbench"
      VALUE "FileVersion", "{pkg_version}"
      VALUE "ProductVersion", "{pkg_version}"
      VALUE "OriginalFilename", "Nib.exe"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x0409, 1200
  END
END
"#
    );
    if let Err(err) = fs::write(&rc_path, rc) {
        report_or_fail(
            strict,
            format!(
                "Failed to write resource script {}: {err}",
                rc_path.display()
            ),
        );
        return;
    }

    let Some(compiler) = find_rc_compiler(is_gnu) else {
        report_or_fail(
            strict,
            "Windows resource compiler (rc.exe / llvm-rc.exe / windres.exe) not found; skipping icon and version embedding".into(),
        );
        return;
    };

    let (compiler_path, result) = match compiler {
        RcCompiler::Rc(rc_exe) => {
            let out = Command::new(&rc_exe)
                .args(["/nologo", "/c", "65001", "/fo"])
                .arg(&res_path)
                .arg(&rc_path)
                .output();
            (rc_exe, out)
        }
        RcCompiler::Windres(windres_exe) => {
            let out = Command::new(&windres_exe)
                .args(["-c", "65001", "-O", "coff", "-i"])
                .arg(&rc_path)
                .arg("-o")
                .arg(&res_path)
                .output();
            (windres_exe, out)
        }
    };

    match result {
        Ok(output) if output.status.success() && res_path.exists() => {
            if is_msvc {
                println!("cargo:rustc-link-arg-bins={}", res_path.display());
            } else {
                println!("cargo:rustc-link-arg={}", res_path.display());
            }
        }
        Ok(output) => {
            let stderr = String::from_utf8_lossy(&output.stderr);
            report_or_fail(
                strict,
                format!(
                    "Resource compiler {} failed ({}): {}",
                    compiler_path.display(),
                    output.status,
                    stderr.trim()
                ),
            );
        }
        Err(err) => {
            report_or_fail(
                strict,
                format!(
                    "Failed to execute resource compiler {}: {err}",
                    compiler_path.display()
                ),
            );
        }
    }
}

enum RcCompiler {
    Rc(PathBuf),
    Windres(PathBuf),
}

fn report_or_fail(strict: bool, msg: String) {
    if strict {
        panic!("{msg}");
    }
    println!("cargo:warning={msg}");
}

fn find_rc_compiler(is_gnu: bool) -> Option<RcCompiler> {
    if is_gnu
        && Command::new("windres.exe")
            .arg("--version")
            .output()
            .is_ok()
    {
        return Some(RcCompiler::Windres(PathBuf::from("windres.exe")));
    }
    for candidate in ["rc.exe", "llvm-rc.exe"] {
        if Command::new(candidate).arg("/?").output().is_ok() {
            return Some(RcCompiler::Rc(PathBuf::from(candidate)));
        }
    }

    let arch = sdk_arch_dir();
    let mut kit_bins = Vec::new();
    if let Ok(sdk_dir) = env::var("WindowsSdkDir")
        && !sdk_dir.trim().is_empty()
    {
        kit_bins.push(PathBuf::from(sdk_dir).join("bin"));
    }
    let pf86 = env::var("ProgramFiles(x86)").unwrap_or_else(|_| r"C:\Program Files (x86)".into());
    kit_bins.push(PathBuf::from(pf86).join(r"Windows Kits\10\bin"));

    for kits in kit_bins {
        let Ok(entries) = fs::read_dir(&kits) else {
            continue;
        };
        let mut versions: Vec<((u64, u64, u64, u64), PathBuf)> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_dir())
            .filter_map(|p| {
                let name = p.file_name()?.to_str()?;
                let ver = parse_sdk_version(name)?;
                Some((ver, p))
            })
            .collect();
        versions.sort_by_key(|a| std::cmp::Reverse(a.0));
        for (_, dir) in versions {
            let rc = dir.join(arch).join("rc.exe");
            if rc.is_file() {
                return Some(RcCompiler::Rc(rc));
            }
        }
        let unversioned = kits.join(arch).join("rc.exe");
        if unversioned.is_file() {
            return Some(RcCompiler::Rc(unversioned));
        }
    }
    None
}
