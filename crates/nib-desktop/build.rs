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

fn main() {
    println!("cargo:rerun-if-changed=../../packaging/nib.ico");
    println!("cargo:rerun-if-changed=Cargo.toml");
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=CARGO_PKG_VERSION");

    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    if env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        println!("cargo:rustc-link-arg-bins=/STACK:8388608");
    }

    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let icon = manifest_dir.join("../../packaging/nib.ico");
    let Ok(icon) = fs::canonicalize(&icon) else {
        return;
    };
    let icon_str = icon
        .to_string_lossy()
        .trim_start_matches(r"\\?\")
        .replace('\\', "\\\\");

    let pkg_version = env::var("CARGO_PKG_VERSION").unwrap_or_else(|_| "0.2.0".into());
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
    if fs::write(&rc_path, rc).is_err() {
        return;
    }

    if let Some(rc_exe) = find_rc_compiler() {
        let status = Command::new(rc_exe)
            .args(["/nologo", "/fo"])
            .arg(&res_path)
            .arg(&rc_path)
            .status();
        if status.is_ok_and(|s| s.success()) && res_path.exists() {
            println!("cargo:rustc-link-arg={}", res_path.display());
        }
    }
}

fn find_rc_compiler() -> Option<PathBuf> {
    for candidate in ["rc.exe", "llvm-rc.exe"] {
        if Command::new(candidate).arg("/?").output().is_ok() {
            return Some(PathBuf::from(candidate));
        }
    }
    let kits = Path::new(r"C:\Program Files (x86)\Windows Kits\10\bin");
    let mut versions: Vec<PathBuf> = fs::read_dir(kits)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    versions.sort();
    for dir in versions.into_iter().rev() {
        let rc = dir.join("x64").join("rc.exe");
        if rc.is_file() {
            return Some(rc);
        }
    }
    None
}
