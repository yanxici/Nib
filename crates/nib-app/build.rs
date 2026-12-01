use std::env;
use std::fs;
use std::path::Path;

fn main() {
    let manifest = env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR");
    let source = Path::new(&manifest).join("../../ui/tokens.slint");
    println!("cargo:rerun-if-changed={}", source.display());
    let text = fs::read_to_string(&source).expect("read ui/tokens.slint");

    let mut light = Vec::new();
    let mut dark = Vec::new();
    let mut lengths = Vec::new();
    let mut strings = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if let Some(rest) = line.strip_prefix("out property <color> ") {
            let Some((name, expression)) = rest.split_once(':') else {
                continue;
            };
            let name = name.trim();
            let expression = expression.trim().trim_end_matches(';');
            if let Some((dark_value, light_value)) = expression.split_once(':') {
                let dark_value = dark_value
                    .split_whitespace()
                    .last()
                    .and_then(parse_hex)
                    .unwrap_or(0xFFFF00FF);
                let light_value = light_value
                    .split_whitespace()
                    .next()
                    .and_then(parse_hex)
                    .unwrap_or(0xFFFF00FF);
                dark.push((name.to_string(), dark_value));
                light.push((name.to_string(), light_value));
            } else if let Some(value) = parse_hex(expression) {
                light.push((name.to_string(), value));
                dark.push((name.to_string(), value));
            }
        } else if let Some(rest) = line.strip_prefix("out property <length> ") {
            let Some((name, expression)) = rest.split_once(':') else {
                continue;
            };
            let expression = expression.trim().trim_end_matches(';');
            if let Some(value) = expression
                .strip_suffix("px")
                .and_then(|v| v.parse::<f32>().ok())
            {
                lengths.push((name.trim().to_string(), value));
            }
        } else if let Some(rest) = line.strip_prefix("out property <string> ") {
            let Some((name, expression)) = rest.split_once(':') else {
                continue;
            };
            let expression = expression.trim().trim_end_matches(';');
            let value = expression.trim().trim_matches('"');
            strings.push((name.trim().to_string(), value.to_string()));
        }
    }

    let mut generated = String::new();
    generated.push_str(
        "pub fn color_token(name: &str, dark: bool) -> u32 {\n    match (dark, name) {\n",
    );
    for (name, value) in &dark {
        generated.push_str(&format!("        (true, \"{name}\") => 0x{value:08X},\n"));
    }
    for (name, value) in &light {
        generated.push_str(&format!("        (false, \"{name}\") => 0x{value:08X},\n"));
    }
    generated.push_str("        _ => 0xFFFF00FF,\n    }\n}\n");
    generated.push_str("pub fn length_token(name: &str) -> f32 {\n    match name {\n");
    for (name, value) in &lengths {
        generated.push_str(&format!("        \"{name}\" => {value:?}f32,\n"));
    }
    generated.push_str("        _ => 0.0,\n    }\n}\n");
    generated.push_str("pub fn string_token(name: &str) -> &'static str {\n    match name {\n");
    for (name, value) in &strings {
        generated.push_str(&format!("        \"{name}\" => {value:?},\n"));
    }
    generated.push_str("        _ => \"\",\n    }\n}\n");
    let out = Path::new(&env::var("OUT_DIR").expect("OUT_DIR")).join("tokens_generated.rs");
    fs::write(out, generated).expect("write generated tokens");

    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        for dll in ["comdlg32.dll", "ole32.dll", "shell32.dll", "winhttp.dll"] {
            println!("cargo:rustc-link-arg-bins=/DELAYLOAD:{dll}");
        }
        println!("cargo:rustc-link-arg-bins=delayimp.lib");
        embed_windows_icon(&manifest);
    }
}

fn embed_windows_icon(manifest: &str) {
    let icon = Path::new(manifest).join("../../packaging/nib.ico");
    println!("cargo:rerun-if-changed={}", icon.display());
    if !icon.exists() {
        return;
    }
    let Some(rc) = find_rc_exe() else {
        println!("cargo:warning=rc.exe not found; skipping executable icon embedding");
        return;
    };
    let out_dir = env::var("OUT_DIR").expect("OUT_DIR");
    let rc_path = Path::new(&out_dir).join("nib.rc");
    let res_path = Path::new(&out_dir).join("nib.res");
    let icon_escaped = icon
        .canonicalize()
        .unwrap_or(icon)
        .to_string_lossy()
        .trim_start_matches(r"\\?\")
        .replace('\\', "\\\\");
    fs::write(&rc_path, format!("1 ICON \"{icon_escaped}\"\r\n")).expect("write nib.rc");
    let status = std::process::Command::new(&rc)
        .arg("/nologo")
        .arg("/fo")
        .arg(&res_path)
        .arg(&rc_path)
        .status();
    match status {
        Ok(s) if s.success() && res_path.exists() => {
            println!("cargo:rustc-link-arg-bins={}", res_path.display());
        }
        _ => {
            println!("cargo:warning=rc.exe failed; skipping executable icon embedding");
        }
    }
}

fn find_rc_exe() -> Option<std::path::PathBuf> {
    if let Ok(path_var) = env::var("PATH") {
        for dir in env::split_paths(&path_var) {
            let candidate = dir.join("rc.exe");
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    let kits = Path::new(r"C:\Program Files (x86)\Windows Kits\10\bin");
    if let Ok(entries) = fs::read_dir(kits) {
        let mut versions: Vec<_> = entries.flatten().map(|e| e.path()).collect();
        versions.sort();
        for dir in versions.into_iter().rev() {
            let candidate = dir.join("x64").join("rc.exe");
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

fn parse_hex(value: &str) -> Option<u32> {
    let digits = value.trim().strip_prefix('#')?;
    match digits.len() {
        6 => u32::from_str_radix(digits, 16)
            .ok()
            .map(|value| 0xFF000000 | value),
        8 => {
            let rgb = u32::from_str_radix(&digits[..6], 16).ok()?;
            let alpha = u32::from_str_radix(&digits[6..], 16).ok()?;
            Some((alpha << 24) | rgb)
        }
        _ => None,
    }
}
