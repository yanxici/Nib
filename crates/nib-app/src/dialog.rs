use std::path::PathBuf;

use crate::document::{Encoding, LineEnding};
use crate::updater::PreparedUpdate;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Tone {
    Info,
    Warning,
    Danger,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ButtonStyle {
    Primary,
    Neutral,
    Destructive,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Response {
    Accept,
    Decline,
    Cancel,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum UnsavedNext {
    CloseTab(usize),
    CloseBatch { keep: Option<usize> },
    CloseWindow,
    InstallUpdate(PreparedUpdate),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Intent {
    Notice,
    ReloadExternal(usize),
    InstallUpdate(PreparedUpdate),
    Unsaved(UnsavedNext),
    Encoding(EncodingAction),
    ReplaceInFiles { generation: u64 },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum EncodingAction {
    Reopen(Encoding),
    Save {
        path: Option<PathBuf>,
        encoding: Encoding,
        line_ending: LineEnding,
        allow_lossy: bool,
    },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Button {
    pub label: String,
    pub style: ButtonStyle,
    pub response: Response,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Dialog {
    pub title: String,
    pub body: String,
    pub tone: Tone,
    pub buttons: Vec<Button>,
    selected: usize,
    pub intent: Intent,
}

impl Dialog {
    pub fn notice(title: impl Into<String>, body: impl Into<String>, tone: Tone) -> Self {
        Self {
            title: title.into(),
            body: body.into(),
            tone,
            buttons: vec![Button {
                label: "知道了".to_string(),
                style: ButtonStyle::Primary,
                response: Response::Accept,
            }],
            selected: 0,
            intent: Intent::Notice,
        }
    }

    pub fn confirm(
        title: impl Into<String>,
        body: impl Into<String>,
        tone: Tone,
        confirm_label: &str,
        intent: Intent,
    ) -> Self {
        Self {
            title: title.into(),
            body: body.into(),
            tone,
            buttons: vec![
                Button {
                    label: "取消".to_string(),
                    style: ButtonStyle::Neutral,
                    response: Response::Cancel,
                },
                Button {
                    label: confirm_label.to_string(),
                    style: ButtonStyle::Primary,
                    response: Response::Accept,
                },
            ],
            selected: 1,
            intent,
        }
    }

    pub fn unsaved(title: impl Into<String>, body: impl Into<String>, next: UnsavedNext) -> Self {
        Self {
            title: title.into(),
            body: body.into(),
            tone: Tone::Warning,
            buttons: vec![
                Button {
                    label: "取消".to_string(),
                    style: ButtonStyle::Neutral,
                    response: Response::Cancel,
                },
                Button {
                    label: "不保存".to_string(),
                    style: ButtonStyle::Destructive,
                    response: Response::Decline,
                },
                Button {
                    label: "保存".to_string(),
                    style: ButtonStyle::Primary,
                    response: Response::Accept,
                },
            ],
            selected: 2,
            intent: Intent::Unsaved(next),
        }
    }

    pub fn selected(&self) -> usize {
        self.selected
    }

    pub fn select(&mut self, index: usize) {
        if index < self.buttons.len() {
            self.selected = index;
        }
    }

    pub fn move_selection(&mut self, delta: isize) {
        let count = self.buttons.len();
        if count == 0 {
            return;
        }
        let count = count as isize;
        let next = (self.selected as isize + delta).rem_euclid(count);
        self.selected = next as usize;
    }

    pub fn activation(&self, index: usize) -> Option<(Intent, Response)> {
        self.buttons
            .get(index)
            .map(|button| (self.intent.clone(), button.response))
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl Rect {
    pub fn contains(self, x: f32, y: f32) -> bool {
        x >= self.x && x < self.x + self.width && y >= self.y && y < self.y + self.height
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Layout {
    pub panel: Rect,
    pub body_top: f32,
    pub body_height: f32,
    pub footer_top: f32,
    pub buttons: Vec<Rect>,
}

impl Layout {
    const BUTTON_WIDTH: f32 = 90.0;
    const BUTTON_HEIGHT: f32 = 32.0;
    const BUTTON_GAP: f32 = 8.0;
    const EDGE_PAD: f32 = 24.0;
    const BODY_TOP_INSET: f32 = 66.0;
    const BODY_BOTTOM_GAP: f32 = 24.0;

    pub fn new(
        viewport_width: f32,
        viewport_height: f32,
        button_count: usize,
        panel_width: f32,
        panel_height: f32,
    ) -> Self {
        let panel = Rect {
            x: ((viewport_width - panel_width) * 0.5).round(),
            y: ((viewport_height - panel_height) * 0.5).round(),
            width: panel_width,
            height: panel_height,
        };
        let footer_top = panel.y + panel.height - Self::EDGE_PAD - Self::BUTTON_HEIGHT;
        let body_top = panel.y + Self::BODY_TOP_INSET;
        let body_height = (footer_top - Self::BODY_BOTTOM_GAP - body_top).max(0.0);
        let right = panel.x + panel.width - Self::EDGE_PAD;
        let mut buttons = Vec::with_capacity(button_count);
        for index in 0..button_count {
            let offset = (button_count - 1 - index) as f32;
            buttons.push(Rect {
                x: right - Self::BUTTON_WIDTH - offset * (Self::BUTTON_WIDTH + Self::BUTTON_GAP),
                y: footer_top,
                width: Self::BUTTON_WIDTH,
                height: Self::BUTTON_HEIGHT,
            });
        }
        Self {
            panel,
            body_top,
            body_height,
            footer_top,
            buttons,
        }
    }

    pub fn button_at(&self, x: f32, y: f32) -> Option<usize> {
        self.buttons.iter().position(|rect| rect.contains(x, y))
    }
}

#[cfg(test)]
mod tests {
    use super::{ButtonStyle, Dialog, Intent, Layout, Response, Tone, UnsavedNext};
    use crate::updater::PreparedUpdate;
    use std::path::PathBuf;

    fn prepared_update() -> PreparedUpdate {
        PreparedUpdate {
            version: "0.2.0".to_string(),
            asset_path: PathBuf::from("NibSetup.exe"),
            portable: false,
            sha256_verified: true,
        }
    }

    #[test]
    fn unsaved_dialog_orders_actions_and_maps_each_response() {
        let dialog = Dialog::unsaved(
            "保存更改？",
            "“document.rs”有未保存的更改。",
            UnsavedNext::CloseTab(3),
        );

        let labels: Vec<_> = dialog
            .buttons
            .iter()
            .map(|button| button.label.as_str())
            .collect();
        assert_eq!(labels, ["取消", "不保存", "保存"]);
        assert_eq!(dialog.buttons[0].style, ButtonStyle::Neutral);
        assert_eq!(dialog.buttons[1].style, ButtonStyle::Destructive);
        assert_eq!(dialog.buttons[2].style, ButtonStyle::Primary);
        assert_eq!(dialog.selected(), 2);

        assert_eq!(
            dialog.activation(0),
            Some((Intent::Unsaved(UnsavedNext::CloseTab(3)), Response::Cancel))
        );
        assert_eq!(
            dialog.activation(1),
            Some((Intent::Unsaved(UnsavedNext::CloseTab(3)), Response::Decline))
        );
        assert_eq!(
            dialog.activation(2),
            Some((Intent::Unsaved(UnsavedNext::CloseTab(3)), Response::Accept))
        );
        assert_eq!(dialog.activation(3), None);
    }

    #[test]
    fn update_confirmation_defaults_to_primary_and_wraps_keyboard_focus() {
        let prepared = prepared_update();
        let mut dialog = Dialog::confirm(
            "应用内更新",
            "Nib v0.2.0 已下载就绪。",
            Tone::Info,
            "立即更新",
            Intent::InstallUpdate(prepared.clone()),
        );

        assert_eq!(dialog.selected(), 1);
        assert_eq!(
            dialog.activation(1),
            Some((Intent::InstallUpdate(prepared), Response::Accept))
        );

        dialog.move_selection(1);
        assert_eq!(dialog.selected(), 0);
        dialog.move_selection(-1);
        assert_eq!(dialog.selected(), 1);
    }

    #[test]
    fn notice_has_a_single_primary_acknowledgement() {
        let dialog = Dialog::notice("打开失败", "暂不支持非 UTF-8/UTF-16 编码", Tone::Warning);

        assert_eq!(dialog.buttons.len(), 1);
        assert_eq!(dialog.buttons[0].label, "知道了");
        assert_eq!(dialog.buttons[0].style, ButtonStyle::Primary);
        assert_eq!(
            dialog.activation(0),
            Some((Intent::Notice, Response::Accept))
        );
    }

    #[test]
    fn confirm_dialog_offers_outline_cancel_and_primary_action() {
        let mut dialog = Dialog::confirm(
            "文件已在磁盘上更改",
            "“main.rs”已在磁盘上被修改，是否重新加载？",
            Tone::Warning,
            "重新加载",
            Intent::ReloadExternal(2),
        );

        let labels: Vec<_> = dialog
            .buttons
            .iter()
            .map(|button| button.label.as_str())
            .collect();
        assert_eq!(labels, ["取消", "重新加载"]);
        assert_eq!(dialog.buttons[0].style, ButtonStyle::Neutral);
        assert_eq!(dialog.buttons[1].style, ButtonStyle::Primary);
        assert_eq!(dialog.selected(), 1);

        dialog.select(9);
        assert_eq!(dialog.selected(), 1);
        dialog.select(0);
        assert_eq!(dialog.selected(), 0);
        dialog.move_selection(-1);
        assert_eq!(dialog.selected(), 1);
    }

    #[test]
    fn dialog_layout_centers_panel_and_hit_tests_right_aligned_buttons() {
        let layout = Layout::new(1280.0, 720.0, 3, 460.0, 268.0);

        assert_eq!(
            layout.panel,
            super::Rect {
                x: 410.0,
                y: 226.0,
                width: 460.0,
                height: 268.0,
            }
        );
        assert_eq!(
            layout.buttons[2],
            super::Rect {
                x: 756.0,
                y: 438.0,
                width: 90.0,
                height: 32.0,
            }
        );
        assert_eq!(layout.button_at(801.0, 454.0), Some(2));
        assert_eq!(layout.button_at(100.0, 100.0), None);
        assert!(layout.body_top >= layout.panel.y);
        assert!(layout.body_top + layout.body_height <= layout.footer_top);
        assert!(layout.footer_top + 32.0 <= layout.panel.y + layout.panel.height);
    }
}
