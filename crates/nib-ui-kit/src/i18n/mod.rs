#[cfg(test)]
mod placeholders;

mod keys {
    include!(concat!(env!("OUT_DIR"), "/i18n_keys.rs"));
}

mod tables {
    include!(concat!(env!("OUT_DIR"), "/i18n_tables.rs"));
}

pub use keys::Key;

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub enum Locale {
    #[default]
    ZhCn,
    EnUs,
}

impl Locale {
    pub fn parse(code: &str) -> Self {
        let trimmed = code.trim();
        let lang = trimmed.split(['-', '_']).next().unwrap_or("");
        if lang.eq_ignore_ascii_case("en") {
            Self::EnUs
        } else {
            Self::ZhCn
        }
    }

    pub fn code(self) -> &'static str {
        match self {
            Self::ZhCn => "zh-CN",
            Self::EnUs => "en-US",
        }
    }

    pub fn text(self, key: Key) -> &'static str {
        t(self, key)
    }
}

pub fn fill(template: &str, pairs: &[(&str, &str)]) -> String {
    let mut out = String::with_capacity(template.len());
    let bytes = template.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'{' {
            if i + 1 < bytes.len() && bytes[i + 1] == b'{' {
                out.push('{');
                i += 2;
                continue;
            }
            if let Some(rel_end) = bytes[i + 1..].iter().position(|&b| b == b'}') {
                let end = i + 1 + rel_end;
                let name = &template[i + 1..end];
                if !name.is_empty()
                    && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
                    && !name.as_bytes()[0].is_ascii_digit()
                {
                    if let Some((_, val)) = pairs.iter().find(|(k, _)| *k == name) {
                        out.push_str(val);
                    } else {
                        out.push_str(&template[i..=end]);
                    }
                    i = end + 1;
                    continue;
                }
            }
            out.push('{');
            i += 1;
        } else if bytes[i] == b'}' {
            out.push('}');
            if i + 1 < bytes.len() && bytes[i + 1] == b'}' {
                i += 2;
            } else {
                i += 1;
            }
        } else {
            let next = bytes[i..]
                .iter()
                .position(|&b| b == b'{' || b == b'}')
                .map_or(bytes.len(), |offset| i + offset);
            out.push_str(&template[i..next]);
            i = next;
        }
    }
    out
}

pub fn t(locale: Locale, key: Key) -> &'static str {
    match locale {
        Locale::ZhCn => tables::translate_zh_cn(key),
        Locale::EnUs => tables::translate_en_us(key),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locale_parse_trims_and_accepts_english_variants() {
        for code in ["en", "EN", " en-US ", "en_US", "en-GB", "en_gb"] {
            assert_eq!(Locale::parse(code), Locale::EnUs, "failed for {code:?}");
        }
        for code in ["zh-CN", "zh", " english ", "", "fr-FR"] {
            assert_eq!(Locale::parse(code), Locale::ZhCn, "failed for {code:?}");
        }
    }

    #[test]
    fn locale_defaults_to_zh_cn_and_fills_templates() {
        assert_eq!(Locale::default(), Locale::ZhCn);
        assert!(placeholders::is_valid_ident("StatusWords"));
        assert_eq!(
            placeholders::names("共 {n} 字")
                .unwrap()
                .into_iter()
                .collect::<Vec<_>>(),
            vec!["n"]
        );
        assert_eq!(
            fill(t(Locale::ZhCn, Key::StatusWords), &[("n", "128")]),
            "128 字"
        );
        assert_eq!(
            fill(t(Locale::EnUs, Key::StatusWords), &[("n", "128")]),
            "128 words"
        );
    }

    #[test]
    fn settings_glass_and_dismiss_keys_are_localized() {
        assert_eq!(t(Locale::ZhCn, Key::SettingsOn), "开启");
        assert_eq!(t(Locale::EnUs, Key::SettingsOn), "On");
        assert_eq!(t(Locale::ZhCn, Key::SettingsOff), "关闭");
        assert_eq!(t(Locale::EnUs, Key::SettingsOff), "Off");
        assert_eq!(t(Locale::ZhCn, Key::SettingsDismiss), "关闭");
        assert_eq!(t(Locale::EnUs, Key::SettingsDismiss), "Close");
        assert_eq!(
            t(Locale::ZhCn, Key::SettingsThemeEmerald),
            "翡翠绿 (Emerald)"
        );
        assert_eq!(t(Locale::EnUs, Key::SettingsThemeEmerald), "Emerald");
    }

    #[test]
    fn locales_never_leak_third_party_brand_names() {
        for raw in [
            include_str!("../../locales/zh-CN.json"),
            include_str!("../../locales/en-US.json"),
        ] {
            assert!(
                !raw.to_lowercase().contains("portix"),
                "locale copy must not mention third-party brand names"
            );
        }
    }

    #[test]
    fn fill_handles_escaped_braces_and_prevents_re_expansion() {
        // Escaped literal braces {{ and }}
        assert_eq!(fill("{{literal}}", &[]), "{literal}");
        assert_eq!(fill("{{{n}}}", &[("n", "42")]), "{42}");
        assert_eq!(
            fill("{{ {a} }} -> {{b}}", &[("a", "1"), ("b", "2")]),
            "{ 1 } -> {b}"
        );

        // Sequential placeholder values must never be re-expanded by later pairs
        assert_eq!(
            fill(
                "{first} then {second}",
                &[("first", "{second}"), ("second", "BOOM")]
            ),
            "{second} then BOOM"
        );
        assert_eq!(
            fill("{a} {b}", &[("a", "{{escaped}}"), ("b", "{a}")]),
            "{{escaped}} {a}"
        );

        // Unknown placeholders, unmatched braces, and UTF-8 text pass through safely
        assert_eq!(
            fill("中文 {known} {unknown} }", &[("known", "测试")]),
            "中文 测试 {unknown} }"
        );
    }
}
