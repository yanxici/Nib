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
        if code == "en-US" {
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
    pairs
        .iter()
        .fold(template.to_owned(), |text, (name, value)| {
            text.replace(&format!("{{{name}}}"), value)
        })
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
    fn locale_defaults_to_zh_cn_and_fills_templates() {
        assert_eq!(Locale::default(), Locale::ZhCn);
        assert!(placeholders::is_valid_ident("StatusWords"));
        assert_eq!(
            placeholders::names("共 {n} 字").unwrap().into_iter().collect::<Vec<_>>(),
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
        assert_eq!(t(Locale::ZhCn, Key::SettingsThemeEmerald), "翡翠绿 (Emerald)");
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
}
