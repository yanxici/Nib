use slint::ComponentHandle;

use crate::{MainWindow, Theme};

pub fn apply(ui: &MainWindow, dark: bool) {
    ui.global::<Theme>().set_dark(dark);
}

pub fn set_scale(ui: &MainWindow, scale: f32) {
    ui.global::<Theme>().set_scale(scale.max(0.5));
}

pub fn is_dark(ui: &MainWindow) -> bool {
    ui.global::<Theme>().get_dark()
}
