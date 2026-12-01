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
                    .unwrap_or(0xFF00FF);
                let light_value = light_value
                    .split_whitespace()
                    .next()
                    .and_then(parse_hex)
                    .unwrap_or(0xFF00FF);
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
    generated.push_str("        _ => 0xFF00FF,\n    }\n}\n");
    generated.push_str("pub fn length_token(name: &str) -> f32 {\n    match name {\n");
    for (name, value) in &lengths {
        generated.push_str(&format!("        \"{name}\" => {value:.1}f32,\n"));
    }
    generated.push_str("        _ => 0.0,\n    }\n}\n");
    let out = Path::new(&env::var("OUT_DIR").expect("OUT_DIR")).join("tokens_generated.rs");
    fs::write(out, generated).expect("write generated tokens");

    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        for dll in ["comdlg32.dll", "ole32.dll", "shell32.dll"] {
            println!("cargo:rustc-link-arg-bins=/DELAYLOAD:{dll}");
        }
        println!("cargo:rustc-link-arg-bins=delayimp.lib");
    }
}

fn parse_hex(value: &str) -> Option<u32> {
    let digits = value.trim().strip_prefix('#')?;
    match digits.len() {
        6 => u32::from_str_radix(digits, 16).ok(),
        8 => u32::from_str_radix(&digits[..6], 16).ok(),
        _ => None,
    }
}
