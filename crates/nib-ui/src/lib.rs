mod activity_bar;
mod context_menu;
mod doc_tab;
mod file_views;
mod find;
mod hscroll;
mod live_view;
mod overlays;
mod sample;
mod shortcuts_state;
mod sidebar;
mod status_bar;
mod syntax;
mod title_bar;
mod updater_ui;
mod welcome;
mod workspace;
mod wrap_job;

pub use nib_ui_kit::icons::Ico;
pub use workspace::WorkspaceView;

#[cfg(test)]
mod tests;
