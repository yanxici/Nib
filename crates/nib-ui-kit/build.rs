#[path = "src/i18n/placeholders.rs"]
mod placeholders;

use std::{
    collections::BTreeMap,
    env, fs,
    io::Write,
    path::{Path, PathBuf},
};

fn load_locale(path: &Path) -> BTreeMap<String, String> {
    println!("cargo:rerun-if-changed={}", path.display());
    let raw = fs::read_to_string(path)
        .unwrap_or_else(|err| panic!("failed to read {}: {err}", path.display()));
    let value: serde_json::Value = serde_json::from_str(&raw)
        .unwrap_or_else(|err| panic!("invalid JSON in {}: {err}", path.display()));
    let obj = value
        .as_object()
        .unwrap_or_else(|| panic!("{} must be a JSON object", path.display()));
    let mut map = BTreeMap::new();
    for (key, val) in obj {
        let text = val
            .as_str()
            .unwrap_or_else(|| panic!("{}: key `{key}` must map to a string", path.display()));
        assert!(
            !text.trim().is_empty(),
            "{}: key `{key}` must not be blank",
            path.display()
        );
        assert!(
            placeholders::is_valid_ident(key),
            "{}: invalid Rust identifier key `{key}`",
            path.display()
        );
        map.insert(key.clone(), text.to_owned());
    }
    map
}

fn write_keys(out: &mut impl Write, entries: &BTreeMap<String, String>) {
    writeln!(out, "#[derive(Clone, Copy, Debug, PartialEq, Eq)]").unwrap();
    writeln!(out, "pub enum Key {{").unwrap();
    for key in entries.keys() {
        writeln!(out, "    {key},").unwrap();
    }
    writeln!(out, "}}").unwrap();
}

fn write_table(out: &mut impl Write, fn_name: &str, entries: &BTreeMap<String, String>) {
    writeln!(
        out,
        "pub(super) fn {fn_name}(key: super::Key) -> &'static str {{"
    )
    .unwrap();
    writeln!(out, "    match key {{").unwrap();
    for (key, val) in entries {
        writeln!(out, "        super::Key::{key} => {val:?},").unwrap();
    }
    writeln!(out, "    }}").unwrap();
    writeln!(out, "}}").unwrap();
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=src/i18n/placeholders.rs");
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let locales_dir = manifest_dir.join("locales");
    let zh = load_locale(&locales_dir.join("zh-CN.json"));
    let en = load_locale(&locales_dir.join("en-US.json"));

    let missing_in_en: Vec<&str> = zh
        .keys()
        .filter(|k| !en.contains_key(*k))
        .map(String::as_str)
        .collect();
    let missing_in_zh: Vec<&str> = en
        .keys()
        .filter(|k| !zh.contains_key(*k))
        .map(String::as_str)
        .collect();
    assert!(
        missing_in_en.is_empty() && missing_in_zh.is_empty(),
        "locale key mismatch: missing_in_en={missing_in_en:?}, missing_in_zh={missing_in_zh:?}"
    );

    for (key, text) in &zh {
        let expected =
            placeholders::names(text).unwrap_or_else(|err| panic!("zh-CN.json: {key}: {err}"));
        let actual =
            placeholders::names(&en[key]).unwrap_or_else(|err| panic!("en-US.json: {key}: {err}"));
        assert_eq!(
            expected, actual,
            "locale placeholder mismatch for {key} (zh-CN vs en-US)"
        );
    }

    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());
    let mut keys_out = Vec::new();
    write_keys(&mut keys_out, &zh);
    fs::write(out_dir.join("i18n_keys.rs"), keys_out).unwrap();

    let mut tables_out = Vec::new();
    write_table(&mut tables_out, "translate_zh_cn", &zh);
    write_table(&mut tables_out, "translate_en_us", &en);
    fs::write(out_dir.join("i18n_tables.rs"), tables_out).unwrap();
}
