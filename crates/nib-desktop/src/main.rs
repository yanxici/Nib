#![windows_subsystem = "windows"]

use std::path::PathBuf;
use std::process::ExitCode;

use gpui_kit::*;
use gpui_kit::component::{Root, TitleBar};
use nib_ui::WorkspaceView;

gpui_kit::assets::icon_assets!(
    NibIcons,
    [
        ArrowDown,
        ArrowUp,
        Bold,
        BookOpen,
        Check,
        ChevronDown,
        ChevronRight,
        CircleAlert,
        CircleCheck,
        Clock3,
        Code,
        Columns2,
        Command,
        Copy,
        Download,
        Eye,
        Feather,
        File,
        FileCode,
        FilePlus,
        FileText,
        Folder,
        FolderOpen,
        FolderTree,
        Globe,
        Heading1,
        Heading2,
        Heading3,
        Info,
        Italic,
        Keyboard,
        ListTodo,
        ListTree,
        Maximize2,
        Minimize2,
        Moon,
        Palette,
        PanelLeftClose,
        PanelLeftOpen,
        PenTool,
        Plus,
        Quote,
        RefreshCw,
        Save,
        Scroll,
        Search,
        Settings,
        Sparkles,
        Sun,
        Table,
        Trash,
        TriangleAlert,
        X,
    ]
);

struct NibAssets;

impl gpui_kit::AssetSource for NibAssets {
    fn load(&self, path: &str) -> Result<Option<std::borrow::Cow<'static, [u8]>>> {
        if path.is_empty() {
            return Ok(None);
        }
        if let Some(bytes) = NibIcons.load(path)? {
            return Ok(Some(bytes));
        }
        match gpui_kit::assets::Assets.load(path) {
            Ok(found) => Ok(found),
            Err(_) => Ok(None),
        }
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut items = NibIcons.list(path)?;
        for item in gpui_kit::assets::Assets.list(path)? {
            if !items.contains(&item) {
                items.push(item);
            }
        }
        Ok(items)
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let open_sample = args.iter().any(|a| a == "--sample");
    let open_welcome = args.iter().any(|a| a == "--welcome");
    let initial_paths: Vec<PathBuf> = args
        .into_iter()
        .filter(|s| !s.starts_with('-'))
        .map(PathBuf::from)
        .collect();

    gpui_kit::application()
        .with_assets(NibAssets)
        .run(move |cx| {
            gpui_kit::init(cx);
            let _ = cx.text_system().add_fonts(vec![
                std::borrow::Cow::Borrowed(include_bytes!(
                    "../assets/fonts/JetBrainsMono-Regular.ttf"
                )),
                std::borrow::Cow::Borrowed(include_bytes!(
                    "../assets/fonts/JetBrainsMono-Bold.ttf"
                )),
                std::borrow::Cow::Borrowed(include_bytes!(
                    "../assets/fonts/JetBrainsMono-Italic.ttf"
                )),
                std::borrow::Cow::Borrowed(include_bytes!(
                    "../assets/fonts/JetBrainsMono-BoldItalic.ttf"
                )),
            ]);

            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();

            let bounds = Bounds::centered(None, size(px(1200.), px(780.)), cx);
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some("Nib".into()),
                    appears_transparent: true,
                    ..Default::default()
                }),
                ..TitleBar::window_options()
            };

            let cli_paths = initial_paths.clone();
            cx.open_window(options, move |window, cx| {
                let workspace =
                    cx.new(|cx| WorkspaceView::new(cli_paths, open_sample, open_welcome, window, cx));
                cx.new(|cx| Root::new(workspace, window, cx))
            })
            .detach_and_log_err(cx);
            cx.activate(true);
        });

    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::NibIcons;
    use gpui_kit::AssetSource;
    use nib_ui::Ico;

    #[test]
    fn nib_assets_embed_every_ico_variant() {
        for ico in Ico::ALL {
            let bytes = NibIcons
                .load(ico.path())
                .unwrap_or_else(|e| panic!("{} failed: {e:#}", ico.path()))
                .unwrap_or_else(|| panic!("{} missing from NibIcons", ico.path()));
            assert!(!bytes.is_empty());
        }
    }
}
