fn is_css_generic_font(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "monospace"
            | "ui-monospace"
            | "sans-serif"
            | "serif"
            | "system-ui"
            | "cursive"
            | "fantasy"
            | "emoji"
            | "math"
            | "fangsong"
    )
}

pub fn parse_font_candidates(raw: &str) -> Vec<String> {
    raw.split(',')
        .map(|part| {
            part.trim()
                .trim_matches(|ch| ch == '\'' || ch == '"')
                .trim()
        })
        .filter(|name| !name.is_empty() && !is_css_generic_font(name))
        .map(str::to_owned)
        .collect()
}

pub fn resolve_mono_font(raw: &str, available: &[String]) -> String {
    let candidates = parse_font_candidates(raw);
    if available.is_empty() {
        return candidates
            .into_iter()
            .next()
            .unwrap_or_else(|| crate::theme::FONT_MONO.to_owned());
    }
    let find_installed = |needle: &str| -> Option<String> {
        available
            .iter()
            .find(|installed| installed.eq_ignore_ascii_case(needle))
            .cloned()
    };
    for candidate in candidates {
        if let Some(found) = find_installed(&candidate) {
            return found;
        }
    }
    for fallback in [
        crate::theme::FONT_MONO,
        "Cascadia Mono",
        "Fira Code",
        "Consolas",
        "Courier New",
    ] {
        if let Some(found) = find_installed(fallback) {
            return found;
        }
    }
    crate::theme::FONT_MONO.to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_font_candidates_strips_quotes_and_generic_names() {
        assert_eq!(
            parse_font_candidates(r#" 'JetBrains Mono', "Fira Code", ui-monospace, monospace,  "#),
            vec!["JetBrains Mono", "Fira Code"]
        );
        assert!(parse_font_candidates("monospace, serif, sans-serif").is_empty());
    }

    #[test]
    fn resolve_mono_font_prefers_installed_and_falls_back_to_font_mono() {
        let expected_default = crate::theme::FONT_MONO;
        assert_eq!(resolve_mono_font("monospace", &[]), expected_default);
        assert_eq!(
            resolve_mono_font("'Custom Mono', monospace", &[]),
            "Custom Mono"
        );

        let available = vec!["Arial".to_owned(), "fira code".to_owned()];
        assert_eq!(
            resolve_mono_font("Unknown, Fira Code", &available),
            "fira code"
        );
        assert_eq!(resolve_mono_font("Unknown", &available), "fira code");

        let no_mono = vec!["Arial".to_owned(), "Segoe UI".to_owned()];
        assert_eq!(
            resolve_mono_font("Missing Mono", &no_mono),
            expected_default
        );
    }
}
