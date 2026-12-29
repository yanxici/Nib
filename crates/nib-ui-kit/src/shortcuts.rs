use std::collections::BTreeMap;

use crate::i18n::Key;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ActionId {
    NewDoc,
    OpenFile,
    Save,
    SaveAs,
    CloseTab,
    Find,
    CycleViewMode,
    ToggleFocus,
    ToggleTheme,
    ToggleSidebar,
    OpenSettings,
    ExportHtml,
    MdBold,
    MdItalic,
    MdHeading1,
    MdHeading2,
    MdHeading3,
}

#[derive(Clone, Copy, Debug)]
pub struct ShortcutDef {
    pub id: ActionId,
    pub code: &'static str,
    pub default: &'static str,
    pub label: Key,
}

pub const SHORTCUTS: &[ShortcutDef] = &[
    ShortcutDef {
        id: ActionId::NewDoc,
        code: "newDoc",
        default: "Ctrl+N",
        label: Key::ShortcutNewDoc,
    },
    ShortcutDef {
        id: ActionId::OpenFile,
        code: "openFile",
        default: "Ctrl+O",
        label: Key::ShortcutOpenFile,
    },
    ShortcutDef {
        id: ActionId::Save,
        code: "save",
        default: "Ctrl+S",
        label: Key::ShortcutSave,
    },
    ShortcutDef {
        id: ActionId::SaveAs,
        code: "saveAs",
        default: "Ctrl+Shift+S",
        label: Key::ShortcutSaveAs,
    },
    ShortcutDef {
        id: ActionId::CloseTab,
        code: "closeTab",
        default: "Ctrl+W",
        label: Key::ShortcutCloseTab,
    },
    ShortcutDef {
        id: ActionId::Find,
        code: "find",
        default: "Ctrl+F",
        label: Key::ShortcutFind,
    },
    ShortcutDef {
        id: ActionId::CycleViewMode,
        code: "cycleViewMode",
        default: "Ctrl+/",
        label: Key::ShortcutCycleViewMode,
    },
    ShortcutDef {
        id: ActionId::ToggleFocus,
        code: "toggleFocus",
        default: "Ctrl+Shift+Z",
        label: Key::ShortcutToggleFocus,
    },
    ShortcutDef {
        id: ActionId::ToggleTheme,
        code: "toggleTheme",
        default: "Ctrl+Shift+D",
        label: Key::ShortcutToggleTheme,
    },
    ShortcutDef {
        id: ActionId::ToggleSidebar,
        code: "toggleSidebar",
        default: "Ctrl+Shift+B",
        label: Key::ShortcutToggleSidebar,
    },
    ShortcutDef {
        id: ActionId::OpenSettings,
        code: "openSettings",
        default: "Ctrl+,",
        label: Key::ShortcutOpenSettings,
    },
    ShortcutDef {
        id: ActionId::ExportHtml,
        code: "exportHtml",
        default: "Ctrl+Shift+E",
        label: Key::ShortcutExportHtml,
    },
    ShortcutDef {
        id: ActionId::MdBold,
        code: "mdBold",
        default: "Ctrl+B",
        label: Key::ShortcutMdBold,
    },
    ShortcutDef {
        id: ActionId::MdItalic,
        code: "mdItalic",
        default: "Ctrl+I",
        label: Key::ShortcutMdItalic,
    },
    ShortcutDef {
        id: ActionId::MdHeading1,
        code: "mdHeading1",
        default: "Ctrl+1",
        label: Key::ShortcutMdHeading1,
    },
    ShortcutDef {
        id: ActionId::MdHeading2,
        code: "mdHeading2",
        default: "Ctrl+2",
        label: Key::ShortcutMdHeading2,
    },
    ShortcutDef {
        id: ActionId::MdHeading3,
        code: "mdHeading3",
        default: "Ctrl+3",
        label: Key::ShortcutMdHeading3,
    },
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Chord {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    pub key: String,
}

impl Chord {
    pub fn new(ctrl: bool, shift: bool, alt: bool, key: &str) -> Self {
        let key = match key.trim().to_lowercase().as_str() {
            "arrowleft" => "left",
            "arrowright" => "right",
            "arrowup" => "up",
            "arrowdown" => "down",
            "esc" => "escape",
            "return" => "enter",
            "comma" => ",",
            "slash" => "/",
            "plus" => "+",
            other => other,
        }
        .to_owned();
        Self {
            ctrl,
            shift,
            alt,
            key,
        }
    }

    pub fn parse(combo: &str) -> Option<Self> {
        let combo = combo.trim();
        // A trailing "++" is a separator followed by a literal plus key.
        let plus = combo.strip_suffix("++");
        let mut key = plus.map(|_| "+");
        let mut ctrl = false;
        let mut shift = false;
        let mut alt = false;
        for part in plus.unwrap_or(combo).split('+').map(str::trim) {
            let modifier = match part.to_ascii_lowercase().as_str() {
                "ctrl" | "control" | "cmd" | "meta" | "command" => &mut ctrl,
                "shift" => &mut shift,
                "alt" | "option" => &mut alt,
                "" => return None,
                _ => {
                    if key.is_some() || part.contains(char::is_whitespace) {
                        return None;
                    }
                    key = Some(part);
                    continue;
                }
            };
            if *modifier {
                return None;
            }
            *modifier = true;
        }
        if !ctrl && !alt {
            return None;
        }
        Some(Self::new(ctrl, shift, alt, key?))
    }

    pub fn recorded(&self) -> Option<String> {
        let mut text = String::new();
        if self.ctrl {
            text.push_str("Ctrl+");
        }
        if self.shift {
            text.push_str("Shift+");
        }
        if self.alt {
            text.push_str("Alt+");
        }
        let mut chars = self.key.chars();
        text.extend(chars.next()?.to_uppercase());
        text.extend(chars);
        (Self::parse(&text).as_ref() == Some(self)).then_some(text)
    }

    fn reserved(&self) -> bool {
        self.ctrl
            && !self.alt
            && !self.shift
            && matches!(self.key.as_str(), "c" | "v" | "x" | "a" | "z" | "y")
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum ShortcutError {
    Invalid(Key),
    Reserved {
        action: Key,
        chord: String,
    },
    Conflict {
        action: Key,
        other: Key,
        chord: String,
    },
}

pub fn shortcut_def(id: ActionId) -> &'static ShortcutDef {
    SHORTCUTS
        .iter()
        .find(|def| def.id == id)
        .expect("missing shortcut definition")
}

type Overrides = BTreeMap<String, String>;

fn resolved_value<'a>(overrides: &'a Overrides, def: &ShortcutDef) -> (&'a str, Chord) {
    if let Some(value) = overrides.get(def.code)
        && let Some(chord) = Chord::parse(value)
        && !chord.reserved()
    {
        return (value, chord);
    }
    (
        def.default,
        Chord::parse(def.default).expect("invalid default shortcut"),
    )
}

pub fn effective(overrides: &Overrides, id: ActionId) -> String {
    resolved_value(overrides, shortcut_def(id)).0.to_owned()
}

pub fn effective_chord(overrides: &Overrides, id: ActionId) -> Chord {
    resolved_value(overrides, shortcut_def(id)).1
}

pub fn validate(overrides: &Overrides) -> Result<(), ShortcutError> {
    let mut seen = Vec::new();
    for def in SHORTCUTS {
        let value = overrides.get(def.code).map_or(def.default, String::as_str);
        let chord = Chord::parse(value).ok_or(ShortcutError::Invalid(def.label))?;
        if chord.reserved() {
            return Err(ShortcutError::Reserved {
                action: def.label,
                chord: value.into(),
            });
        }
        if let Some((_, other)) = seen.iter().find(|(bound, _)| bound == &chord) {
            return Err(ShortcutError::Conflict {
                action: def.label,
                other: *other,
                chord: value.into(),
            });
        }
        seen.push((chord, def.label));
    }
    Ok(())
}

pub struct Bindings(Vec<(ActionId, Chord)>);

impl Bindings {
    pub fn resolve(overrides: &Overrides) -> Self {
        Self(
            SHORTCUTS
                .iter()
                .map(|def| (def.id, resolved_value(overrides, def).1))
                .collect(),
        )
    }

    pub fn lookup(&self, chord: &Chord) -> Option<ActionId> {
        self.0
            .iter()
            .find_map(|(id, bound)| (bound == chord).then_some(*id))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_unique_and_dispatch_every_action() {
        let overrides = Overrides::new();
        assert_eq!(validate(&overrides), Ok(()));
        let bindings = Bindings::resolve(&overrides);
        assert_eq!(SHORTCUTS.len(), 17);
        for def in SHORTCUTS {
            let chord = effective_chord(&overrides, def.id);
            assert_eq!(chord.recorded().as_deref(), Some(def.default));
            assert_eq!(bindings.lookup(&chord), Some(def.id));
            assert_eq!(
                SHORTCUTS
                    .iter()
                    .filter(|other| other.code == def.code)
                    .count(),
                1
            );
        }
    }

    #[test]
    fn aliases_and_punctuation_record_canonically() {
        for (input, display) in [
            (" control + SHIFT + z ", "Ctrl+Shift+Z"),
            ("Cmd++", "Ctrl++"),
            ("Command+comma", "Ctrl+,"),
            ("Meta+/", "Ctrl+/"),
            ("Option+ArrowLeft", "Alt+Left"),
            ("Alt+arrowright", "Alt+Right"),
            ("Alt+ArrowUp", "Alt+Up"),
            ("Alt+arrowdown", "Alt+Down"),
            ("Alt+Ctrl+Shift+F12", "Ctrl+Shift+Alt+F12"),
        ] {
            let chord = Chord::parse(input).unwrap();
            assert_eq!(chord.recorded().as_deref(), Some(display));
            assert_eq!(Chord::parse(display), Some(chord));
        }
    }

    #[test]
    fn rejects_missing_modifiers_and_malformed_chords() {
        for bad in [
            "",
            "N",
            "Shift+N",
            "Ctrl",
            "Alt+Shift",
            "Ctrl+",
            "+Alt+N",
            "Ctrl+++",
            "Ctrl++N",
            "Ctrl+N++",
            "Ctrl+N+O",
            "Ctrl+N O",
            "Cmd+Ctrl+N",
        ] {
            assert_eq!(Chord::parse(bad), None, "{bad}");
            let overrides = Overrides::from([("save".into(), bad.into())]);
            assert_eq!(
                validate(&overrides),
                Err(ShortcutError::Invalid(Key::ShortcutSave))
            );
        }
        assert_eq!(Chord::new(false, true, false, "a").recorded(), None);
        assert_eq!(Chord::new(true, false, false, "shift").recorded(), None);
    }

    #[test]
    fn conflicts_name_both_actions_after_normalization() {
        let overrides = Overrides::from([("save".into(), "Cmd+n".into())]);
        assert_eq!(
            validate(&overrides),
            Err(ShortcutError::Conflict {
                action: Key::ShortcutSave,
                other: Key::ShortcutNewDoc,
                chord: "Cmd+n".into()
            })
        );
    }

    #[test]
    fn reserved_editing_keys_never_dispatch() {
        for value in [
            "Ctrl+C", "Ctrl+V", "Ctrl+X", "Ctrl+A", "Ctrl+Z", "Ctrl+Y", "Meta+c",
        ] {
            let overrides = Overrides::from([("save".into(), value.into())]);
            assert_eq!(
                validate(&overrides),
                Err(ShortcutError::Reserved {
                    action: Key::ShortcutSave,
                    chord: value.into()
                })
            );
            assert_eq!(
                Bindings::resolve(&overrides).lookup(&Chord::parse(value).unwrap()),
                None
            );
            assert_eq!(effective(&overrides, ActionId::Save), "Ctrl+S");
        }
    }

    #[test]
    fn invalid_override_falls_back_without_losing_valid_bindings() {
        let overrides = Overrides::from([
            ("save".into(), "Alt+Left".into()),
            ("find".into(), "Shift+F".into()),
        ]);
        let bindings = Bindings::resolve(&overrides);
        assert_eq!(effective(&overrides, ActionId::Save), "Alt+Left");
        assert_eq!(effective(&overrides, ActionId::Find), "Ctrl+F");
        assert_eq!(
            bindings.lookup(&Chord::new(false, false, true, "ArrowLeft")),
            Some(ActionId::Save)
        );
        assert_eq!(bindings.lookup(&Chord::parse("Ctrl+S").unwrap()), None);
        assert_eq!(
            bindings.lookup(&Chord::parse("Ctrl+F").unwrap()),
            Some(ActionId::Find)
        );
    }
}
