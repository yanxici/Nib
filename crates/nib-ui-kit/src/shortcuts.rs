use std::cell::RefCell;
use std::collections::BTreeMap;
use std::sync::Arc;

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
    CheckUpdate,
    ExportHtml,
    MdBold,
    MdItalic,
    MdHeading1,
    MdHeading2,
    MdHeading3,
    GoToLine,
    InsertTimestamp,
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
        id: ActionId::CheckUpdate,
        code: "checkUpdate",
        default: "Ctrl+Shift+U",
        label: Key::ShortcutCheckUpdate,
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
    ShortcutDef {
        id: ActionId::GoToLine,
        code: "goToLine",
        default: "Ctrl+G",
        label: Key::ShortcutGoToLine,
    },
    ShortcutDef {
        id: ActionId::InsertTimestamp,
        code: "insertTimestamp",
        default: "F5",
        label: Key::ShortcutInsertTimestamp,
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
        let lower = if key == " " {
            "space".to_owned()
        } else {
            key.trim().to_lowercase()
        };
        let normalized_key = match lower.as_str() {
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
        };
        let (shift, key) = if shift {
            match normalized_key {
                "`" | "~" => (false, "~"),
                "1" | "!" => (false, "!"),
                "2" | "@" => (false, "@"),
                "3" | "#" => (false, "#"),
                "4" | "$" => (false, "$"),
                "5" | "%" => (false, "%"),
                "6" | "^" => (false, "^"),
                "7" | "&" => (false, "&"),
                "8" | "*" => (false, "*"),
                "9" | "(" => (false, "("),
                "0" | ")" => (false, ")"),
                "-" | "_" => (false, "_"),
                "=" | "+" => (false, "+"),
                "[" | "{" => (false, "{"),
                "]" | "}" => (false, "}"),
                "\\" | "|" => (false, "|"),
                ";" | ":" => (false, ":"),
                "'" | "\"" => (false, "\""),
                "," | "<" => (false, "<"),
                "." | ">" => (false, ">"),
                "/" | "?" => (false, "?"),
                _ => (true, normalized_key),
            }
        } else {
            (false, normalized_key)
        };
        Self {
            ctrl,
            shift,
            alt,
            key: key.to_owned(),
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
        let key_name = key?;
        if !ctrl && !alt && !is_function_key_name(key_name) {
            return None;
        }
        let mut chord = Self::new(ctrl, shift, alt, key_name);
        // Function keys normalize to lowercase `fN` (like GPUI's `ev.keystroke.key`).
        if is_function_key_name(&chord.key) {
            chord.key = chord.key.to_ascii_lowercase();
        }
        Some(chord)
    }

    pub fn recorded(&self) -> Option<String> {
        if !self.ctrl && !self.alt && !is_function_key_name(&self.key) {
            return None;
        }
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
        let first = chars.next()?;
        if first.is_ascii_alphabetic() {
            text.push(first.to_ascii_uppercase());
        } else {
            text.push(first);
        }
        text.extend(chars);
        (Self::parse(&text).as_ref() == Some(self)).then_some(text)
    }

    pub fn reserved(&self) -> bool {
        (self.ctrl
            && !self.alt
            && !self.shift
            && matches!(
                self.key.as_str(),
                "c" | "v" | "x" | "a" | "z" | "y" | "backspace" | "delete"
            ))
            || (self.alt && !self.ctrl && !self.shift && matches!(self.key.as_str(), "f4" | "z"))
            || (!self.ctrl && !self.alt && self.key == "f3")
    }
}

fn is_function_key_name(key: &str) -> bool {
    let lower = key.to_ascii_lowercase();
    let Some(num) = lower.strip_prefix('f') else {
        return false;
    };
    matches!(num.parse::<u8>(), Ok(n) if (1..=24).contains(&n) && !num.starts_with('0'))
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

struct ResolvedSlot {
    id: ActionId,
    default_chord: Chord,
    default_text: String,
    override_choice: Option<(Chord, String)>,
}

fn resolve_all(overrides: &Overrides) -> Vec<(ActionId, Chord, String)> {
    let mut slots: Vec<ResolvedSlot> = SHORTCUTS
        .iter()
        .map(|def| {
            let default_chord = Chord::parse(def.default).expect("invalid default shortcut");
            let default_text = default_chord
                .recorded()
                .expect("invalid default shortcut display");
            let override_choice = overrides
                .get(def.code)
                .and_then(|value| Chord::parse(value))
                .filter(|chord| !chord.reserved())
                .and_then(|chord| chord.recorded().map(|text| (chord, text)));
            ResolvedSlot {
                id: def.id,
                default_chord,
                default_text,
                override_choice,
            }
        })
        .collect();

    loop {
        let mut dropped = false;
        for i in 0..slots.len() {
            let Some((ref ov_chord, _)) = slots[i].override_choice else {
                continue;
            };
            let hits_default = slots.iter().enumerate().any(|(j, other)| {
                j != i && other.override_choice.is_none() && &other.default_chord == ov_chord
            });
            if hits_default {
                slots[i].override_choice = None;
                dropped = true;
                break;
            }
        }
        if dropped {
            continue;
        }

        for i in 0..slots.len() {
            let Some((ref ov_chord, _)) = slots[i].override_choice else {
                continue;
            };
            let dup_idx = (i + 1..slots.len()).find(|&j| {
                slots[j]
                    .override_choice
                    .as_ref()
                    .is_some_and(|(other, _)| other == ov_chord)
            });
            if let Some(j) = dup_idx {
                slots[j].override_choice = None;
                dropped = true;
                break;
            }
        }
        if !dropped {
            break;
        }
    }

    slots
        .into_iter()
        .map(|slot| {
            let (chord, text) = slot
                .override_choice
                .unwrap_or((slot.default_chord, slot.default_text));
            (slot.id, chord, text)
        })
        .collect()
}

pub fn effective(overrides: &Overrides, id: ActionId) -> String {
    Bindings::resolve(overrides).entry(id).2.clone()
}

pub fn effective_chord(overrides: &Overrides, id: ActionId) -> Chord {
    Bindings::resolve(overrides).entry(id).1.clone()
}

pub fn validate(overrides: &Overrides) -> Result<(), ShortcutError> {
    let mut seen = Vec::new();
    for def in SHORTCUTS {
        let value = overrides.get(def.code).map_or(def.default, String::as_str);
        let chord = Chord::parse(value).ok_or(ShortcutError::Invalid(def.label))?;
        let canonical = chord.recorded().ok_or(ShortcutError::Invalid(def.label))?;
        if chord.reserved() {
            return Err(ShortcutError::Reserved {
                action: def.label,
                chord: canonical,
            });
        }
        if let Some((_, other)) = seen.iter().find(|(bound, _)| bound == &chord) {
            return Err(ShortcutError::Conflict {
                action: def.label,
                other: *other,
                chord: canonical,
            });
        }
        seen.push((chord, def.label));
    }
    Ok(())
}

#[derive(Clone)]
pub struct Bindings(Arc<[(ActionId, Chord, String)]>);

impl Bindings {
    pub fn resolve(overrides: &Overrides) -> Self {
        // Tooltips and key dispatch share the same table. Keep only the last configuration
        // per UI thread and compare by value so in-place edits are immediately visible.
        thread_local! {
            static LAST: RefCell<Option<(Overrides, Bindings)>> = const { RefCell::new(None) };
        }
        LAST.with_borrow_mut(|cache| {
            if let Some((previous, bindings)) = cache
                && previous == overrides
            {
                return bindings.clone();
            }
            let bindings = Self(resolve_all(overrides).into());
            *cache = Some((overrides.clone(), bindings.clone()));
            bindings
        })
    }

    fn entry(&self, id: ActionId) -> &(ActionId, Chord, String) {
        self.0
            .iter()
            .find(|(slot_id, _, _)| *slot_id == id)
            .expect("missing shortcut definition")
    }

    pub fn lookup(&self, chord: &Chord) -> Option<ActionId> {
        self.0
            .iter()
            .find_map(|(id, bound, _)| (bound == chord).then_some(*id))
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
        assert_eq!(SHORTCUTS.len(), 20);
        assert_eq!(effective(&overrides, ActionId::CheckUpdate), "Ctrl+Shift+U");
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
                chord: "Ctrl+N".into()
            })
        );
    }

    #[test]
    fn reserved_editing_keys_never_dispatch() {
        for (value, canonical) in [
            ("Ctrl+C", "Ctrl+C"),
            ("Ctrl+V", "Ctrl+V"),
            ("Ctrl+X", "Ctrl+X"),
            ("Ctrl+A", "Ctrl+A"),
            ("Ctrl+Z", "Ctrl+Z"),
            ("Ctrl+Y", "Ctrl+Y"),
            ("Meta+c", "Ctrl+C"),
        ] {
            let overrides = Overrides::from([("save".into(), value.into())]);
            assert_eq!(
                validate(&overrides),
                Err(ShortcutError::Reserved {
                    action: Key::ShortcutSave,
                    chord: canonical.into()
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

    #[test]
    fn shift_digit_and_symbol_normalize_like_windows_keyboard() {
        for (shifted_digit, symbol) in [
            ("Ctrl+Shift+`", "Ctrl+~"),
            ("Ctrl+Shift+1", "Ctrl+!"),
            ("Ctrl+Shift+2", "Ctrl+@"),
            ("Ctrl+Shift+3", "Ctrl+#"),
            ("Ctrl+Shift+4", "Ctrl+$"),
            ("Ctrl+Shift+5", "Ctrl+%"),
            ("Ctrl+Shift+6", "Ctrl+^"),
            ("Ctrl+Shift+7", "Ctrl+&"),
            ("Ctrl+Shift+8", "Ctrl+*"),
            ("Ctrl+Shift+9", "Ctrl+("),
            ("Ctrl+Shift+0", "Ctrl+)"),
            ("Ctrl+Shift+-", "Ctrl+_"),
            ("Ctrl+Shift+=", "Ctrl++"),
            ("Ctrl+Shift+[", "Ctrl+{"),
            ("Ctrl+Shift+]", "Ctrl+}"),
            ("Ctrl+Shift+\\", "Ctrl+|"),
            ("Ctrl+Shift+;", "Ctrl+:"),
            ("Ctrl+Shift+'", "Ctrl+\""),
            ("Ctrl+Shift+,", "Ctrl+<"),
            ("Ctrl+Shift+.", "Ctrl+>"),
            ("Ctrl+Shift+/", "Ctrl+?"),
        ] {
            let from_digit = Chord::parse(shifted_digit).unwrap();
            let from_symbol = Chord::parse(symbol).unwrap();
            assert_eq!(from_digit, from_symbol, "{shifted_digit} vs {symbol}");
            assert!(!from_digit.shift);
            assert_eq!(from_digit.recorded().as_deref(), Some(symbol));
        }

        let from_new = Chord::new(true, true, false, "4");
        let from_event = Chord::new(true, false, false, "$");
        assert_eq!(from_new, from_event);
        assert_eq!(from_new.recorded().as_deref(), Some("Ctrl+$"));

        // Conflict detection catches Ctrl+Shift+4 vs Ctrl+$
        let overrides = Overrides::from([
            ("save".into(), "Ctrl+Shift+4".into()),
            ("find".into(), "Ctrl+$".into()),
        ]);
        assert!(matches!(
            validate(&overrides),
            Err(ShortcutError::Conflict { .. })
        ));
    }

    #[test]
    fn non_ascii_keys_preserve_roundtrip_without_expanding() {
        let chord = Chord::new(true, false, false, "ß");
        assert_eq!(chord.recorded().as_deref(), Some("Ctrl+ß"));
        assert_eq!(Chord::parse("Ctrl+ß"), Some(chord.clone()));

        let upper_sharp_s = Chord::new(true, false, false, "ẞ");
        assert_eq!(upper_sharp_s, chord);
        assert_eq!(upper_sharp_s.recorded().as_deref(), Some("Ctrl+ß"));

        let umlaut = Chord::new(true, true, false, "ä");
        assert_eq!(umlaut.recorded().as_deref(), Some("Ctrl+Shift+ä"));
        assert_eq!(Chord::parse("Ctrl+Shift+ä"), Some(umlaut));
    }

    #[test]
    fn reserved_also_blocks_alt_f4_ctrl_backspace_and_ctrl_delete() {
        for value in ["Alt+F4", "Ctrl+Backspace", "Ctrl+Delete"] {
            let chord = Chord::parse(value).unwrap();
            assert!(chord.reserved(), "{value} must be reserved");
            let overrides = Overrides::from([("save".into(), value.into())]);
            assert_eq!(
                validate(&overrides),
                Err(ShortcutError::Reserved {
                    action: Key::ShortcutSave,
                    chord: value.into(),
                })
            );
            assert_eq!(Bindings::resolve(&overrides).lookup(&chord), None);
            assert_eq!(effective(&overrides, ActionId::Save), "Ctrl+S");
        }

        // Ctrl+Alt+F4 and Ctrl+Shift+Backspace remain available.
        assert!(!Chord::parse("Ctrl+Alt+F4").unwrap().reserved());
        assert!(!Chord::parse("Ctrl+Shift+Backspace").unwrap().reserved());
    }

    #[test]
    fn reserved_blocks_alt_z_f3_and_shift_f3() {
        for (value, canonical) in [
            ("Alt+Z", "Alt+Z"),
            ("option+z", "Alt+Z"),
            ("F3", "F3"),
            ("f3", "F3"),
            ("Shift+F3", "Shift+F3"),
            ("shift+f3", "Shift+F3"),
        ] {
            let chord = Chord::parse(value).unwrap();
            assert!(chord.reserved(), "{value} must be reserved");
            let overrides = Overrides::from([("save".into(), value.into())]);
            assert_eq!(
                validate(&overrides),
                Err(ShortcutError::Reserved {
                    action: Key::ShortcutSave,
                    chord: canonical.into(),
                })
            );
            assert_eq!(Bindings::resolve(&overrides).lookup(&chord), None);
            assert_eq!(effective(&overrides, ActionId::Save), "Ctrl+S");
        }

        // Ctrl+Alt+Z, Ctrl+F3, and Alt+F3 are not intercepted by workspace directly.
        assert!(!Chord::parse("Ctrl+Alt+Z").unwrap().reserved());
        assert!(!Chord::parse("Ctrl+F3").unwrap().reserved());
        assert!(!Chord::parse("Alt+F3").unwrap().reserved());
    }

    #[test]
    fn space_key_normalizes_and_dispatches() {
        let from_event = Chord::new(true, false, false, " ");
        let from_parse = Chord::parse("Ctrl+Space").unwrap();
        assert_eq!(from_event, from_parse);
        assert_eq!(from_event.recorded().as_deref(), Some("Ctrl+Space"));

        let overrides = Overrides::from([("save".into(), "Ctrl+Space".into())]);
        assert_eq!(validate(&overrides), Ok(()));
        assert_eq!(
            Bindings::resolve(&overrides).lookup(&from_event),
            Some(ActionId::Save)
        );
    }

    #[test]
    fn resolve_deduplicates_conflicts_and_returns_canonical_effective_text() {
        // Uncanonical valid override is canonicalized in effective().
        let overrides = Overrides::from([("save".into(), "cmd+shift+4".into())]);
        assert_eq!(effective(&overrides, ActionId::Save), "Ctrl+$");

        // Override colliding with another action's default falls back without shadowing.
        let overrides = Overrides::from([("save".into(), "Ctrl+N".into())]);
        let bindings = Bindings::resolve(&overrides);
        assert_eq!(
            bindings.lookup(&Chord::parse("Ctrl+N").unwrap()),
            Some(ActionId::NewDoc)
        );
        assert_eq!(
            bindings.lookup(&Chord::parse("Ctrl+S").unwrap()),
            Some(ActionId::Save)
        );
        assert_eq!(effective(&overrides, ActionId::Save), "Ctrl+S");

        // Two overrides colliding with each other: earlier wins, later falls back.
        let overrides = Overrides::from([
            ("newDoc".into(), "Alt+k".into()),
            ("save".into(), "alt+K".into()),
        ]);
        let bindings = Bindings::resolve(&overrides);
        assert_eq!(effective(&overrides, ActionId::NewDoc), "Alt+K");
        assert_eq!(effective(&overrides, ActionId::Save), "Ctrl+S");
        assert_eq!(
            bindings.lookup(&Chord::parse("Alt+K").unwrap()),
            Some(ActionId::NewDoc)
        );
        assert_eq!(
            bindings.lookup(&Chord::parse("Ctrl+S").unwrap()),
            Some(ActionId::Save)
        );

        // Two overrides both colliding with OpenFile's default: neither steals OpenFile's default.
        let overrides = Overrides::from([
            ("newDoc".into(), "Ctrl+O".into()),
            ("openFile".into(), "Ctrl+O".into()),
        ]);
        let bindings = Bindings::resolve(&overrides);
        assert_eq!(effective(&overrides, ActionId::NewDoc), "Ctrl+N");
        assert_eq!(effective(&overrides, ActionId::OpenFile), "Ctrl+O");
        assert_eq!(
            bindings.lookup(&Chord::parse("Ctrl+N").unwrap()),
            Some(ActionId::NewDoc)
        );
        assert_eq!(
            bindings.lookup(&Chord::parse("Ctrl+O").unwrap()),
            Some(ActionId::OpenFile)
        );

        // Valid swap remains fully honored.
        let overrides = Overrides::from([
            ("newDoc".into(), "Ctrl+S".into()),
            ("save".into(), "Ctrl+N".into()),
        ]);
        let bindings = Bindings::resolve(&overrides);
        assert_eq!(effective(&overrides, ActionId::NewDoc), "Ctrl+S");
        assert_eq!(effective(&overrides, ActionId::Save), "Ctrl+N");
        assert_eq!(
            bindings.lookup(&Chord::parse("Ctrl+S").unwrap()),
            Some(ActionId::NewDoc)
        );
        assert_eq!(
            bindings.lookup(&Chord::parse("Ctrl+N").unwrap()),
            Some(ActionId::Save)
        );
    }
}
