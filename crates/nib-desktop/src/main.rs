#![windows_subsystem = "windows"]

mod cli;

use std::ffi::OsString;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use cli::{CliOutcome, parse_cli_args};
use gpui_kit::component::{Root, TitleBar};
use gpui_kit::*;
use nib_ui::WorkspaceView;

const MAX_LOG_BYTES: u64 = 512 * 1024;
const ROTATE_RETRY_COOLDOWN: Duration = Duration::from_secs(30);

struct LogState {
    file: Option<fs::File>,
    len: u64,
    rotate_retry_at: Option<Instant>,
}

struct CountingWriter<'a> {
    file: &'a mut fs::File,
    written: u64,
}

impl Write for CountingWriter<'_> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let n = self.file.write(buf)?;
        self.written += n as u64;
        Ok(n)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.file.flush()
    }
}

struct RotatingFileLogger {
    path: PathBuf,
    state: Mutex<LogState>,
}

impl RotatingFileLogger {
    fn new(path: PathBuf) -> Self {
        Self {
            path,
            state: Mutex::new(LogState {
                file: None,
                len: 0,
                rotate_retry_at: None,
            }),
        }
    }

    fn try_rotate_and_reopen(&self, state: &mut LogState, open_existing: Option<fs::File>) {
        drop(open_existing);
        state.file = None;
        let rotated = self.path.with_extension("log.1");
        let _ = fs::remove_file(&rotated);
        match fs::rename(&self.path, &rotated) {
            Ok(()) => {
                state.len = 0;
                state.rotate_retry_at = None;
            }
            Err(_) => {
                // Keep appending to the current log file and back off rotation retries
                // when another Nib instance or external handle blocks rename.
                state.rotate_retry_at = Some(Instant::now() + ROTATE_RETRY_COOLDOWN);
            }
        }
        if let Ok(file) = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)
        {
            state.len = file.metadata().map(|m| m.len()).unwrap_or(0);
            state.file = Some(file);
        }
    }

    fn ensure_file(&self, state: &mut LogState) {
        if state.file.is_some() {
            if state.len < MAX_LOG_BYTES
                || state.rotate_retry_at.is_some_and(|at| Instant::now() < at)
            {
                return;
            }
            let existing = state.file.take();
            self.try_rotate_and_reopen(state, existing);
            return;
        }
        if let Some(parent) = self.path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let Ok(file) = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)
        else {
            return;
        };
        let len = file.metadata().map(|m| m.len()).unwrap_or(0);
        if len >= MAX_LOG_BYTES && !state.rotate_retry_at.is_some_and(|at| Instant::now() < at) {
            self.try_rotate_and_reopen(state, Some(file));
        } else {
            state.len = len;
            state.file = Some(file);
        }
    }
}

impl log::Log for RotatingFileLogger {
    fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
        metadata.level() <= log::Level::Warn
    }

    fn log(&self, record: &log::Record<'_>) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let Ok(mut state) = self.state.lock() else {
            return;
        };
        self.ensure_file(&mut state);
        let Some(file) = state.file.as_mut() else {
            return;
        };
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let mut writer = CountingWriter { file, written: 0 };
        let res = writeln!(
            writer,
            "[{secs}] [{}] [{}] {}",
            record.level(),
            record.target(),
            record.args()
        );
        let written = writer.written;
        if res.is_ok() {
            state.len = state.len.saturating_add(written);
        } else {
            state.file = None;
            state.len = 0;
        }
    }

    fn flush(&self) {
        if let Ok(mut state) = self.state.lock()
            && let Some(file) = state.file.as_mut()
        {
            let _ = file.flush();
        }
    }
}

fn init_file_logger() {
    let Some(dir) = nib_app_core::settings::data_dir() else {
        return;
    };
    let logger = Box::new(RotatingFileLogger::new(dir.join("nib.log")));
    if log::set_boxed_logger(logger).is_ok() {
        log::set_max_level(log::LevelFilter::Warn);
    }
}

#[cfg(target_os = "windows")]
fn attach_parent_console() {
    use windows::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
    unsafe {
        let _ = AttachConsole(ATTACH_PARENT_PROCESS);
    }
}

#[cfg(not(target_os = "windows"))]
fn attach_parent_console() {}

#[cfg(target_os = "windows")]
fn show_fatal_error_dialog(message: &str) {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};
    use windows::core::PCWSTR;

    let title: Vec<u16> = OsStr::new("Nib").encode_wide().chain(Some(0)).collect();
    let body: Vec<u16> = OsStr::new(message).encode_wide().chain(Some(0)).collect();
    unsafe {
        let _ = MessageBoxW(
            None,
            PCWSTR(body.as_ptr()),
            PCWSTR(title.as_ptr()),
            MB_OK | MB_ICONERROR,
        );
    }
}

#[cfg(not(target_os = "windows"))]
fn show_fatal_error_dialog(message: &str) {
    let _ = writeln!(std::io::stderr(), "{message}");
}

gpui_kit::assets::icon_assets!(
    NibIcons,
    [
        ArrowDown,
        ArrowUp,
        Binary,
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
        ExternalLink,
        Eye,
        Feather,
        File,
        FileArchive,
        FileCode,
        FileExclamationPoint,
        FileImage,
        FilePlus,
        FileSpreadsheet,
        FileText,
        Folder,
        FolderOpen,
        FolderPlus,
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
        LoaderCircle,
        Maximize2,
        Minimize2,
        Moon,
        Palette,
        PanelLeftClose,
        PanelLeftOpen,
        PenTool,
        Pencil,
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
    init_file_logger();

    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    let cwd = std::env::current_dir().ok();
    let cfg = match parse_cli_args(&args, cwd.as_deref()) {
        CliOutcome::ExitSuccess(msg) => {
            attach_parent_console();
            let _ = writeln!(std::io::stdout(), "{msg}");
            return ExitCode::SUCCESS;
        }
        CliOutcome::ExitError { code, message } => {
            attach_parent_console();
            let _ = writeln!(std::io::stderr(), "{message}");
            return ExitCode::from(code);
        }
        CliOutcome::Launch(cfg) => cfg,
    };

    let open_sample = cfg.open_sample;
    let open_welcome = cfg.open_welcome;
    let initial_paths = cfg.initial_paths;

    // Notepad-style single-window tab reuse: if a Nib instance is already running,
    // forward file-open requests to it instead of spawning separate windows.
    // Directories still open in their own workspace window when CLI args are a folder.
    let only_files = !initial_paths.is_empty() && initial_paths.iter().all(|p| p.is_file());
    let forwardable = only_files && !open_sample && !open_welcome;
    if forwardable
        && std::env::var_os("NIB_DISABLE_SINGLE_INSTANCE").is_none()
        && nib_app_core::shell_integration::forward_paths_to_running_instance(&initial_paths)
    {
        log::info!(
            "Forwarded {} path(s) to running Nib instance",
            initial_paths.len()
        );
        return ExitCode::SUCCESS;
    }

    let open_failed = Arc::new(AtomicBool::new(false));
    let open_failed_ui = open_failed.clone();

    gpui_kit::application()
        .with_assets(NibAssets)
        .run(move |cx| {
            gpui_kit::init(cx);
            if let Err(err) = cx.text_system().add_fonts(vec![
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
            ]) {
                log::error!("Failed to load embedded JetBrains Mono fonts: {err:#}");
            }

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
            let open_task = cx.open_window(options, move |window, cx| {
                let workspace = cx.new(|cx| {
                    let mut view =
                        WorkspaceView::new(cli_paths, open_sample, open_welcome, window, cx);
                    if std::env::var_os("NIB_DISABLE_SINGLE_INSTANCE").is_none() {
                        let (tx, rx) = std::sync::mpsc::channel::<Vec<PathBuf>>();
                        nib_app_core::shell_integration::start_single_instance_server(
                            move |paths| {
                                let _ = tx.send(paths);
                            },
                        );
                        view.attach_ipc_receiver(rx, window, cx);
                    }
                    view
                });
                cx.new(|cx| Root::new(workspace, window, cx))
            });
            cx.spawn(async move |cx| {
                if let Err(err) = open_task.await {
                    open_failed_ui.store(true, Ordering::Release);
                    log::error!("Failed to open Nib main window: {err:#}");
                    show_fatal_error_dialog(&format!(
                        "Nib failed to initialize the application window:\n\n{err:#}"
                    ));
                    cx.update(|cx| cx.quit());
                }
            })
            .detach();
            cx.activate(true);
        });

    if open_failed.load(Ordering::Acquire) {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}

#[cfg(test)]
mod tests {
    use super::{MAX_LOG_BYTES, NibIcons, RotatingFileLogger};
    use gpui_kit::AssetSource;
    use nib_ui::Ico;
    use std::fs;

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

    #[test]
    fn rotating_logger_keeps_appending_when_rotation_fails() {
        let dir = std::env::temp_dir().join(format!("nib_log_retry_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let log_path = dir.join("nib.log");
        let rotated_blocker = log_path.with_extension("log.1");
        // A non-empty directory at `nib.log.1` forces remove_file/rename to fail.
        fs::create_dir_all(&rotated_blocker).unwrap();
        fs::write(rotated_blocker.join("keep"), b"x").unwrap();
        fs::write(&log_path, vec![b'a'; MAX_LOG_BYTES as usize]).unwrap();

        let logger = RotatingFileLogger::new(log_path.clone());
        let record = log::Record::builder()
            .level(log::Level::Error)
            .target("test")
            .args(format_args!("kept-after-failed-rotate"))
            .build();
        log::Log::log(&logger, &record);
        log::Log::log(&logger, &record);

        let contents = fs::read_to_string(&log_path).unwrap();
        assert_eq!(contents.matches("kept-after-failed-rotate").count(), 2);
        assert!(logger.state.lock().unwrap().rotate_retry_at.is_some());
        let _ = fs::remove_dir_all(&dir);
    }
}
