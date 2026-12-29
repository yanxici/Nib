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
    "Consolas".to_owned()
}
