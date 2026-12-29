use std::collections::BTreeMap;

use nib_ui_kit::{
    i18n::{Locale, fill, t, Key},
    shortcuts::{Chord, ShortcutDef, ShortcutError, validate},
    ui_kit::*,
};

/// Transient UI state for the Settings → Shortcuts editor. Kept out of
/// `WorkspaceView` so the view struct does not grow with per-input entities.
#[derive(Default)]
pub struct SettingsUiState {
    pub inputs: BTreeMap<&'static str, Entity<InputState>>,
    pub error: Option<String>,
    pub scroll: ScrollHandle,
}

/// Localized, human-readable copy for a shortcut validation error.
pub fn shortcut_error_text(lang: Locale, err: ShortcutError) -> String {
    match err {
        ShortcutError::Invalid(action) => fill(
            t(lang, Key::ShortcutInvalidAction),
            &[("action", t(lang, action))],
        ),
        ShortcutError::Reserved { action, chord } => fill(
            t(lang, Key::ShortcutReservedAction),
            &[("action", t(lang, action)), ("chord", &chord)],
        ),
        ShortcutError::Conflict {
            action,
            other,
            chord,
        } => fill(
            t(lang, Key::ShortcutTaken),
            &[
                ("action", t(lang, action)),
                ("other", t(lang, other)),
                ("chord", &chord),
            ],
        ),
    }
}

/// Validate `value` for `def` against the full override map. On success the
/// override map is updated (removing entries that equal the default so the
/// persisted JSON stays clean) and the canonical chord text is returned.
/// On failure `overrides` is left completely untouched.
pub fn commit_override(
    overrides: &mut BTreeMap<String, String>,
    def: &ShortcutDef,
    value: &str,
) -> Result<String, ShortcutError> {
    let trimmed = value.trim();
    let mut candidate = overrides.clone();
    candidate.insert(def.code.to_owned(), trimmed.to_owned());
    validate(&candidate)?;
    let chord = Chord::parse(trimmed).expect("validated shortcut must parse");
    let canonical = chord.recorded().unwrap_or_else(|| def.default.to_owned());
    if canonical == def.default {
        overrides.remove(def.code);
    } else {
        overrides.insert(def.code.to_owned(), canonical.clone());
    }
    Ok(canonical)
}

#[cfg(test)]
mod tests {
    use super::*;
    use nib_ui_kit::shortcuts::SHORTCUTS;

    fn def(code: &str) -> &'static ShortcutDef {
        SHORTCUTS
            .iter()
            .find(|d| d.code == code)
            .expect("missing shortcut")
    }

    #[test]
    fn valid_override_is_stored_canonically() {
        let mut overrides = BTreeMap::new();
        let out = commit_override(&mut overrides, def("save"), " alt + k ").unwrap();
        assert_eq!(out, "Alt+K");
        assert_eq!(
            overrides.get("save").map(String::as_str),
            Some("Alt+K")
        );
    }

    #[test]
    fn setting_back_to_default_removes_override() {
        let mut overrides = BTreeMap::from([("save".to_owned(), "Alt+K".to_owned())]);
        let out = commit_override(&mut overrides, def("save"), "Ctrl+S").unwrap();
        assert_eq!(out, "Ctrl+S");
        assert!(!overrides.contains_key("save"));
        assert!(overrides.is_empty());
    }

    #[test]
    fn conflict_is_rejected_without_touching_saved_overrides() {
        let mut overrides = BTreeMap::from([("save".to_owned(), "Alt+K".to_owned())]);
        let before = overrides.clone();
        let err = commit_override(&mut overrides, def("newDoc"), "Alt+K").unwrap_err();
        assert!(matches!(err, ShortcutError::Conflict { .. }));
        assert_eq!(overrides, before);
    }

    #[test]
    fn reserved_and_invalid_chords_are_rejected_without_mutation() {
        let mut overrides = BTreeMap::from([("save".to_owned(), "Alt+K".to_owned())]);
        let before = overrides.clone();
        let err = commit_override(&mut overrides, def("find"), "Ctrl+C").unwrap_err();
        assert!(matches!(err, ShortcutError::Reserved { .. }));
        assert_eq!(overrides, before);

        let err = commit_override(&mut overrides, def("find"), "Shift+F").unwrap_err();
        assert!(matches!(err, ShortcutError::Invalid(_)));
        assert_eq!(overrides, before);
    }

    #[test]
    fn reset_to_occupied_default_is_rejected_without_mutation() {
        // save -> Alt+K, newDoc -> Ctrl+S (occupies save's default).
        let mut overrides = BTreeMap::new();
        commit_override(&mut overrides, def("save"), "Alt+K").unwrap();
        commit_override(&mut overrides, def("newDoc"), "Ctrl+S").unwrap();
        let before = overrides.clone();

        let err = commit_override(&mut overrides, def("save"), def("save").default).unwrap_err();
        assert!(matches!(err, ShortcutError::Conflict { .. }));
        assert_eq!(overrides, before);
    }

    #[test]
    fn error_text_fills_localized_templates() {
        let lang = Locale::ZhCn;
        let invalid = shortcut_error_text(lang, ShortcutError::Invalid(Key::ShortcutSave));
        assert!(invalid.contains(t(lang, Key::ShortcutSave)));
        assert!(!invalid.contains("{action}"));

        let conflict = shortcut_error_text(
            lang,
            ShortcutError::Conflict {
                action: Key::ShortcutSave,
                other: Key::ShortcutNewDoc,
                chord: "Ctrl+N".into(),
            },
        );
        assert!(conflict.contains("Ctrl+N"));
        assert!(!conflict.contains('{'));
    }
}
