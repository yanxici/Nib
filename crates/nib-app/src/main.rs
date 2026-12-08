#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod atomic;
mod backup;
mod baseline;
mod completion;
mod dialog;
mod document;
mod file_search;
mod fold;
mod keyword_rules;
mod language;
mod render;
mod session;
mod settings;
mod tokens;
mod tsf;
mod updater;
mod wrap;

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::error::Error;
use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use backup::{BackupEvent, BackupService, RecoveredBackup};
use completion::CompletionService;
use document::{
    CaseMode, Document, Encoding, FileStamp, LineEnding, MoveDirection, TextChange, ViewSnapshot,
};
use file_search::{
    FileMatch, FilePreview, ReplaceRequest, SearchEvent, SearchRequest, SearchService,
};
use keyword_rules::{overlay_spans, KeywordRules};
use language::{LanguageRegistry, UdlLanguage};
use nib_core::search::{self, SearchMatch, SearchOptions};
use nib_syntax::{
    FoldRequest, FoldService, LanguageId, Style, StyleSpan, SyntaxRequest, SyntaxService,
};
use render::{
    CommandItemView, CommandPaletteView, DocumentView, Mode, Model, Renderer, SettingsRowView,
    SettingsView, TabView, TreeEntryView, UpdateSettingsView,
};
use session::{record_recent, Session};
use settings::{chord_from_key, Action, Settings};
use tsf::{TextState, Tsf, NIB_IME_DIRTY};
use windows::core::{HSTRING, PCWSTR, PWSTR};
use windows::Win32::Foundation::{
    FILETIME, HANDLE, HGLOBAL, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM,
};
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::Direct2D::{
    ID2D1DCRenderTarget, ID2D1Factory, ID2D1HwndRenderTarget, D2D1_ANTIALIAS_MODE_ALIASED,
};
use windows::Win32::Graphics::Dwm::{
    DwmFlush, DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE,
    DWMWCP_ROUND,
};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, ClientToScreen, CreateCompatibleDC, CreateDIBSection, DeleteDC,
    DeleteObject, EndPaint, GetDC, GetMonitorInfoW, InvalidateRect, MonitorFromWindow, ReleaseDC,
    ScreenToClient, SelectObject, UpdateWindow, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
    DIB_RGB_COLORS, HBITMAP, HDC, HGDIOBJ, MONITORINFO, MONITOR_DEFAULTTONEAREST, PAINTSTRUCT,
    SRCCOPY,
};
use windows::Win32::Media::{timeBeginPeriod, timeEndPeriod};
use windows::Win32::System::Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_INPROC_SERVER};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, SetClipboardData,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows::Win32::System::Ole::{OleInitialize, OleUninitialize, CF_UNICODETEXT};
use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX};
use windows::Win32::System::SystemInformation::GetSystemTimeAsFileTime;
use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
use windows::Win32::UI::Controls::Dialogs::{
    GetOpenFileNameW, GetSaveFileNameW, OFN_FILEMUSTEXIST, OFN_HIDEREADONLY, OFN_OVERWRITEPROMPT,
    OFN_PATHMUSTEXIST, OPENFILENAMEW,
};
use windows::Win32::UI::HiDpi::{
    GetDpiForSystem, GetDpiForWindow, SetProcessDpiAwarenessContext,
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    ActivateKeyboardLayout, GetFocus, GetKeyState, LoadKeyboardLayoutW, ReleaseCapture, SetCapture,
    SetFocus, KLF_ACTIVATE, KLF_SETFORPROCESS, VK_CONTROL, VK_MENU, VK_SHIFT,
};
use windows::Win32::UI::Shell::{
    DragAcceptFiles, DragFinish, DragQueryFileW, FileOpenDialog, IFileOpenDialog,
    FOS_FORCEFILESYSTEM, FOS_PICKFOLDERS, HDROP, SIGDN_FILESYSPATH,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClientRect, GetCursorPos,
    GetMessageW, GetSystemMetrics, GetWindowLongPtrW, GetWindowRect, IsZoomed, KillTimer,
    LoadCursorW, LoadIconW, PeekMessageW, PostMessageW, PostQuitMessage, RegisterClassW, SetCursor,
    SetForegroundWindow, SetTimer, SetWindowLongPtrW, SetWindowPos, ShowWindow, TranslateMessage,
    CS_HREDRAW, CS_VREDRAW, GWLP_USERDATA, HTBOTTOM, HTBOTTOMLEFT, HTBOTTOMRIGHT, HTCAPTION,
    HTCLIENT, HTLEFT, HTRIGHT, HTTOP, HTTOPLEFT, HTTOPRIGHT, IDC_ARROW, IDC_HAND, IDC_IBEAM,
    IDC_SIZEWE, MINMAXINFO, MSG, PM_REMOVE, SM_CXSCREEN, SM_CYSCREEN, SWP_FRAMECHANGED,
    SWP_NOACTIVATE, SWP_NOZORDER, SW_MINIMIZE, SW_RESTORE, SW_SHOWNOACTIVATE, WM_ACTIVATE, WM_APP,
    WM_CHAR, WM_CLOSE, WM_DESTROY, WM_DPICHANGED, WM_DROPFILES, WM_ERASEBKGND, WM_GETMINMAXINFO,
    WM_KEYDOWN, WM_KEYUP, WM_KILLFOCUS, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEHWHEEL, WM_MOUSEMOVE,
    WM_MOUSEWHEEL, WM_NCHITTEST, WM_PAINT, WM_QUIT, WM_SETCURSOR, WM_SETFOCUS, WM_SIZE,
    WM_SYSKEYDOWN, WM_SYSKEYUP, WM_TIMER, WNDCLASSW, WS_MAXIMIZEBOX, WS_MINIMIZEBOX, WS_POPUP,
    WS_SYSMENU, WS_THICKFRAME,
};
use wrap::{WrapIndex, WrapRequest, WrapService};

const VIRTUAL_TOTAL: usize = 1_000_000;
const VIRTUAL_ROWS: usize = 64;
const TITLE_HEIGHT: f32 = 40.0;
const ACTIVITY_WIDTH: f32 = 44.0;
const SIDEBAR_WIDTH: f32 = 248.0;
const SIDEBAR_MIN_WIDTH: f32 = 160.0;
const SIDEBAR_MAX_WIDTH: f32 = 420.0;
const SIDEBAR_DRAG_EDGE: f32 = 4.0;
const GUTTER_WIDTH: f32 = 48.0;
const TABBAR_HEIGHT: f32 = 0.0;
const STATUS_HEIGHT: f32 = 26.0;
const TIMER_SCROLL: usize = 1;
const TIMER_DEADLINE: usize = 2;
const TIMER_IME: usize = 3;
const TIMER_SNAPSHOT: usize = 4;
const TIMER_DISK: usize = 5;
const TIMER_SYNTAX: usize = 6;
const TIMER_UPDATE_STARTUP: usize = 7;
const TIMER_BACKUP: usize = 8;
const TIMER_SEARCH: usize = 9;
const TIMER_WRAP: usize = 10;
const TIMER_FOLD: usize = 11;
const TIMER_WORD_INDEX: usize = 12;
const TIMER_WORD_POLL: usize = 13;
const ALL_TIMERS: [usize; 13] = [
    TIMER_SCROLL,
    TIMER_DEADLINE,
    TIMER_IME,
    TIMER_SNAPSHOT,
    TIMER_DISK,
    TIMER_SYNTAX,
    TIMER_UPDATE_STARTUP,
    TIMER_BACKUP,
    TIMER_SEARCH,
    TIMER_WRAP,
    TIMER_FOLD,
    TIMER_WORD_INDEX,
    TIMER_WORD_POLL,
];
const MAX_SAMPLES: usize = 10_000;
const NIB_UPDATE_EVENT: u32 = WM_APP + 2;
const NIB_SHARED_CHANGED: u32 = WM_APP + 3;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum InsertOrigin {
    Keyboard,
    Programmatic,
}
const TSF_WINDOW_CONTEXT: usize = 2048;
const TSF_WINDOW_SAFE: usize = 512;
const SEARCH_TEXT_LIMIT_BYTES: usize = 32 * 1024 * 1024;
const SEARCH_MATCH_LIMIT: usize = 10_000;
const PROJECT_SEARCH_LIMIT: usize = 10_000;
const SYNTAX_TEXT_LIMIT_BYTES: usize = 16 * 1024 * 1024;
const SYNTAX_IDLE_MS: u64 = 350;
const SYNTAX_WINDOW_LINES: usize = 8192;
const SYNTAX_WINDOW_MARGIN: usize = 2048;
const SYNTAX_WINDOW_BUCKET: usize = 1024;
const FOLD_TEXT_LIMIT_BYTES: usize = 16 * 1024 * 1024;
const FONT_PRESETS: [f32; 5] = [10.0, 11.0, 12.0, 13.0, 15.0];
const LINE_WIDTH_PRESETS: [usize; 5] = [60, 80, 100, 120, 160];
const TREE_ENTRY_LIMIT: usize = 200;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Probe {
    Shell,
    Virtual,
    Ime,
    Capture,
    BaselineWin32,
    BaselineD2d,
    BaselineDwrite,
    BaselineD2dSoftware,
    BaselineDwriteSoftware,
    BaselineD2dDcSoftware,
    BaselineDwriteDcSoftware,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum CaptureScene {
    Code,
    Welcome,
    Multitab,
    Palette,
    Settings,
    Dialog,
    Unsaved,
    Tree,
}

struct Params {
    probe: Probe,
    scene: CaptureScene,
    dark: bool,
    theme_explicit: bool,
    out: PathBuf,
    seconds: Option<f32>,
    auto_scroll: bool,
    english: bool,
    render_software: bool,
    render_dc: bool,
    files: Vec<PathBuf>,
}

impl Params {
    fn parse() -> Self {
        let mut params = Self {
            probe: Probe::Shell,
            scene: CaptureScene::Code,
            dark: false,
            theme_explicit: false,
            out: PathBuf::from("docs/spikes/win32-d2d/nib-light.png"),
            seconds: None,
            auto_scroll: false,
            english: false,
            render_software: true,
            render_dc: true,
            files: Vec::new(),
        };
        for arg in std::env::args().skip(1) {
            if let Some(value) = arg.strip_prefix("--probe=") {
                params.probe = match value {
                    "virtual" => Probe::Virtual,
                    "ime" => Probe::Ime,
                    "capture" => Probe::Capture,
                    "baseline-win32" => Probe::BaselineWin32,
                    "baseline-d2d" => Probe::BaselineD2d,
                    "baseline-dwrite" => Probe::BaselineDwrite,
                    "baseline-d2d-software" => Probe::BaselineD2dSoftware,
                    "baseline-dwrite-software" => Probe::BaselineDwriteSoftware,
                    "baseline-d2d-dc-software" => Probe::BaselineD2dDcSoftware,
                    "baseline-dwrite-dc-software" => Probe::BaselineDwriteDcSoftware,
                    _ => Probe::Shell,
                };
            } else if let Some(value) = arg.strip_prefix("--theme=") {
                params.dark = value == "dark";
                params.theme_explicit = true;
            } else if let Some(value) = arg.strip_prefix("--scene=") {
                params.scene = match value {
                    "welcome" => CaptureScene::Welcome,
                    "multitab" => CaptureScene::Multitab,
                    "palette" => CaptureScene::Palette,
                    "settings" => CaptureScene::Settings,
                    "tree" => CaptureScene::Tree,
                    "dialog" => CaptureScene::Dialog,
                    "unsaved" => CaptureScene::Unsaved,
                    _ => CaptureScene::Code,
                };
            } else if let Some(value) = arg.strip_prefix("--out=") {
                params.out = PathBuf::from(value);
            } else if let Some(value) = arg.strip_prefix("--seconds=") {
                params.seconds = value.parse().ok();
            } else if arg == "--auto-scroll" {
                params.auto_scroll = true;
            } else if arg == "--english" {
                params.english = true;
            } else if arg == "--render=software" {
                params.render_software = true;
                params.render_dc = false;
            } else if arg == "--render=software-dc" {
                params.render_software = true;
                params.render_dc = true;
            } else if arg == "--render=hardware" {
                params.render_software = false;
                params.render_dc = false;
            } else if !arg.starts_with('-') {
                params.files.push(PathBuf::from(arg));
            }
        }
        params
    }

    fn new_window(dark: bool) -> Self {
        Self {
            probe: Probe::Shell,
            scene: CaptureScene::Code,
            dark,
            theme_explicit: true,
            out: PathBuf::from("docs/spikes/win32-d2d/nib-light.png"),
            seconds: None,
            auto_scroll: false,
            english: false,
            render_software: true,
            render_dc: true,
            files: Vec::new(),
        }
    }
}

fn memory_snapshot() -> (f64, f64) {
    let mut counters = PROCESS_MEMORY_COUNTERS_EX {
        cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
        ..Default::default()
    };
    let ok = unsafe {
        GetProcessMemoryInfo(
            GetCurrentProcess(),
            &mut counters as *mut _ as *mut _,
            counters.cb,
        )
        .is_ok()
    };
    if !ok {
        return (0.0, 0.0);
    }
    (
        counters.PrivateUsage as f64 / 1_048_576.0,
        counters.WorkingSetSize as f64 / 1_048_576.0,
    )
}

fn format_file_size(bytes: usize) -> String {
    if bytes >= 1_048_576 {
        format!("{:.1} MB", bytes as f64 / 1_048_576.0)
    } else {
        format!("{bytes} B")
    }
}

fn push_sample(samples: &mut Vec<f64>, value: f64) {
    if samples.len() < MAX_SAMPLES {
        samples.push(value);
    }
}

fn replaced_cursor_offset(
    found_start: usize,
    found_end: usize,
    old_chars: usize,
    new_chars: usize,
) -> usize {
    let replacement_chars = new_chars
        .saturating_add(found_end.saturating_sub(found_start))
        .saturating_sub(old_chars);
    found_start.saturating_add(replacement_chars)
}

fn welcome_recent_hit(
    x: f32,
    y: f32,
    editor_left: f32,
    editor_right: f32,
    editor_top: f32,
    status_top: f32,
    count: usize,
) -> Option<usize> {
    let center_x = (editor_left + editor_right) / 2.0;
    let center_y = (editor_top + status_top) / 2.0 - 58.0;
    for index in 0..count.min(3) {
        let rect = (
            center_x - 128.0 + index as f32 * 118.0,
            center_y + 146.0,
            116.0,
            20.0,
        );
        if x >= rect.0 && x < rect.0 + rect.2 && y >= rect.1 && y < rect.1 + rect.3 {
            return Some(index);
        }
    }
    None
}

fn process_age_ms() -> f64 {
    let mut creation = FILETIME::default();
    let mut exit = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    let ok = unsafe {
        GetProcessTimes(
            GetCurrentProcess(),
            &mut creation,
            &mut exit,
            &mut kernel,
            &mut user,
        )
        .is_ok()
    };
    if !ok {
        return 0.0;
    }
    let now = unsafe { GetSystemTimeAsFileTime() };
    let to_u64 =
        |value: &FILETIME| ((value.dwHighDateTime as u64) << 32) | value.dwLowDateTime as u64;
    let created = to_u64(&creation);
    let current = to_u64(&now);
    current.saturating_sub(created) as f64 / 10_000.0
}

fn boot_trace(name: &str, boot_started: Instant) {
    let Ok(path) = std::env::var("NIB_BOOT_TRACE") else {
        return;
    };
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        let _ = writeln!(
            file,
            "{name} {:.3}",
            boot_started.elapsed().as_secs_f64() * 1000.0
        );
    }
}

struct DcSurface {
    target: ID2D1DCRenderTarget,
    mem_dc: HDC,
    window_dc: std::cell::Cell<HDC>,
    dib: HBITMAP,
    old: HGDIOBJ,
    hwnd: HWND,
    use_window: bool,
    width: u32,
    height: u32,
}

impl DcSurface {
    fn new(
        factory: &ID2D1Factory,
        renderer: &Renderer,
        hwnd: HWND,
        width: u32,
        height: u32,
        scale: f32,
    ) -> Result<Self, Box<dyn Error>> {
        let use_window = std::env::var_os("NIB_DC_DIB").is_none();
        let mut mem_dc = HDC::default();
        let mut dib = HBITMAP::default();
        let mut old = HGDIOBJ::default();
        if !use_window {
            let screen = unsafe { GetDC(None) };
            mem_dc = unsafe { CreateCompatibleDC(Some(screen)) };
            let bitmap_info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: width as i32,
                    biHeight: -(height as i32),
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits = std::ptr::null_mut();
            dib = unsafe {
                CreateDIBSection(
                    Some(screen),
                    &bitmap_info,
                    DIB_RGB_COLORS,
                    &mut bits,
                    None,
                    0,
                )?
            };
            old = unsafe { SelectObject(mem_dc, HGDIOBJ(dib.0)) };
            unsafe {
                ReleaseDC(None, screen);
            }
        }
        let target = renderer.create_dc_target(factory, scale)?;
        if !use_window {
            let rect = RECT {
                left: 0,
                top: 0,
                right: width as i32,
                bottom: height as i32,
            };
            unsafe { target.BindDC(mem_dc, &rect)? };
        }
        Ok(Self {
            target,
            mem_dc,
            window_dc: std::cell::Cell::new(HDC::default()),
            dib,
            old,
            hwnd,
            use_window,
            width,
            height,
        })
    }

    fn begin(&self) {
        if self.use_window && self.window_dc.get().is_invalid() {
            let dc = unsafe { GetDC(Some(self.hwnd)) };
            let rect = RECT {
                left: 0,
                top: 0,
                right: self.width as i32,
                bottom: self.height as i32,
            };
            if !dc.is_invalid() && unsafe { self.target.BindDC(dc, &rect) }.is_ok() {
                self.window_dc.set(dc);
            }
        }
        unsafe { self.target.BeginDraw() };
    }

    fn end_draw(&self) -> windows::core::Result<()> {
        unsafe { self.target.EndDraw(None, None) }
    }

    fn blit(&self, hwnd: HWND) -> windows::core::Result<()> {
        if self.use_window {
            return Ok(());
        }
        let dc = unsafe { GetDC(Some(hwnd)) };
        unsafe {
            BitBlt(
                dc,
                0,
                0,
                self.width as i32,
                self.height as i32,
                Some(self.mem_dc),
                0,
                0,
                SRCCOPY,
            )?;
            ReleaseDC(Some(hwnd), dc);
        }
        Ok(())
    }
}

impl Drop for DcSurface {
    fn drop(&mut self) {
        unsafe {
            if !self.mem_dc.is_invalid() {
                let _ = SelectObject(self.mem_dc, self.old);
                let _ = DeleteObject(HGDIOBJ(self.dib.0));
                let _ = DeleteDC(self.mem_dc);
            }
            let window_dc = self.window_dc.get();
            if !window_dc.is_invalid() {
                ReleaseDC(Some(self.hwnd), window_dc);
            }
        }
    }
}

struct PaneState {
    top_line: usize,
    scroll_x: f32,
    max_content_px: f32,
    wrap: bool,
    wrap_index: Option<WrapIndex>,
    view: ViewSnapshot,
}

impl Default for PaneState {
    fn default() -> Self {
        Self {
            top_line: 0,
            scroll_x: 0.0,
            max_content_px: 0.0,
            wrap: false,
            wrap_index: None,
            view: ViewSnapshot::default(),
        }
    }
}

struct TabSlot {
    document: Option<Document>,
    backup_id: u64,
    panes: [PaneState; 2],
    active_pane: usize,
    split: Option<render::SplitAxis>,
    external_ack: Option<FileStamp>,
    external_missing_ack: bool,
    fold: fold::FoldState,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum TabHit {
    Tab(usize),
    Close(usize),
    Plus,
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum FindField {
    Query,
    Replace,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum CommandMode {
    Actions,
    Encoding,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum EncodingCommand {
    Reopen(Encoding),
    Convert(Encoding),
    SaveAs(Encoding),
    ToggleBom,
    LineEnding(LineEnding),
}

impl EncodingCommand {
    fn label(self) -> String {
        match self {
            Self::Reopen(encoding) => format!("以 {} 重新打开", encoding.label()),
            Self::Convert(encoding) => format!("转换为 {} 并保存", encoding.label()),
            Self::SaveAs(encoding) => format!("另存为 {}…", encoding.label()),
            Self::ToggleBom => "切换 UTF-8 BOM".to_string(),
            Self::LineEnding(line_ending) => format!("换行符改为 {}", line_ending.label()),
        }
    }
}

const ENCODINGS: [Encoding; 6] = [
    Encoding::Utf8,
    Encoding::Utf8Bom,
    Encoding::Utf16Le,
    Encoding::Utf16Be,
    Encoding::WindowsAnsi,
    Encoding::Gb18030,
];

struct SyntaxTextCache {
    revision: u64,
    base_line: usize,
    end_line: usize,
    text: Arc<str>,
}

struct Prefetched {
    settings: Settings,
    keywords: KeywordRules,
    factory: ID2D1Factory,
    renderer: Renderer,
}

struct SharedUi {
    settings: Settings,
    keywords: KeywordRules,
    recent: Vec<PathBuf>,
    epoch: u64,
}

type SharedUiRef = Rc<RefCell<SharedUi>>;

fn app_registry() -> &'static Mutex<Vec<usize>> {
    static REGISTRY: OnceLock<Mutex<Vec<usize>>> = OnceLock::new();
    REGISTRY.get_or_init(|| Mutex::new(Vec::new()))
}

fn window_registry() -> &'static Mutex<Vec<isize>> {
    static REGISTRY: OnceLock<Mutex<Vec<isize>>> = OnceLock::new();
    REGISTRY.get_or_init(|| Mutex::new(Vec::new()))
}

fn register_pointer(pointer: *mut App) {
    if let Ok(mut registry) = app_registry().lock() {
        registry.push(pointer as usize);
    }
}

fn register_window(hwnd: HWND) {
    if let Ok(mut registry) = window_registry().lock() {
        let raw = hwnd.0 as isize;
        if !registry.contains(&raw) {
            registry.push(raw);
        }
    }
}

fn unregister_window(hwnd: HWND) -> usize {
    let Ok(mut registry) = window_registry().lock() else {
        return 0;
    };
    registry.retain(|window| *window != hwnd.0 as isize);
    registry.len()
}

fn broadcast_shared_change(sender: HWND) {
    let Ok(registry) = window_registry().lock() else {
        return;
    };
    for window in registry.iter().copied() {
        if window != sender.0 as isize {
            unsafe {
                let _ = PostMessageW(
                    Some(HWND(window as *mut _)),
                    NIB_SHARED_CHANGED,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
        }
    }
}

fn prefetch_startup() -> JoinHandle<Result<Prefetched, String>> {
    std::thread::Builder::new()
        .name("nib-startup".to_string())
        .spawn(|| {
            let settings = Settings::load();
            let keywords = KeywordRules::load();
            let factory = render::factory().map_err(|error| error.to_string())?;
            let renderer = Renderer::new().map_err(|error| error.to_string())?;
            Ok(Prefetched {
                settings,
                keywords,
                factory,
                renderer,
            })
        })
        .expect("spawn startup prefetch")
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Damage {
    Full,
    Lines {
        top: usize,
        first: usize,
        last: usize,
    },
}

#[allow(clippy::too_many_arguments)]
fn edit_damage(
    before_top: usize,
    after_top: usize,
    before_dirty: bool,
    after_dirty: bool,
    before_lines: usize,
    after_lines: usize,
    overlay_open: bool,
    first: usize,
    last: usize,
) -> Damage {
    if !overlay_open
        && before_dirty == after_dirty
        && before_lines == after_lines
        && before_top == after_top
    {
        Damage::Lines {
            top: before_top,
            first,
            last,
        }
    } else {
        Damage::Full
    }
}

fn line_segment_text(text: &str, start: usize, end: usize) -> String {
    text.chars()
        .skip(start)
        .take(end.saturating_sub(start))
        .collect()
}

fn include_bracket_match(
    mut first: usize,
    mut last: usize,
    bracket: Option<((usize, usize), (usize, usize))>,
) -> (usize, usize) {
    if let Some((start, end)) = bracket {
        first = first.min(start.0).min(end.0);
        last = last.max(start.0).max(end.0);
    }
    (first, last)
}

fn tsf_window_bounds(document: &Document, cursor: usize) -> (usize, usize, usize) {
    let len = document.char_len();
    let cursor = cursor.min(len);
    let start = cursor.saturating_sub(TSF_WINDOW_CONTEXT);
    let end = (cursor + TSF_WINDOW_CONTEXT).min(len);
    (start, end, document.utf16_offset_for_char(start))
}

struct TsfWindow {
    start_utf16: usize,
    units: Vec<u16>,
    selection: (usize, usize),
    line_first: usize,
    line_starts: Vec<usize>,
    line_ends: Vec<usize>,
    line_prefix_width: f32,
    visual: Vec<tsf::VisualSegment>,
    caret_visual_row: usize,
}

fn tsf_selection_utf16(document: &Document) -> (i32, i32) {
    let cursor = document.utf16_offset_for_char(document.cursor_char_offset());
    let anchor = document.utf16_offset_for_char(document.anchor_char_offset());
    (anchor as i32, cursor as i32)
}

#[allow(clippy::too_many_arguments)]
fn desired_tsf_focus_for(
    dialog_open: bool,
    settings_open: bool,
    command_open: bool,
    project_search_open: bool,
    tree_filter_focus: bool,
    find_open: bool,
    find_focus: bool,
    goto_mode: bool,
) -> tsf::TsfFocus {
    if dialog_open || settings_open || (find_open && find_focus && goto_mode) {
        tsf::TsfFocus::None
    } else if (find_open && find_focus) || command_open || project_search_open || tree_filter_focus
    {
        tsf::TsfFocus::Overlay
    } else {
        tsf::TsfFocus::Editor
    }
}

fn apply_tsf_edits_to_string(target: &mut String, edits: &[tsf::StateEdit]) -> bool {
    if edits.is_empty() {
        return false;
    }
    let mut units: Vec<u16> = target.encode_utf16().collect();
    for edit in edits {
        let start = edit.start.min(units.len());
        let end = edit.old_end.clamp(start, units.len());
        units.splice(
            start..end,
            edit.inserted
                .iter()
                .copied()
                .filter(|c| !matches!(c, 10 | 13)),
        );
    }
    let result = String::from_utf16_lossy(&units);
    if *target == result {
        return false;
    }
    *target = result;
    true
}

fn utf16_range_to_char_range(text: &str, (start, end): (i32, i32)) -> Option<(usize, usize)> {
    let start = start.max(0) as usize;
    let end = end.max(0) as usize;
    if end <= start {
        return None;
    }
    let mut units = 0;
    let (mut first, mut last) = (0, 0);
    for ch in text.chars() {
        if units >= end {
            break;
        }
        units += ch.len_utf16();
        first += usize::from(units <= start);
        last += 1;
    }
    (last > first).then_some((first, last))
}

fn apply_tsf_edits(
    document: &mut Document,
    edits: Vec<tsf::StateEdit>,
    selection: (i32, i32),
    record_undo: bool,
) -> bool {
    if edits.is_empty() {
        document.set_selection_from_external(selection);
        return false;
    }
    let mut edits = edits.into_iter().peekable();
    let mut changed = false;
    while let Some(edit) = edits.next() {
        let selection = if edits.peek().is_some() {
            edit.selection
        } else {
            selection
        };
        let inserted = String::from_utf16_lossy(&edit.inserted);
        if document
            .replace_range_from_external(
                edit.start..edit.old_end,
                &inserted,
                selection,
                record_undo,
            )
            .is_some()
        {
            changed = true;
        }
    }
    changed
}

fn build_tsf_window(document: &Document, wrap_width: Option<usize>) -> TsfWindow {
    let cursor = document.cursor_char_offset();
    let (start, end, start_utf16) = tsf_window_bounds(document, cursor);
    let text = document.text_slice(start, end);
    let units: Vec<u16> = text.encode_utf16().collect();
    let (anchor_utf16, cursor_utf16) = tsf_selection_utf16(document);
    let start_line = document
        .position_for_char_offset(start)
        .map(|position| position.line)
        .unwrap_or(0);
    let line_start_char = document.line_start_offset(start_line).unwrap_or(start);
    let line_start_utf16 = document.utf16_offset_for_char(line_start_char);
    let line_prefix_width = if line_start_char < start {
        document
            .text_slice(line_start_char, start)
            .chars()
            .map(tsf::char_width_units)
            .sum()
    } else {
        0.0
    };
    let mut line_starts = vec![line_start_utf16];
    let mut line_ends = Vec::new();
    let mut doc_utf16 = start_utf16;
    for segment in text.split_inclusive('\n') {
        let segment_units = segment.encode_utf16().count();
        let mut content_units = segment_units;
        if segment.ends_with('\n') {
            content_units = content_units.saturating_sub(1);
            if segment.ends_with("\r\n") {
                content_units = content_units.saturating_sub(1);
            }
        }
        line_ends.push(doc_utf16 + content_units);
        doc_utf16 += segment_units;
        if segment.ends_with('\n') {
            line_starts.push(doc_utf16);
        }
    }
    while line_ends.len() < line_starts.len() {
        line_ends.push(doc_utf16);
    }
    if line_ends.is_empty() {
        line_ends.push(start_utf16);
    }
    let cursor_utf16 = cursor_utf16.max(0) as usize;
    let mut visual = Vec::with_capacity(line_starts.len());
    let mut caret_visual_row = 0usize;
    let mut row = 0usize;
    for line in start_line..start_line + line_starts.len() {
        let text = document.line_text(line);
        let segments = match wrap_width {
            Some(width) => wrap::segments_for_line(&text, width),
            None => vec![wrap::WrapSegment {
                start: 0,
                end: text.chars().count(),
            }],
        };
        let line_char_start = document.line_start_offset(line).unwrap_or(0);
        let last_segment = segments.len().saturating_sub(1);
        for (index, segment) in segments.into_iter().enumerate() {
            let start_utf16 =
                document.utf16_offset_for_char(line_char_start.saturating_add(segment.start));
            let end_utf16 =
                document.utf16_offset_for_char(line_char_start.saturating_add(segment.end));
            let contains_caret = cursor_utf16 >= start_utf16
                && (cursor_utf16 < end_utf16
                    || (cursor_utf16 == end_utf16 && index == last_segment));
            if contains_caret {
                caret_visual_row = row;
            }
            visual.push(tsf::VisualSegment {
                start: start_utf16,
                end: end_utf16,
                row,
            });
            row += 1;
        }
    }
    TsfWindow {
        start_utf16,
        units,
        selection: (anchor_utf16.max(0) as usize, cursor_utf16),
        line_first: start_line,
        line_starts,
        line_ends,
        line_prefix_width,
        visual,
        caret_visual_row,
    }
}

fn fill_tsf_window(
    document: &Document,
    state: &mut TextState,
    force: bool,
    wrap_width: Option<usize>,
) -> Option<usize> {
    let window = build_tsf_window(document, wrap_width);
    let same_bounds = state.window_start == window.start_utf16
        && state.text.len() == window.units.len()
        && state.line_first == window.line_first;
    if same_bounds && !force {
        state.selection = (
            window.selection.0.min(state.window_end) as i32,
            window.selection.1.min(state.window_end) as i32,
        );
        return None;
    }
    if same_bounds && force && state.text == window.units && state.line_starts == window.line_starts
    {
        state.selection = (
            window.selection.0.min(state.window_end) as i32,
            window.selection.1.min(state.window_end) as i32,
        );
        return None;
    }
    let old_len = state.text.len();
    state.set_window(
        window.start_utf16,
        window.units,
        window.selection,
        tsf::LineLayout {
            first: window.line_first,
            starts: window.line_starts,
            ends: window.line_ends,
            prefix_width: window.line_prefix_width,
            visual: window.visual,
            caret_visual_row: window.caret_visual_row,
        },
    );
    state.revision += 1;
    Some(old_len)
}

fn ime_commit_required(composition: Option<(i32, i32)>) -> bool {
    composition.is_some()
}

fn matching_pair(character: char) -> Option<(char, char)> {
    match character {
        '(' => Some(('(', ')')),
        '[' => Some(('[', ']')),
        '{' => Some(('{', '}')),
        '"' => Some(('"', '"')),
        '\'' => Some(('\'', '\'')),
        '`' => Some(('`', '`')),
        _ => None,
    }
}

fn auto_pair_should_skip(character: char, next: Option<char>) -> bool {
    matches!(character, ')' | ']' | '}' | '"' | '\'' | '`') && next == Some(character)
}

fn auto_pair_is_suppressed(character: char, next: Option<char>) -> bool {
    matches!(character, '"' | '\'' | '`')
        && next.is_some_and(|next| next == character || next.is_alphanumeric() || next == '_')
}

fn line_comment_token(language: LanguageId) -> Option<&'static str> {
    match language {
        LanguageId::Rust
        | LanguageId::JavaScript
        | LanguageId::TypeScript
        | LanguageId::Tsx
        | LanguageId::C
        | LanguageId::Cpp
        | LanguageId::Java
        | LanguageId::CSharp
        | LanguageId::Go
        | LanguageId::Php => Some("//"),
        LanguageId::Python | LanguageId::Toml | LanguageId::Yaml | LanguageId::Shell => Some("#"),
        LanguageId::Sql => Some("--"),
        _ => None,
    }
}

fn filter_completion_words(words: &[String], prefix: &str) -> Vec<String> {
    let mut items: Vec<String> = words
        .iter()
        .filter(|word| {
            word.len() > prefix.len()
                && word
                    .get(..prefix.len())
                    .is_some_and(|start| start.eq_ignore_ascii_case(prefix))
        })
        .cloned()
        .collect();
    items.sort_by(|left, right| left.len().cmp(&right.len()).then_with(|| left.cmp(right)));
    items.truncate(20);
    items
}

const HSCROLL_PAD_PX: f32 = 24.0;

#[allow(clippy::too_many_arguments)]
fn compute_horizontal_scroll(
    current_scroll_x: f32,
    sticky_max_content_px: f32,
    visible_max_line_px: f32,
    cursor_px: f32,
    viewport_w: f32,
    mono_advance: f32,
    follow_cursor_x: bool,
    dragging_hscroll: bool,
) -> (f32, f32, f32) {
    let natural_content_px = visible_max_line_px.max(cursor_px);
    let mut scroll_x = current_scroll_x.max(0.0);
    if follow_cursor_x {
        let margin = (mono_advance * 4.0).min(viewport_w * 0.25);
        if cursor_px < scroll_x {
            scroll_x = (cursor_px - margin).max(0.0);
        } else if cursor_px > scroll_x + viewport_w - margin {
            scroll_x = (cursor_px - viewport_w + margin).max(0.0);
        }
    }
    let next_max_content_px = if dragging_hscroll {
        sticky_max_content_px.max(natural_content_px)
    } else if scroll_x > 0.5 {
        let min_for_scroll = (scroll_x + viewport_w - HSCROLL_PAD_PX).max(0.0);
        natural_content_px.max(min_for_scroll)
    } else {
        natural_content_px
    };
    let max_scroll_x = (next_max_content_px + HSCROLL_PAD_PX - viewport_w).max(0.0);
    (
        scroll_x.clamp(0.0, max_scroll_x),
        max_scroll_x,
        next_max_content_px,
    )
}

fn read_tree_dir(path: &Path) -> Option<Vec<TreeFileEntry>> {
    let mut entries = Vec::new();
    for entry in std::fs::read_dir(path)
        .ok()?
        .flatten()
        .take(TREE_ENTRY_LIMIT)
    {
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        entries.push(TreeFileEntry {
            path: entry.path(),
            name,
            directory: file_type.is_dir(),
        });
    }
    entries.sort_by(|left, right| {
        right
            .directory
            .cmp(&left.directory)
            .then_with(|| left.name.to_lowercase().cmp(&right.name.to_lowercase()))
    });
    Some(entries)
}

fn collect_tree_rows(
    directory: &Path,
    children: &HashMap<PathBuf, Vec<TreeFileEntry>>,
    expanded: &HashSet<PathBuf>,
    filter: &str,
    depth: usize,
    rows: &mut Vec<TreeRow>,
) {
    let Some(entries) = children.get(directory) else {
        return;
    };
    for entry in entries {
        let matches = filter.is_empty() || entry.name.to_lowercase().contains(filter);
        if matches {
            rows.push(TreeRow {
                path: entry.path.clone(),
                name: entry.name.clone(),
                directory: entry.directory,
                depth,
                expanded: expanded.contains(&entry.path),
            });
        }
        if entry.directory && expanded.contains(&entry.path) {
            collect_tree_rows(&entry.path, children, expanded, filter, depth + 1, rows);
        }
    }
}

struct App {
    params: Params,
    hwnd: HWND,
    factory: ID2D1Factory,
    renderer: Renderer,
    target: Option<ID2D1HwndRenderTarget>,
    dc_surface: Option<DcSurface>,
    target_size: (u32, u32),
    target_scale: f32,
    maximize_restore: Option<RECT>,
    model: Model,
    welcome: bool,
    document: Document,
    tabs: Vec<TabSlot>,
    active_tab: usize,
    hover_tab: Option<usize>,
    hover_tab_close: bool,
    tab_scroll: f32,
    tab_drag: Option<(usize, f32, bool)>,
    closed_tabs: Vec<PathBuf>,
    workspace: Option<PathBuf>,
    title_hover: Option<render::TitleAction>,
    title_pressed: Option<render::TitleAction>,
    status_hover: Option<render::StatusTarget>,
    ui_hover: Option<render::UiButton>,
    ui_pressed: Option<render::UiButton>,
    settings_hover: Option<render::SettingsTarget>,
    settings_pressed: Option<render::SettingsTarget>,
    dialog: Option<dialog::Dialog>,
    dialog_hover: Option<usize>,
    dialog_pressed: Option<usize>,
    dialog_tab: Option<usize>,
    recent: Vec<PathBuf>,
    shared: SharedUiRef,
    session_owner: bool,
    session_enabled: bool,
    state: Option<Rc<RefCell<TextState>>>,
    overlay_state: Option<Rc<RefCell<TextState>>>,
    last_overlay_tsf_revision: u64,
    overlay_composition: Option<(usize, usize)>,
    window_focused: bool,
    tsf: Option<Tsf>,
    tsf_error: Option<String>,
    com_initialized: bool,
    snapshot_path: PathBuf,
    boot_started: Instant,
    pre_main_ms: f64,
    phases: Vec<(&'static str, f64)>,
    memory: Vec<(&'static str, f64, f64)>,
    first_frame_unix_ms: Option<u128>,
    first_frame_instant: Option<Instant>,
    last_frame: Option<Instant>,
    frame_ms: Vec<f64>,
    render_ms: Vec<f64>,
    input_render_ms: Vec<f64>,
    pre_ms: Vec<f64>,
    sync_ms: Vec<f64>,
    draw_ms: Vec<f64>,
    tsf_ms: Vec<f64>,
    flush_ms: Vec<f64>,
    blit_ms: Vec<f64>,
    pending_key: Option<Instant>,
    key_ms: Vec<f64>,
    line_fetches: usize,
    auto_scroll: bool,
    scale: f32,
    last_tsf_revision: u64,
    mouse_selecting: bool,
    column_anchor: Option<nib_core::Position>,
    column_cursor: Option<nib_core::Position>,
    column_selecting: bool,
    find_query: String,
    find_count: String,
    find_matches: Vec<SearchMatch>,
    find_index: usize,
    find_truncated: bool,
    find_options: SearchOptions,
    find_replace_mode: bool,
    replace_text: String,
    find_field: FindField,
    find_hover: Option<render::FindBarTarget>,
    find_pressed: Option<render::FindBarTarget>,
    find_focus: bool,
    goto_mode: bool,
    goto_text: String,
    composition_before: Option<(String, nib_core::Position, nib_core::Position)>,
    syntax: SyntaxService,
    syntax_generation: u64,
    syntax_in_flight: Option<u64>,
    syntax_lines: HashMap<usize, Vec<StyleSpan>>,
    syntax_language: Option<LanguageId>,
    syntax_revision: Option<u64>,
    syntax_visible: Option<std::ops::Range<usize>>,
    syntax_last_request: Instant,
    syntax_parse_ms: f64,
    syntax_reuse_tree: bool,
    syntax_spans: usize,
    syntax_text: Option<SyntaxTextCache>,
    syntax_requests: u64,
    syntax_text_copies: u64,
    keywords: KeywordRules,
    languages: LanguageRegistry,
    udl_language: Option<UdlLanguage>,
    udl_path: Option<PathBuf>,
    last_input: Instant,
    settings: Settings,
    command_open: bool,
    command_mode: CommandMode,
    command_query: String,
    command_selected: usize,
    settings_open: bool,
    settings_selected: usize,
    settings_scroll: f32,
    shortcut_capture: Option<Action>,
    font_size: f32,
    line_height: f32,
    mono_advance: f32,
    line_width: usize,
    sidebar_width: f32,
    sidebar_dragging: bool,
    sidebar_visible: bool,
    tree_root: PathBuf,
    tree_children: HashMap<PathBuf, Vec<TreeFileEntry>>,
    tree_expanded: HashSet<PathBuf>,
    tree_rows: Vec<TreeRow>,
    tree_filter: String,
    tree_filter_focus: bool,
    scrollbar_hover: bool,
    scrollbar_dragging: bool,
    hscrollbar_hover: bool,
    hscrollbar_dragging: bool,
    hscrollbar_drag_offset: f32,
    max_content_px: f32,
    follow_cursor_x: bool,
    damage: Damage,
    update_state: UpdateState,
    update_rx: Option<Receiver<UpdateEvent>>,
    backup: Option<BackupService>,
    backup_enabled: bool,
    backup_pending: HashMap<String, (u64, Instant)>,
    backup_written: HashMap<String, u64>,
    backup_last_write: HashMap<String, Instant>,
    backup_ids: HashMap<String, String>,
    next_backup_id: u64,
    backup_scan_requested: bool,
    backup_error_logged: bool,
    completion_service: Option<CompletionService>,
    word_index: Option<completion::WordIndex>,
    completion_generation: u64,
    completion_requested_revision: Option<u64>,
    completion_scheduled_revision: u64,
    completion_in_flight: bool,
    completion_open: bool,
    completion_items: Vec<String>,
    completion_selected: usize,
    completion_prefix: String,
    completion_rect: (f32, f32, f32, f32),
    project_search: Option<ProjectSearchState>,
    project_search_service: Option<SearchService>,
    wrap_service: Option<WrapService>,
    wrap_index: Option<WrapIndex>,
    wrap_pending: bool,
    wrap_generation: u64,
    wrap_width_cells: usize,
    wrap_requested_width: usize,
    wrap_requested_revision: u64,
    wrap_anchor_line: usize,
    fold: fold::FoldState,
    fold_service: Option<FoldService>,
    fold_language: Option<LanguageId>,
    fold_requested_revision: u64,
    fold_parse_ms: f64,
    fold_layout_serial: u64,
}

#[derive(Clone, Debug)]
enum UpdateState {
    Idle,
    Checking,
    NoRelease,
    UpToDate(String),
    Available(updater::ReleaseInfo),
    Downloading { version: String, percent: u8 },
    ReadyToInstall(updater::PreparedUpdate),
    Error(String),
}

enum UpdateEvent {
    Checked(Result<updater::CheckOutcome, String>, bool),
    Progress(u8),
    Downloaded(Result<updater::PreparedUpdate, String>),
}

#[derive(Clone)]
struct TreeFileEntry {
    path: PathBuf,
    name: String,
    directory: bool,
}

#[derive(Clone)]
struct TreeRow {
    path: PathBuf,
    name: String,
    directory: bool,
    depth: usize,
    expanded: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ProjectSearchField {
    Query,
    Replace,
    Include,
    Exclude,
}

struct ProjectSearchState {
    root: PathBuf,
    query: String,
    replacement: String,
    include: String,
    exclude: String,
    replace_mode: bool,
    focus: ProjectSearchField,
    options: SearchOptions,
    results: Vec<FileMatch>,
    files: HashMap<PathBuf, FilePreview>,
    selected: usize,
    generation: u64,
    replace_generation: u64,
    running: bool,
    replacing: bool,
    replace_failures: usize,
    replace_first_error: Option<String>,
    replaced_files: usize,
    replaced_matches: usize,
    done: bool,
    truncated: bool,
    status: String,
    error: Option<String>,
}

impl ProjectSearchState {
    fn new(root: PathBuf, options: SearchOptions) -> Self {
        Self {
            root,
            query: String::new(),
            replacement: String::new(),
            include: String::new(),
            exclude: "target/**; .git/**; node_modules/**".to_string(),
            replace_mode: false,
            focus: ProjectSearchField::Query,
            options,
            results: Vec::new(),
            files: HashMap::new(),
            selected: 0,
            generation: 0,
            replace_generation: 0,
            running: false,
            replacing: false,
            replace_failures: 0,
            replace_first_error: None,
            replaced_files: 0,
            replaced_matches: 0,
            done: false,
            truncated: false,
            status: "输入关键词开始搜索".to_string(),
            error: None,
        }
    }
}

#[cfg(test)]
fn tab_hit_layout(
    x: f32,
    y: f32,
    logical_width: f32,
    sidebar_visible: bool,
    sidebar_width: f32,
    tab_count: usize,
) -> Option<TabHit> {
    tab_hit_layout_scroll(
        x,
        y,
        logical_width,
        sidebar_visible,
        sidebar_width,
        tab_count,
        0.0,
    )
}

fn compute_top_line_with_scrolloff(
    current_top: usize,
    cursor_row: usize,
    visible_rows: usize,
    total_rows: usize,
    scrolloff: usize,
) -> usize {
    if visible_rows == 0 {
        return current_top;
    }
    let effective_scrolloff = scrolloff.min(visible_rows.saturating_sub(1) / 2);
    let max_top =
        total_rows.saturating_sub(visible_rows.saturating_sub(effective_scrolloff).max(1));
    let mut top = current_top.min(max_top);
    if cursor_row < top.saturating_add(effective_scrolloff) {
        top = cursor_row.saturating_sub(effective_scrolloff);
    } else if cursor_row.saturating_add(effective_scrolloff) >= top.saturating_add(visible_rows) {
        top = cursor_row
            .saturating_add(1)
            .saturating_add(effective_scrolloff)
            .saturating_sub(visible_rows)
            .min(max_top);
    }
    top
}

fn tab_hit_layout_scroll(
    x: f32,
    y: f32,
    logical_width: f32,
    _sidebar_visible: bool,
    _sidebar_width: f32,
    tab_count: usize,
    scroll: f32,
) -> Option<TabHit> {
    if tab_count == 0 {
        return None;
    }
    let tab_h = 28.0;
    let tab_y = (TITLE_HEIGHT - tab_h) / 2.0;
    let (strip_left, strip_right) = render::tab_strip_bounds(logical_width);
    if y < tab_y || y >= tab_y + tab_h || x < strip_left {
        return None;
    }
    let tab_w = render::tab_width(strip_right - strip_left, tab_count);
    let gap = 4.0;
    let plus_x = render::tab_plus_x(strip_left, strip_right, tab_count, tab_w, gap, scroll);
    if x >= plus_x && x < plus_x + render::TAB_PLUS_WIDTH {
        return Some(TabHit::Plus);
    }
    if x >= strip_right {
        return None;
    }
    let mut tab_x = strip_left - scroll.max(0.0);
    for index in 0..tab_count {
        if tab_x > strip_right {
            break;
        }
        let visible_left = tab_x.max(strip_left);
        let visible_right = (tab_x + tab_w).min(strip_right);
        if visible_right > visible_left && x >= visible_left && x < visible_right {
            if x >= tab_x + tab_w - 22.0 {
                return Some(TabHit::Close(index));
            }
            return Some(TabHit::Tab(index));
        }
        tab_x += tab_w + gap;
    }
    None
}

fn tab_insert_index_at_position(x: f32, count: usize, tab_w: f32, gap: f32, start: f32) -> usize {
    for index in 0..count {
        let center = start + index as f32 * (tab_w + gap) + tab_w / 2.0;
        if x < center {
            return index;
        }
    }
    count
}

fn moved_tab_active(from: usize, to: usize, active: usize) -> usize {
    if from == active {
        return to;
    }
    let active_without_from = if from < active { active - 1 } else { active };
    if to <= active_without_from {
        active_without_from + 1
    } else {
        active_without_from
    }
}

fn remember_closed_tab(closed: &mut Vec<PathBuf>, path: PathBuf) {
    closed.retain(|candidate| !paths_equal(candidate, &path));
    closed.push(path);
    if closed.len() > 20 {
        closed.remove(0);
    }
}

impl App {
    #[allow(clippy::too_many_arguments)]
    fn new(
        params: Params,
        hwnd: HWND,
        boot_started: Instant,
        pre_main_ms: f64,
        mut phases: Vec<(&'static str, f64)>,
        prefetched: Prefetched,
        shared: SharedUiRef,
        fresh_window: bool,
    ) -> Result<Self, Box<dyn Error>> {
        let mut mark = |name: &'static str| {
            phases.push((name, boot_started.elapsed().as_secs_f64() * 1000.0));
        };
        mark("app_new");
        let Prefetched {
            mut settings,
            mut keywords,
            factory,
            renderer,
        } = prefetched;
        let (shared_recent, shared_epoch) = {
            let shared = shared.borrow();
            if fresh_window {
                settings = shared.settings.clone();
                keywords = shared.keywords.clone();
            }
            (shared.recent.clone(), shared.epoch)
        };
        mark("factory_ready");
        mark("d2d_dwrite_ready");
        let sidebar_width = settings::normalize_sidebar_width(settings.sidebar_width) as f32;
        let (line_height, mono_advance) = render::editor_metrics(settings.font_size);
        let font_size = settings.font_size;
        let line_width = settings.line_width;

        let scale = unsafe { GetDpiForWindow(hwnd) } as f32 / 96.0;
        let mut client = RECT::default();
        unsafe { GetClientRect(hwnd, &mut client)? };
        let width = client.right.max(0) as u32;
        let height = client.bottom.max(0) as u32;
        let mut target = None;
        let mut dc_surface = None;
        if params.render_dc {
            match DcSurface::new(
                &factory,
                &renderer,
                hwnd,
                width.max(1),
                height.max(1),
                scale,
            ) {
                Ok(surface) => dc_surface = Some(surface),
                Err(error) => eprintln!("dc render target: {error}"),
            }
        } else {
            target = renderer
                .create_hwnd_target(
                    &factory,
                    hwnd,
                    width.max(1),
                    height.max(1),
                    scale,
                    params.render_software,
                )
                .ok();
        }
        mark("hwnd_render_target");
        let mut memory = Vec::new();
        let snapshot = memory_snapshot();
        memory.push(("render_target", snapshot.0, snapshot.1));

        let initial_text = match params.probe {
            Probe::Ime => "Nib Win32 + Direct2D + TSF 探针：",
            _ => "type here:",
        };
        mark("document_open_start");
        let session_enabled = params.probe == Probe::Shell
            && params.seconds.is_none()
            && std::env::var_os("NIB_NO_SESSION").is_none()
            && !fresh_window;
        let restore_session = session_enabled
            && params.files.is_empty()
            && std::env::var_os("NIB_OPEN_PATH").is_none();
        let session = if restore_session {
            Session::load()
        } else {
            Session::default()
        };
        let mut recent = if shared_recent.is_empty() {
            session.recent.clone()
        } else {
            shared_recent
        };
        {
            let mut shared = shared.borrow_mut();
            if !fresh_window {
                shared.settings = settings.clone();
                shared.recent = recent.clone();
            }
            shared.epoch = shared_epoch.max(shared.epoch);
        }
        let mut documents = Vec::new();
        let mut active_index = 0usize;
        if !params.files.is_empty() {
            for path in &params.files {
                match Document::open(path) {
                    Ok(document) => {
                        documents.push(document);
                        record_recent(&mut recent, path);
                    }
                    Err(error) => eprintln!("open {path:?}: {error}"),
                }
            }
        } else if let Some(path) = std::env::var_os("NIB_OPEN_PATH") {
            match Document::open(Path::new(&path)) {
                Ok(document) => {
                    documents.push(document);
                    record_recent(&mut recent, Path::new(&path));
                }
                Err(error) => {
                    eprintln!("open {path:?}: {error}");
                    documents.push(Document::new());
                }
            }
        } else if params.probe == Probe::Ime {
            documents.push(Document::from_text(initial_text));
        } else if restore_session {
            for path in &session.files {
                match Document::open(path) {
                    Ok(document) => documents.push(document),
                    Err(error) => eprintln!("restore {path:?}: {error}"),
                }
            }
            active_index = session.active.min(documents.len().saturating_sub(1));
        }
        let welcome = documents.is_empty();
        if documents.is_empty() {
            documents.push(Document::new());
            active_index = 0;
        }
        let mut tabs = Vec::with_capacity(documents.len());
        let mut active_document = None;
        let mut backup_id_counter = 1u64;
        for (index, document) in documents.into_iter().enumerate() {
            let external_ack = document.disk_stamp();
            let view = document.view_snapshot();
            let slot = if index == active_index {
                active_document = Some(document);
                TabSlot {
                    document: None,
                    backup_id: backup_id_counter,
                    panes: [
                        PaneState {
                            view,
                            ..PaneState::default()
                        },
                        PaneState::default(),
                    ],
                    active_pane: 0,
                    split: None,
                    external_ack,
                    external_missing_ack: false,
                    fold: fold::FoldState::default(),
                }
            } else {
                TabSlot {
                    document: Some(document),
                    backup_id: backup_id_counter,
                    panes: [
                        PaneState {
                            view,
                            ..PaneState::default()
                        },
                        PaneState::default(),
                    ],
                    active_pane: 0,
                    split: None,
                    external_ack,
                    external_missing_ack: false,
                    fold: fold::FoldState::default(),
                }
            };
            backup_id_counter = backup_id_counter.wrapping_add(1);
            tabs.push(slot);
        }
        let document = active_document.unwrap_or_else(Document::new);
        mark("document_open_done");
        let cursor_line = document.cursor().line;
        let mut model = Model {
            mode: match params.probe {
                Probe::Virtual => Mode::Virtual,
                Probe::Ime => Mode::Ime,
                Probe::Shell
                | Probe::Capture
                | Probe::BaselineWin32
                | Probe::BaselineD2d
                | Probe::BaselineDwrite
                | Probe::BaselineD2dSoftware
                | Probe::BaselineDwriteSoftware
                | Probe::BaselineD2dDcSoftware
                | Probe::BaselineDwriteDcSoftware => Mode::Shell,
            },
            dark: params.dark,
            top_line: 0,
            scroll_x: 0.0,
            max_scroll_x: 0.0,
            active_line: if params.probe == Probe::Virtual {
                None
            } else {
                Some(cursor_line)
            },
            active_text: document.cursor_line_text(),
            composition: None,
            preedit: String::new(),
            find_hover: None,
            find_pressed: None,
            find_open: false,
            document: None,
            tabs: Vec::new(),
            hover_tab: None,
            hover_tab_close: false,
            tab_scroll: 0.0,
            title_hover: None,
            title_pressed: None,
            status_hover: None,
            ui_hover: None,
            ui_pressed: None,
            settings_hover: None,
            settings_pressed: None,
            settings_scroll: 0.0,
            update_badge: None,
            recent_files: recent
                .iter()
                .map(|path| {
                    path.file_name()
                        .map(|name| name.to_string_lossy().into_owned())
                        .unwrap_or_else(|| path.display().to_string())
                })
                .collect(),
            bracket_match: None,
            column_selection: None,
            font_size,
            line_width,
            sidebar_width,
            sidebar_visible: false,
            tree_entries: Vec::new(),
            tree_filter: String::new(),
            tree_filter_focus: false,
            project_search: None,
            scrollbar_hover: false,
            hscrollbar_hover: false,
            maximized: false,
            command_palette: None,
            completion: None,
            settings_page: None,
            dialog: None,
            split: None,
        };

        let state = if params.probe == Probe::Virtual || document.is_read_only() {
            None
        } else {
            let state = TextState::new(hwnd, "");
            fill_tsf_window(&document, &mut state.borrow_mut(), false, None);
            Some(state)
        };
        let tsf = None;
        let tsf_error = None;
        model.active_text = document.cursor_line_text();
        let last_tsf_revision = state
            .as_ref()
            .map(|state| state.borrow().revision)
            .unwrap_or(0);
        mark("tsf_deferred");

        let snapshot_path = std::env::var_os("NIB_SPIKE_SNAPSHOT")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("target/nib-snapshot.png"));
        let auto_scroll = params.auto_scroll;
        unsafe {
            if let Some(value) = std::env::var("NIB_SNAPSHOT_MS")
                .ok()
                .and_then(|value| value.parse::<u32>().ok())
            {
                SetTimer(Some(hwnd), TIMER_SNAPSHOT, value.max(50), None);
            }
            if let Some(seconds) = params.seconds {
                SetTimer(
                    Some(hwnd),
                    TIMER_DEADLINE,
                    (seconds.max(0.05) * 1000.0) as u32,
                    None,
                );
            }
            if params.probe == Probe::Shell && params.seconds.is_none() {
                SetTimer(Some(hwnd), TIMER_DISK, 1500, None);
            }
        }

        let workspace = session.workspace.clone().filter(|path| path.is_dir());
        let tree_root = workspace
            .clone()
            .or_else(|| {
                document
                    .path()
                    .and_then(|path| path.parent())
                    .map(Path::to_path_buf)
            })
            .or_else(|| std::env::current_dir().ok())
            .unwrap_or_else(|| PathBuf::from("."));
        let mut tree_children = HashMap::new();
        if let Some(entries) = read_tree_dir(&tree_root) {
            tree_children.insert(tree_root.clone(), entries);
        }
        let mut app = Self {
            params,
            hwnd,
            factory,
            renderer,
            target,
            dc_surface,
            target_size: (width, height),
            target_scale: scale,
            maximize_restore: None,
            model,
            welcome,
            document,
            tabs,
            active_tab: active_index,
            hover_tab: None,
            hover_tab_close: false,
            tab_scroll: 0.0,
            tab_drag: None,
            closed_tabs: Vec::new(),
            workspace,
            title_hover: None,
            title_pressed: None,
            status_hover: None,
            ui_hover: None,
            ui_pressed: None,
            settings_hover: None,
            settings_pressed: None,
            dialog: None,
            dialog_hover: None,
            dialog_pressed: None,
            dialog_tab: None,
            recent,
            shared,
            session_owner: !fresh_window,
            session_enabled,
            state,
            overlay_state: None,
            last_overlay_tsf_revision: 0,
            overlay_composition: None,
            window_focused: false,
            tsf,
            tsf_error,
            com_initialized: false,
            snapshot_path,
            boot_started,
            pre_main_ms,
            phases,
            memory,
            first_frame_unix_ms: None,
            first_frame_instant: None,
            last_frame: None,
            frame_ms: Vec::new(),
            render_ms: Vec::new(),
            input_render_ms: Vec::new(),
            pre_ms: Vec::new(),
            sync_ms: Vec::new(),
            draw_ms: Vec::new(),
            tsf_ms: Vec::new(),
            flush_ms: Vec::new(),
            blit_ms: Vec::new(),
            pending_key: None,
            key_ms: Vec::new(),
            line_fetches: 0,
            auto_scroll,
            scale,
            last_tsf_revision,
            mouse_selecting: false,
            column_anchor: None,
            column_cursor: None,
            column_selecting: false,
            find_query: String::new(),
            find_count: "0/0".to_string(),
            find_matches: Vec::new(),
            find_index: 0,
            find_truncated: false,
            find_options: SearchOptions::default(),
            find_replace_mode: false,
            replace_text: String::new(),
            find_field: FindField::Query,
            find_hover: None,
            find_pressed: None,
            find_focus: false,
            goto_mode: false,
            goto_text: String::new(),
            composition_before: None,
            syntax: SyntaxService::new(),
            syntax_generation: 0,
            syntax_in_flight: None,
            syntax_lines: HashMap::new(),
            syntax_language: None,
            syntax_revision: None,
            syntax_visible: None,
            syntax_last_request: Instant::now() - Duration::from_secs(1),
            syntax_parse_ms: 0.0,
            syntax_reuse_tree: false,
            syntax_spans: 0,
            syntax_text: None,
            syntax_requests: 0,
            syntax_text_copies: 0,
            keywords,
            languages: LanguageRegistry::default(),
            udl_language: None,
            udl_path: None,
            last_input: Instant::now() - Duration::from_secs(1),
            settings,
            command_open: false,
            command_mode: CommandMode::Actions,
            command_query: String::new(),
            command_selected: 0,
            settings_open: false,
            settings_selected: 0,
            settings_scroll: 0.0,
            shortcut_capture: None,
            font_size,
            line_height,
            mono_advance,
            line_width,
            sidebar_width,
            sidebar_dragging: false,
            sidebar_visible: false,
            tree_root,
            tree_children,
            tree_expanded: HashSet::new(),
            tree_rows: Vec::new(),
            tree_filter: String::new(),
            tree_filter_focus: false,
            scrollbar_hover: false,
            scrollbar_dragging: false,
            hscrollbar_hover: false,
            hscrollbar_dragging: false,
            hscrollbar_drag_offset: 0.0,
            max_content_px: 0.0,
            follow_cursor_x: false,
            damage: Damage::Full,
            update_state: UpdateState::Idle,
            update_rx: None,
            backup: None,
            backup_enabled: std::env::var_os("NIB_NO_BACKUP").is_none()
                && std::env::var_os("NIB_PROBE_SUMMARY").is_none()
                && !fresh_window,
            backup_pending: HashMap::new(),
            backup_written: HashMap::new(),
            backup_last_write: HashMap::new(),
            backup_ids: HashMap::new(),
            next_backup_id: backup_id_counter,
            backup_scan_requested: false,
            backup_error_logged: false,
            completion_service: None,
            word_index: None,
            completion_generation: 0,
            completion_requested_revision: None,
            completion_scheduled_revision: 0,
            completion_in_flight: false,
            completion_open: false,
            completion_items: Vec::new(),
            completion_selected: 0,
            completion_prefix: String::new(),
            completion_rect: (0.0, 0.0, 0.0, 0.0),
            project_search: None,
            project_search_service: None,
            wrap_service: None,
            wrap_index: None,
            wrap_pending: false,
            wrap_generation: 0,
            wrap_width_cells: 0,
            wrap_requested_width: 0,
            wrap_requested_revision: 0,
            wrap_anchor_line: 0,
            fold: fold::FoldState::default(),
            fold_service: None,
            fold_language: None,
            fold_requested_revision: 0,
            fold_parse_ms: 0.0,
            fold_layout_serial: 0,
        };
        app.refresh_tree();
        Ok(app)
    }

    fn mark_input(&mut self) {
        self.last_input = Instant::now();
        self.pending_key = Some(Instant::now());
    }

    fn mark_phase(&mut self, name: &'static str) {
        self.phases
            .push((name, self.boot_started.elapsed().as_secs_f64() * 1000.0));
    }

    fn ensure_backup_service(&mut self) {
        if !self.backup_enabled {
            return;
        }
        if self.backup.is_some() {
            return;
        }
        self.backup = Some(BackupService::new());
        unsafe {
            SetTimer(Some(self.hwnd), TIMER_BACKUP, 750, None);
        }
    }

    fn backup_key(backup_id: u64, document: &Document) -> String {
        document
            .path()
            .map(|path| path.to_string_lossy().to_lowercase())
            .unwrap_or_else(|| format!("untitled:{backup_id}"))
    }

    fn maybe_queue_backups(&mut self) {
        let Some(service) = &self.backup else {
            return;
        };
        let mut snapshots = Vec::new();
        for index in 0..self.tabs.len() {
            let document = if index == self.active_tab {
                &self.document
            } else {
                let Some(document) = self.tabs[index].document.as_ref() else {
                    continue;
                };
                document
            };
            let Some(snapshot) = document.backup_snapshot() else {
                continue;
            };
            let backup_id = self.tabs[index].backup_id;
            snapshots.push((Self::backup_key(backup_id, document), snapshot));
        }
        let now = Instant::now();
        for (key, snapshot) in snapshots {
            if self.backup_written.get(&key) == Some(&snapshot.revision) {
                continue;
            }
            let since = match self.backup_pending.get_mut(&key) {
                Some((revision, since)) => {
                    if *revision != snapshot.revision {
                        *revision = snapshot.revision;
                        *since = now;
                    }
                    *since
                }
                None => {
                    self.backup_pending
                        .insert(key.clone(), (snapshot.revision, now));
                    now
                }
            };
            let last_write = self.backup_last_write.get(&key).copied();
            let due = now.duration_since(since) >= Duration::from_millis(2_500)
                || last_write
                    .is_some_and(|last| now.duration_since(last) >= Duration::from_secs(30));
            if !due {
                continue;
            }
            let revision = snapshot.revision;
            if service.request_write(key.clone(), snapshot) {
                self.backup_written.insert(key.clone(), revision);
                self.backup_pending.remove(&key);
                self.backup_last_write.insert(key, now);
            }
        }
    }

    fn poll_backup_events(&mut self) {
        let mut events = Vec::new();
        if let Some(service) = &self.backup {
            while let Some(event) = service.try_recv() {
                events.push(event);
            }
        }
        for event in events {
            match event {
                BackupEvent::Error(error) => {
                    if !self.backup_error_logged {
                        eprintln!("backup: {error}");
                        self.backup_error_logged = true;
                    }
                }
                BackupEvent::Recovered(backups) => self.recover_backups(backups),
            }
        }
    }

    fn recover_backups(&mut self, backups: Vec<RecoveredBackup>) {
        if backups.is_empty() {
            return;
        }
        let count = backups.len();
        let conflicts = backups.iter().filter(|backup| backup.conflict).count();
        for backup in backups {
            let document = Document::from_recovered(
                &backup.text,
                backup.original_path,
                backup.encoding,
                backup.line_ending,
                None,
                backup.conflict,
            );
            let index = self.tabs.len();
            self.add_document_tab(document);
            let key = Self::backup_key(self.tabs[index].backup_id, &self.document);
            self.backup_ids.insert(key, backup.id);
        }
        let body = if conflicts > 0 {
            format!(
                "已恢复 {count} 个未保存备份，其中 {conflicts} 个原文件已被外部修改。冲突内容不会被自动覆盖，请另存为。"
            )
        } else {
            format!("已恢复 {count} 个未保存备份。")
        };
        self.show_notice(
            "已恢复编辑内容",
            &body,
            if conflicts > 0 {
                dialog::Tone::Warning
            } else {
                dialog::Tone::Info
            },
        );
    }

    fn delete_backup_for_key(&mut self, key: &str) {
        if let Some(service) = &self.backup {
            let _ = service.delete_key(key);
            if let Some(id) = self.backup_ids.remove(key) {
                let _ = service.delete_id(&id);
            }
        }
        self.backup_pending.remove(key);
        self.backup_written.remove(key);
        self.backup_last_write.remove(key);
    }

    fn desired_tsf_focus(&self) -> tsf::TsfFocus {
        use tsf::TsfFocus;
        let target = desired_tsf_focus_for(
            self.dialog.is_some(),
            self.settings_open,
            self.command_open,
            self.project_search.is_some(),
            self.tree_filter_focus,
            self.model.find_open,
            self.find_focus,
            self.goto_mode,
        );
        if !self.window_focused || (target == TsfFocus::Editor && self.document.is_read_only()) {
            TsfFocus::None
        } else {
            target
        }
    }

    fn active_overlay_text(&self) -> Option<&str> {
        if self.command_open {
            Some(&self.command_query)
        } else if let Some(search) = &self.project_search {
            Some(match search.focus {
                ProjectSearchField::Query => &search.query,
                ProjectSearchField::Replace => &search.replacement,
                ProjectSearchField::Include => &search.include,
                ProjectSearchField::Exclude => &search.exclude,
            })
        } else if self.tree_filter_focus {
            Some(&self.tree_filter)
        } else if self.model.find_open && self.find_focus && !self.goto_mode {
            Some(
                if self.find_replace_mode && self.find_field == FindField::Replace {
                    &self.replace_text
                } else {
                    &self.find_query
                },
            )
        } else {
            None
        }
    }

    fn sync_tsf_overlay(&mut self) {
        let (Some(state), Some(text)) = (&self.overlay_state, self.active_overlay_text()) else {
            return;
        };
        let mut store = state.borrow_mut();
        let old_len = store.window_len() as i32;
        store.set_single_line(text);
        let new_len = store.window_len() as i32;
        let revision = store.revision;
        drop(store);
        self.last_overlay_tsf_revision = revision;
        self.overlay_composition = None;
        self.update_overlay_geometry();
        if let Some(tsf) = &self.tsf {
            tsf.notify_overlay_text_change(0, old_len, new_len);
            tsf.notify_overlay_selection_change();
        }
    }

    fn drain_overlay_edits(&mut self) {
        let Some(state) = &self.overlay_state else {
            return;
        };
        let mut store = state.borrow_mut();
        if store.revision == self.last_overlay_tsf_revision {
            return;
        }
        self.last_overlay_tsf_revision = store.revision;
        let edits = std::mem::take(&mut store.pending_edits);
        let composition = store.composition;
        drop(store);
        if self.command_open {
            if apply_tsf_edits_to_string(&mut self.command_query, &edits) {
                self.command_selected = 0;
            }
        } else if let Some(search) = &mut self.project_search {
            let field = match search.focus {
                ProjectSearchField::Query => &mut search.query,
                ProjectSearchField::Replace => &mut search.replacement,
                ProjectSearchField::Include => &mut search.include,
                ProjectSearchField::Exclude => &mut search.exclude,
            };
            if apply_tsf_edits_to_string(field, &edits)
                && search.focus != ProjectSearchField::Replace
            {
                self.restart_project_search();
            }
        } else if self.tree_filter_focus {
            if apply_tsf_edits_to_string(&mut self.tree_filter, &edits) {
                self.refresh_tree();
            }
        } else if self.model.find_open && self.find_focus && !self.goto_mode {
            if self.find_replace_mode && self.find_field == FindField::Replace {
                apply_tsf_edits_to_string(&mut self.replace_text, &edits);
            } else if apply_tsf_edits_to_string(&mut self.find_query, &edits) {
                self.refresh_find_matches();
            }
        }
        self.overlay_composition = self
            .active_overlay_text()
            .and_then(|text| composition.and_then(|range| utf16_range_to_char_range(text, range)));
        if edits
            .iter()
            .any(|edit| edit.inserted.iter().any(|unit| matches!(unit, 10 | 13)))
        {
            self.sync_tsf_overlay();
        }
    }

    fn prepare_overlay_switch(&mut self) {
        // Synchronous TSF callbacks can enqueue a final SetText for the old field.
        if self
            .tsf
            .as_ref()
            .is_some_and(|tsf| tsf.focus_target() == tsf::TsfFocus::Overlay)
        {
            self.commit_ime_before_blur();
            self.drain_overlay_edits();
        }
        self.overlay_composition = None;
    }

    fn sync_tsf_focus(&mut self) {
        use tsf::TsfFocus;
        let desired = self.desired_tsf_focus();
        let Some(current) = self.tsf.as_ref().map(Tsf::focus_target) else {
            return;
        };
        if desired == current {
            return;
        }
        match current {
            TsfFocus::Editor => self.commit_ime_before_blur(),
            TsfFocus::Overlay => self.prepare_overlay_switch(),
            TsfFocus::None => (),
        }
        if desired == TsfFocus::Overlay {
            self.sync_tsf_overlay();
        }
        if let Some(tsf) = &self.tsf {
            let _ = match desired {
                TsfFocus::Editor => tsf.focus(),
                TsfFocus::Overlay => tsf.focus_overlay(),
                TsfFocus::None => tsf.blur(),
            };
        }
    }

    fn toggle_maximize(&mut self) {
        if unsafe { IsZoomed(self.hwnd).as_bool() } {
            self.maximize_restore = None;
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_RESTORE);
            }
            self.model.maximized = false;
            self.render();
            return;
        }
        if let Some(restore) = self.maximize_restore.take() {
            unsafe {
                let _ = SetWindowPos(
                    self.hwnd,
                    None,
                    restore.left,
                    restore.top,
                    restore.right - restore.left,
                    restore.bottom - restore.top,
                    SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
                );
            }
            self.model.maximized = false;
            self.render();
            return;
        }
        let Some(info) = monitor_info(self.hwnd) else {
            return;
        };
        let mut current = RECT::default();
        if unsafe { GetWindowRect(self.hwnd, &mut current) }.is_err() {
            return;
        }
        let work = info.rcWork;
        unsafe {
            let _ = SetWindowPos(
                self.hwnd,
                None,
                work.left,
                work.top,
                work.right - work.left,
                work.bottom - work.top,
                SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            );
        }
        self.maximize_restore = Some(current);
        self.model.maximized = true;
        self.render();
    }

    fn commit_ime_before_blur(&self) {
        let Some(tsf) = &self.tsf else {
            return;
        };
        let state = match tsf.focus_target() {
            tsf::TsfFocus::Editor => &self.state,
            tsf::TsfFocus::Overlay => &self.overlay_state,
            tsf::TsfFocus::None => return,
        };
        let Some(state) = state else {
            return;
        };
        if ime_commit_required(state.borrow().composition) {
            let _ = tsf.key_down(true, WPARAM(0x20), LPARAM(0x0039_0001));
            let _ = tsf.key_down(false, WPARAM(0x20), LPARAM(0xC039_0001u32 as i32 as isize));
            // Some IMEs leave an active composition after Space (e.g. candidate paging).
            let services = {
                let state = state.borrow();
                state
                    .composition
                    .and_then(|_| state.composition_services.clone())
            };
            if let Some(services) = services {
                unsafe {
                    let _ = services.TerminateComposition(None);
                }
            }
        }
    }

    fn filtered_actions(&self) -> Vec<Action> {
        let query = self.command_query.to_lowercase();
        Action::ALL
            .into_iter()
            .filter(|action| {
                if query.is_empty() {
                    return true;
                }
                action.label().to_lowercase().contains(&query)
                    || self.settings.chord(*action).to_lowercase().contains(&query)
            })
            .collect()
    }

    fn filtered_encoding_commands(&self) -> Vec<EncodingCommand> {
        let current = self.document.encoding();
        let mut commands = Vec::with_capacity(ENCODINGS.len() * 3 + 4);
        commands.extend(ENCODINGS.into_iter().map(EncodingCommand::Reopen));
        commands.extend(ENCODINGS.into_iter().map(EncodingCommand::Convert));
        commands.extend(ENCODINGS.into_iter().map(EncodingCommand::SaveAs));
        if matches!(current, Encoding::Utf8 | Encoding::Utf8Bom) {
            commands.push(EncodingCommand::ToggleBom);
        }
        commands.extend(
            [LineEnding::Lf, LineEnding::CrLf, LineEnding::Cr]
                .into_iter()
                .map(EncodingCommand::LineEnding),
        );
        let query = self.command_query.to_lowercase();
        if query.is_empty() {
            return commands;
        }
        commands
            .into_iter()
            .filter(|command| command.label().to_lowercase().contains(&query))
            .collect()
    }

    fn command_count(&self) -> usize {
        match self.command_mode {
            CommandMode::Actions => self.filtered_actions().len(),
            CommandMode::Encoding => self.filtered_encoding_commands().len(),
        }
    }

    fn command_items(&self) -> Vec<CommandItemView> {
        match self.command_mode {
            CommandMode::Actions => self
                .filtered_actions()
                .into_iter()
                .map(|action| CommandItemView {
                    label: action.label().to_string(),
                    shortcut: self.settings.chord(action).to_string(),
                })
                .collect(),
            CommandMode::Encoding => self
                .filtered_encoding_commands()
                .into_iter()
                .map(|command| CommandItemView {
                    label: command.label(),
                    shortcut: match command {
                        EncodingCommand::Reopen(encoding)
                            if encoding == self.document.encoding() =>
                        {
                            "当前".to_string()
                        }
                        EncodingCommand::LineEnding(line_ending)
                            if line_ending == self.document.line_ending() =>
                        {
                            "当前".to_string()
                        }
                        _ => String::new(),
                    },
                })
                .collect(),
        }
    }

    fn open_command_palette(&mut self) {
        self.prepare_overlay_switch();
        self.tree_filter_focus = false;
        self.stop_project_search();
        self.find_hover = None;
        self.find_pressed = None;
        self.model.find_open = false;
        self.find_focus = false;
        self.goto_mode = false;
        self.settings_open = false;
        self.shortcut_capture = None;
        self.command_open = true;
        self.command_mode = CommandMode::Actions;
        self.command_query.clear();
        self.command_selected = 0;
        self.sync_tsf_focus();
        self.sync_tsf_overlay();
        self.render();
    }

    fn open_encoding_palette(&mut self) {
        self.prepare_overlay_switch();
        self.tree_filter_focus = false;
        self.stop_project_search();
        self.find_hover = None;
        self.find_pressed = None;
        self.model.find_open = false;
        self.find_focus = false;
        self.goto_mode = false;
        self.settings_open = false;
        self.shortcut_capture = None;
        self.command_open = true;
        self.command_mode = CommandMode::Encoding;
        self.command_query.clear();
        self.command_selected = 0;
        self.sync_tsf_focus();
        self.sync_tsf_overlay();
        self.render();
    }

    fn close_command_palette(&mut self) {
        self.prepare_overlay_switch();
        self.command_open = false;
        self.command_mode = CommandMode::Actions;
        self.command_query.clear();
        self.command_selected = 0;
        self.sync_tsf_focus();
        self.render();
    }

    fn open_settings(&mut self) {
        self.prepare_overlay_switch();
        self.tree_filter_focus = false;
        self.stop_project_search();
        self.find_hover = None;
        self.find_pressed = None;
        self.model.find_open = false;
        self.find_focus = false;
        self.goto_mode = false;
        self.command_open = false;
        self.command_query.clear();
        self.settings_open = true;
        self.settings_selected = 0;
        self.settings_scroll = 0.0;
        self.shortcut_capture = None;
        self.sync_tsf_focus();
        self.render();
    }

    fn close_settings(&mut self) {
        self.settings_open = false;
        self.shortcut_capture = None;
        self.settings_hover = None;
        self.settings_pressed = None;
        let _ = self.settings.save();
        self.sync_tsf_focus();
        self.render();
    }

    fn toggle_theme(&mut self) {
        self.settings.dark = !self.settings.dark;
        self.params.dark = self.settings.dark;
        self.model.dark = self.settings.dark;
        configure_window(self.hwnd, self.settings.dark);
        self.persist_settings();
        self.render();
    }

    fn persist_settings(&mut self) {
        {
            let mut shared = self.shared.borrow_mut();
            shared.settings = self.settings.clone();
            shared.epoch = shared.epoch.wrapping_add(1);
        }
        let _ = self.settings.save();
        broadcast_shared_change(self.hwnd);
    }

    fn publish_keyword_rules(&mut self) {
        {
            let mut shared = self.shared.borrow_mut();
            shared.keywords = self.keywords.clone();
            shared.epoch = shared.epoch.wrapping_add(1);
        }
        broadcast_shared_change(self.hwnd);
    }

    fn reload_keyword_rules(&mut self, announce: bool) {
        let result = self.keywords.reload();
        self.publish_keyword_rules();
        self.damage = Damage::Full;
        if announce {
            match result {
                Ok(()) => self.show_notice(
                    "关键词高亮",
                    &format!("已加载 {} 条规则。", self.keywords.rule_count()),
                    dialog::Tone::Info,
                ),
                Err(error) => self.show_notice("规则加载失败", &error, dialog::Tone::Warning),
            }
        } else {
            self.render();
        }
    }

    fn import_keyword_rules(&mut self) {
        let Some(path) = pick_keyword_rules_open(self.hwnd) else {
            return;
        };
        match self.keywords.import_from(&path) {
            Ok(imported) => {
                let save_error = self.keywords.save().err();
                let total = self.keywords.rule_count();
                self.publish_keyword_rules();
                self.damage = Damage::Full;
                if let Some(error) = save_error {
                    self.show_notice(
                        "规则已导入，但保存失败",
                        &format!("{error}\n当前内存中的 {total} 条规则仍可使用。"),
                        dialog::Tone::Warning,
                    );
                } else {
                    self.show_notice(
                        "导入完成",
                        &format!("已导入 {imported} 条规则，当前共 {total} 条。"),
                        dialog::Tone::Info,
                    );
                }
            }
            Err(error) => self.show_notice("导入失败", &error, dialog::Tone::Warning),
        }
    }

    fn export_keyword_rules(&mut self) {
        let initial = keyword_rules::rules_path();
        let Some(path) = pick_keyword_rules_save(self.hwnd, initial.as_deref()) else {
            return;
        };
        match self.keywords.export_to(&path) {
            Ok(()) => {
                let is_json = path
                    .extension()
                    .is_some_and(|extension| extension.eq_ignore_ascii_case("json"));
                let message = if is_json {
                    format!(
                        "已写入 {}。\nPortix JSON 不保存扩展名过滤和 Nib 语法样式；无损备份请导出 TOML。",
                        path.display()
                    )
                } else {
                    format!("已写入 {}。", path.display())
                };
                self.show_notice("导出完成", &message, dialog::Tone::Info);
            }
            Err(error) => self.show_notice("导出失败", &error, dialog::Tone::Danger),
        }
    }

    fn edit_keyword_rules(&mut self) {
        match keyword_rules::ensure_rules_file() {
            Ok(path) => {
                self.settings_open = false;
                self.shortcut_capture = None;
                self.settings_hover = None;
                self.settings_pressed = None;
                self.open_path_in_tab(path);
                self.sync_tsf_focus();
                self.render();
            }
            Err(error) => self.show_notice("无法打开规则文件", &error, dialog::Tone::Warning),
        }
    }

    fn apply_shared_change(&mut self) {
        let (settings, keywords, recent) = {
            let shared = self.shared.borrow();
            (
                shared.settings.clone(),
                shared.keywords.clone(),
                shared.recent.clone(),
            )
        };
        self.settings = settings;
        self.keywords = keywords;
        self.recent = recent;
        self.params.dark = self.settings.dark;
        self.model.dark = self.settings.dark;
        configure_window(self.hwnd, self.settings.dark);
        self.font_size = self.settings.font_size;
        let (line_height, advance) = render::editor_metrics(self.font_size);
        self.line_height = line_height;
        self.mono_advance = advance;
        self.line_width = self.settings.line_width;
        self.sidebar_width = settings::normalize_sidebar_width(self.settings.sidebar_width) as f32;
        self.damage = Damage::Full;
        self.render();
    }

    fn settings_row_action(&self, index: usize) -> Option<Action> {
        index
            .checked_sub(3)
            .and_then(|slot| Action::ALL.get(slot).copied())
    }

    fn settings_shortcut_viewport(&self) -> (f32, f32) {
        let width = self.target_size.0 as f32 / self.scale.max(0.1);
        let height = self.target_size.1 as f32 / self.scale.max(0.1);
        let layout = self.renderer.settings_layout(width, height);
        let viewport = (layout.update_top - 26.0 - layout.shortcut_top).max(0.0);
        let lines = settings::ACTION_COUNT.div_ceil(2);
        let content = lines as f32 * layout.shortcut_row_height;
        (viewport, (content - viewport).max(0.0))
    }

    fn ensure_settings_selection_visible(&mut self) {
        let Some(slot) = self.settings_selected.checked_sub(3) else {
            return;
        };
        if self.settings_open {
            let (viewport, max_scroll) = self.settings_shortcut_viewport();
            if viewport <= 0.0 {
                return;
            }
            let row_h = 28.0;
            let top = (slot / 2) as f32 * row_h;
            let bottom = top + row_h;
            if top < self.settings_scroll {
                self.settings_scroll = top;
            } else if bottom > self.settings_scroll + viewport {
                self.settings_scroll = bottom - viewport;
            }
            self.settings_scroll = self.settings_scroll.clamp(0.0, max_scroll);
        }
    }

    fn adjust_settings(&mut self, direction: isize) {
        match self.settings_selected {
            0 => {
                if direction != 0 {
                    self.toggle_theme();
                }
            }
            1 => {
                let current = FONT_PRESETS
                    .iter()
                    .position(|size| (*size - self.settings.font_size).abs() < 0.01)
                    .unwrap_or(3);
                let next = (current as isize + direction).clamp(0, FONT_PRESETS.len() as isize - 1);
                self.settings.font_size = FONT_PRESETS[next as usize];
                self.font_size = self.settings.font_size;
                let (line_height, advance) = render::editor_metrics(self.font_size);
                self.line_height = line_height;
                self.mono_advance = advance;
                self.max_content_px = 0.0;
                self.persist_settings();
                self.render();
            }
            2 => {
                let current = LINE_WIDTH_PRESETS
                    .iter()
                    .position(|width| *width == self.settings.line_width)
                    .unwrap_or(2);
                let next =
                    (current as isize + direction).clamp(0, LINE_WIDTH_PRESETS.len() as isize - 1);
                self.settings.line_width = LINE_WIDTH_PRESETS[next as usize];
                self.line_width = self.settings.line_width;
                self.persist_settings();
                self.render();
            }
            _ => {}
        }
    }

    fn execute_action(&mut self, action: Action) {
        if self.command_open {
            self.prepare_overlay_switch();
        }
        self.command_open = false;
        self.command_query.clear();
        match action {
            Action::New => {
                self.settings_open = false;
                self.new_document();
            }
            Action::Open => {
                self.settings_open = false;
                self.open_document();
            }
            Action::OpenFolder => {
                self.settings_open = false;
                self.open_folder();
            }
            Action::Save => {
                self.settings_open = false;
                self.save_document(false);
            }
            Action::SaveAs => {
                self.settings_open = false;
                self.save_document(true);
            }
            Action::SaveAll => {
                self.settings_open = false;
                self.save_all_documents();
            }
            Action::Find => {
                self.settings_open = false;
                self.open_find(false);
            }
            Action::FindInFiles => {
                self.settings_open = false;
                if self.project_search.is_some() {
                    self.close_project_search();
                } else {
                    self.open_project_search(false);
                }
            }
            Action::Replace => {
                self.settings_open = false;
                self.open_find(true);
            }
            Action::Goto => {
                self.settings_open = false;
                self.open_goto();
            }
            Action::CommandPalette => self.open_command_palette(),
            Action::NextTab => {
                self.settings_open = false;
                self.cycle_tab(1);
            }
            Action::PreviousTab => {
                self.settings_open = false;
                self.cycle_tab(-1);
            }
            Action::CloseTab => {
                self.settings_open = false;
                self.close_tab(self.active_tab);
            }
            Action::CloseAllTabs => {
                self.settings_open = false;
                self.close_tabs_except(None);
            }
            Action::CloseOtherTabs => {
                self.settings_open = false;
                self.close_tabs_except(Some(self.active_tab));
            }
            Action::ReopenClosedTab => {
                self.settings_open = false;
                self.reopen_closed_tab();
            }
            Action::ToggleWrap => {
                self.settings_open = false;
                self.toggle_wrap();
            }
            Action::ToggleFold => {
                self.settings_open = false;
                let line = self.document.cursor().line;
                self.toggle_fold_at(line);
            }
            Action::CollapseAll => {
                self.settings_open = false;
                self.collapse_all_folds();
            }
            Action::ExpandAll => {
                self.settings_open = false;
                self.expand_all_folds();
            }
            Action::ToggleLineComment => {
                let (line, _) = self.comment_tokens();
                match line {
                    Some(token) => {
                        let changed = self.document.toggle_line_comments(&token);
                        self.after_document_transform(changed);
                    }
                    None => self.show_notice(
                        "无法切换行注释",
                        "当前语言没有可用的行注释标记。",
                        dialog::Tone::Info,
                    ),
                }
            }
            Action::ToggleBlockComment => {
                let (_, block) = self.comment_tokens();
                match block {
                    Some((open, close)) => {
                        let changed = self.document.toggle_block_comments(&open, &close);
                        self.after_document_transform(changed);
                    }
                    None => self.show_notice(
                        "无法切换块注释",
                        "当前语言没有可用的块注释标记。",
                        dialog::Tone::Info,
                    ),
                }
            }
            Action::CopyLine => self.copy_selected_lines(),
            Action::DeleteLine => {
                let changed = self.document.delete_selected_lines();
                self.after_document_transform(changed);
            }
            Action::MoveLineUp => {
                let changed = self.document.move_selected_lines(true);
                self.after_document_transform(changed);
            }
            Action::MoveLineDown => {
                let changed = self.document.move_selected_lines(false);
                self.after_document_transform(changed);
            }
            Action::SortLinesAsc => {
                let changed = self.document.sort_selected_lines(false);
                self.after_document_transform(changed);
            }
            Action::SortLinesDesc => {
                let changed = self.document.sort_selected_lines(true);
                self.after_document_transform(changed);
            }
            Action::DeduplicateLines => {
                let changed = self.document.deduplicate_selected_lines();
                self.after_document_transform(changed);
            }
            Action::TrimTrailingWhitespace => {
                let changed = self.document.trim_trailing_whitespace();
                self.after_document_transform(changed);
            }
            Action::ToUpperCase => {
                let changed = self.document.transform_selection_case(CaseMode::Upper);
                self.after_document_transform(changed);
            }
            Action::ToLowerCase => {
                let changed = self.document.transform_selection_case(CaseMode::Lower);
                self.after_document_transform(changed);
            }
            Action::ToTitleCase => {
                let changed = self.document.transform_selection_case(CaseMode::Title);
                self.after_document_transform(changed);
            }
            Action::JoinLines => {
                let changed = self.document.join_selected_lines();
                self.after_document_transform(changed);
            }
            Action::SplitSelection => {
                let changed = self.document.split_selection_into_lines();
                self.after_document_transform(changed);
            }
            Action::CompleteWord => self.open_word_completion(),
            Action::ToggleIndentMode => {
                self.settings.use_spaces = !self.settings.use_spaces;
                self.persist_settings();
                self.show_notice(
                    "缩进设置",
                    if self.settings.use_spaces {
                        "已切换为空格缩进。"
                    } else {
                        "已切换为 Tab 缩进。"
                    },
                    dialog::Tone::Info,
                );
            }
            Action::IncreaseTabWidth => self.adjust_tab_width(1),
            Action::DecreaseTabWidth => self.adjust_tab_width(-1),
            Action::ToggleTheme => {
                self.settings_open = false;
                self.toggle_theme();
            }
            Action::Settings => self.open_settings(),
            Action::CheckUpdate => {
                self.open_settings();
                self.trigger_update_action();
            }
            Action::NewWindow => {
                self.settings_open = false;
                if let Err(error) = self.open_new_window() {
                    self.show_notice("新建窗口失败", &error, dialog::Tone::Danger);
                }
            }
            Action::SplitRight => {
                self.settings_open = false;
                self.split_editor(render::SplitAxis::Columns);
            }
            Action::SplitDown => {
                self.settings_open = false;
                self.split_editor(render::SplitAxis::Rows);
            }
            Action::NextPane => {
                self.settings_open = false;
                let next = 1 - self.active_pane_index().min(1);
                self.switch_active_pane(next);
            }
            Action::CloseSplit => {
                self.settings_open = false;
                self.close_split();
            }
        }
        self.sync_tsf_focus();
    }

    fn execute_encoding_command(&mut self, command: EncodingCommand) {
        self.prepare_overlay_switch();
        self.command_open = false;
        self.command_mode = CommandMode::Actions;
        self.command_query.clear();
        self.command_selected = 0;
        match command {
            EncodingCommand::Reopen(encoding) => {
                if self.document.is_dirty() {
                    self.dialog = Some(dialog::Dialog::confirm(
                        "重新打开文件",
                        format!(
                            "以 {} 重新读取“{}”会丢弃当前未保存的更改。",
                            encoding.label(),
                            self.document.display_name()
                        ),
                        dialog::Tone::Warning,
                        "重新打开",
                        dialog::Intent::Encoding(dialog::EncodingAction::Reopen(encoding)),
                    ));
                    self.dialog_hover = None;
                    self.dialog_pressed = None;
                    self.dialog_tab = None;
                    self.damage = Damage::Full;
                    self.render();
                } else {
                    self.perform_encoding_reopen(encoding);
                }
            }
            EncodingCommand::Convert(encoding) => {
                self.request_encoding_save(None, encoding, self.document.line_ending());
            }
            EncodingCommand::SaveAs(encoding) => {
                if let Some(path) = pick_save_file(self.hwnd, self.document.path()) {
                    self.request_encoding_save(Some(path), encoding, self.document.line_ending());
                } else {
                    self.sync_tsf_focus();
                }
            }
            EncodingCommand::ToggleBom => {
                let encoding = self
                    .document
                    .encoding()
                    .with_bom(!self.document.encoding().has_bom());
                self.request_encoding_save(None, encoding, self.document.line_ending());
            }
            EncodingCommand::LineEnding(line_ending) => {
                self.request_encoding_save(None, self.document.encoding(), line_ending);
            }
        }
    }

    fn request_encoding_save(
        &mut self,
        path: Option<PathBuf>,
        encoding: Encoding,
        line_ending: LineEnding,
    ) {
        if self.document.is_read_only() {
            self.show_notice(
                "无法转换编码",
                "大文件以只读模式打开，不能转换编码或换行符。",
                dialog::Tone::Warning,
            );
            return;
        }
        let lossy = match self.document.conversion_loss(encoding, line_ending) {
            Ok(loss) => loss,
            Err(error) => {
                self.show_notice("编码不可用", &error, dialog::Tone::Warning);
                return;
            }
        };
        if lossy > 0 {
            self.dialog = Some(dialog::Dialog::confirm(
                "转换会有损",
                format!(
                    "目标编码 {} 无法表示文档中的部分字符。继续会以替代字符写入，原字符将丢失。",
                    encoding.label()
                ),
                dialog::Tone::Warning,
                "仍然转换",
                dialog::Intent::Encoding(dialog::EncodingAction::Save {
                    path,
                    encoding,
                    line_ending,
                    allow_lossy: true,
                }),
            ));
            self.dialog_hover = None;
            self.dialog_pressed = None;
            self.dialog_tab = None;
            self.damage = Damage::Full;
            self.render();
            return;
        }
        self.perform_encoding_save(path, encoding, line_ending, false);
    }

    fn perform_encoding_save(
        &mut self,
        path: Option<PathBuf>,
        encoding: Encoding,
        line_ending: LineEnding,
        allow_lossy: bool,
    ) {
        let old_backup_key = Self::backup_key(self.tabs[self.active_tab].backup_id, &self.document);
        let path = match path.or_else(|| self.document.path().map(Path::to_path_buf)) {
            Some(path) => path,
            None => {
                let Some(path) = pick_save_file(self.hwnd, None) else {
                    self.sync_tsf_focus();
                    return;
                };
                path
            }
        };
        let result = if self.document.path() == Some(path.as_path()) {
            self.document
                .convert_and_save(encoding, line_ending, allow_lossy)
        } else {
            self.document
                .save_as_with(&path, encoding, line_ending, allow_lossy)
        };
        match result {
            Ok(()) => {
                self.record_recent(&path);
                self.delete_backup_for_key(&old_backup_key);
                let new_key =
                    Self::backup_key(self.tabs[self.active_tab].backup_id, &self.document);
                self.delete_backup_for_key(&new_key);
                self.sync_tsf_from_document();
                self.save_session();
                self.damage = Damage::Full;
                self.sync_tsf_focus();
                self.render();
            }
            Err(error) => self.show_notice("保存失败", &error, dialog::Tone::Danger),
        }
    }

    fn perform_encoding_reopen(&mut self, encoding: Encoding) {
        match self.document.reopen_with_encoding(encoding) {
            Ok(()) => {
                self.model.top_line = 0;
                self.model.scroll_x = 0.0;
                self.max_content_px = 0.0;
                self.follow_cursor_x = false;
                self.reset_syntax();
                self.reset_find_state();
                self.composition_before = None;
                self.rebind_tsf_for_document();
                self.damage = Damage::Full;
                self.sync_tsf_focus();
                self.render();
            }
            Err(error) => self.show_notice("重新打开失败", &error, dialog::Tone::Danger),
        }
    }

    fn schedule_startup_update_check(&self) {
        let interactive = self.params.probe == Probe::Shell
            && self.params.seconds.is_none()
            && std::env::var_os("NIB_NO_UPDATE_CHECK").is_none()
            && std::env::var_os("NIB_PROBE_SUMMARY").is_none()
            && std::env::var_os("NIB_SPIKE_SNAPSHOT").is_none()
            && std::env::var_os("NIB_PHASE_SUMMARY").is_none()
            && std::env::var_os("NIB_NO_SESSION").is_none();
        if self.settings.auto_check_updates && interactive {
            unsafe {
                SetTimer(Some(self.hwnd), TIMER_UPDATE_STARTUP, 3_000, None);
            }
        }
    }

    fn toggle_auto_check_updates(&mut self) {
        self.settings.auto_check_updates = !self.settings.auto_check_updates;
        self.persist_settings();
        self.render();
    }

    fn trigger_update_action(&mut self) {
        match self.update_state.clone() {
            UpdateState::Checking | UpdateState::Downloading { .. } => {}
            UpdateState::Available(_) => self.start_update_download(),
            UpdateState::ReadyToInstall(prepared) => self.confirm_and_launch_update(&prepared),
            _ => self.start_update_check(false),
        }
    }

    fn start_update_check(&mut self, silent: bool) {
        if matches!(
            self.update_state,
            UpdateState::Checking | UpdateState::Downloading { .. }
        ) {
            return;
        }
        if !silent {
            self.update_state = UpdateState::Checking;
            self.render();
        }
        let (tx, rx) = mpsc::channel();
        self.update_rx = Some(rx);
        let hwnd_raw = self.hwnd.0 as isize;
        let _ = std::thread::Builder::new()
            .name("nib-updater".to_string())
            .spawn(move || {
                let outcome = updater::check_latest_release();
                let _ = tx.send(UpdateEvent::Checked(outcome, silent));
                unsafe {
                    let _ = PostMessageW(
                        Some(HWND(hwnd_raw as *mut _)),
                        NIB_UPDATE_EVENT,
                        WPARAM(0),
                        LPARAM(0),
                    );
                }
            });
    }

    fn start_update_download(&mut self) {
        let UpdateState::Available(release) = self.update_state.clone() else {
            return;
        };
        self.update_state = UpdateState::Downloading {
            version: release.version.clone(),
            percent: 0,
        };
        self.render();
        let (tx, rx) = mpsc::channel();
        self.update_rx = Some(rx);
        let hwnd_raw = self.hwnd.0 as isize;
        let _ = std::thread::Builder::new()
            .name("nib-updater-dl".to_string())
            .spawn(move || {
                let progress_tx = tx.clone();
                let result = updater::download_and_verify(&release, move |percent| {
                    let _ = progress_tx.send(UpdateEvent::Progress(percent));
                    unsafe {
                        let _ = PostMessageW(
                            Some(HWND(hwnd_raw as *mut _)),
                            NIB_UPDATE_EVENT,
                            WPARAM(0),
                            LPARAM(0),
                        );
                    }
                });
                let _ = tx.send(UpdateEvent::Downloaded(result));
                unsafe {
                    let _ = PostMessageW(
                        Some(HWND(hwnd_raw as *mut _)),
                        NIB_UPDATE_EVENT,
                        WPARAM(0),
                        LPARAM(0),
                    );
                }
            });
    }

    fn poll_update_events(&mut self) {
        let mut events = Vec::new();
        let mut disconnected = false;
        if let Some(rx) = &self.update_rx {
            loop {
                match rx.try_recv() {
                    Ok(event) => events.push(event),
                    Err(mpsc::TryRecvError::Empty) => break,
                    Err(mpsc::TryRecvError::Disconnected) => {
                        disconnected = true;
                        break;
                    }
                }
            }
        }
        if disconnected {
            self.update_rx = None;
        }
        if events.is_empty() {
            return;
        }
        let mut ready_to_prompt = None;
        for event in events {
            match event {
                UpdateEvent::Checked(result, silent) => {
                    self.update_rx = None;
                    match result {
                        Ok(updater::CheckOutcome::Available(release)) => {
                            self.update_state = UpdateState::Available(release);
                        }
                        Ok(updater::CheckOutcome::UpToDate { latest }) => {
                            if !silent {
                                self.update_state = UpdateState::UpToDate(latest);
                            }
                        }
                        Ok(updater::CheckOutcome::NoRelease) => {
                            if !silent {
                                self.update_state = UpdateState::NoRelease;
                            }
                        }
                        Err(message) => {
                            if !silent {
                                self.update_state = UpdateState::Error(message);
                            }
                        }
                    }
                }
                UpdateEvent::Progress(percent) => {
                    if let UpdateState::Downloading { version, .. } = &self.update_state {
                        self.update_state = UpdateState::Downloading {
                            version: version.clone(),
                            percent,
                        };
                    }
                }
                UpdateEvent::Downloaded(result) => {
                    self.update_rx = None;
                    match result {
                        Ok(prepared) => {
                            ready_to_prompt = Some(prepared.clone());
                            self.update_state = UpdateState::ReadyToInstall(prepared);
                        }
                        Err(message) => {
                            self.update_state = UpdateState::Error(message);
                        }
                    }
                }
            }
        }
        self.recenter_tsf_window(true);
        self.render();
        if let Some(prepared) = ready_to_prompt {
            self.confirm_and_launch_update(&prepared);
        }
    }

    fn confirm_and_launch_update(&mut self, prepared: &updater::PreparedUpdate) {
        let verify_note = if prepared.sha256_verified {
            "SHA-256 校验已通过。"
        } else {
            "未附带 SHA256SUMS.txt，请确认来源可信。"
        };
        let mode_note = if prepared.portable {
            "便携版将关闭 Nib、替换程序并保留 NibData 后自动重启。"
        } else {
            "安装版将关闭 Nib 并启动新版安装程序完成覆盖升级。"
        };
        let message = format!(
            "Nib v{} 已下载就绪。\n{}\n{}\n\n现在退出并更新吗？",
            prepared.version, verify_note, mode_note
        );
        self.dialog = Some(dialog::Dialog::confirm(
            "应用内更新",
            message,
            dialog::Tone::Info,
            "立即更新",
            dialog::Intent::InstallUpdate(prepared.clone()),
        ));
        self.dialog_hover = None;
        self.dialog_pressed = None;
        self.dialog_tab = None;
        self.damage = Damage::Full;
        self.render();
    }

    fn update_badge_text(&self) -> Option<String> {
        match &self.update_state {
            UpdateState::Available(release) => Some(format!("发现 v{}", release.version)),
            UpdateState::Downloading { percent, .. } => Some(format!("下载更新 {percent}%")),
            UpdateState::ReadyToInstall(prepared) => {
                Some(format!("重启更新 v{}", prepared.version))
            }
            _ => None,
        }
    }

    fn update_settings_view(&self) -> UpdateSettingsView {
        let (status, action_label, action_primary, busy) = match &self.update_state {
            UpdateState::Idle => (
                "未检查更新".to_string(),
                "检查更新".to_string(),
                false,
                false,
            ),
            UpdateState::Checking => (
                "正在检查更新…".to_string(),
                "检查中…".to_string(),
                false,
                true,
            ),
            UpdateState::NoRelease => (
                "暂无已发布版本".to_string(),
                "重新检查".to_string(),
                false,
                false,
            ),
            UpdateState::UpToDate(latest) => (
                format!("已是最新 (v{latest})"),
                "检查更新".to_string(),
                false,
                false,
            ),
            UpdateState::Available(release) => (
                format!("发现新版本 v{}", release.version),
                "下载更新".to_string(),
                true,
                false,
            ),
            UpdateState::Downloading { version, percent } => (
                format!("正在下载 v{version} ({percent}%)"),
                format!("{percent}%"),
                false,
                true,
            ),
            UpdateState::ReadyToInstall(prepared) => (
                format!("v{} 已就绪", prepared.version),
                "立即更新".to_string(),
                true,
                false,
            ),
            UpdateState::Error(error) => (error.clone(), "重试".to_string(), false, false),
        };
        UpdateSettingsView {
            version: updater::CURRENT_VERSION.to_string(),
            status,
            auto_check: self.settings.auto_check_updates,
            action_label,
            action_primary,
            busy,
        }
    }

    fn open_goto(&mut self) {
        self.prepare_overlay_switch();
        self.tree_filter_focus = false;
        self.stop_project_search();
        self.find_replace_mode = false;
        self.find_field = FindField::Query;
        self.model.find_open = true;
        self.find_focus = true;
        self.goto_mode = true;
        self.goto_text.clear();
        self.find_count.clear();
        self.find_matches.clear();
        self.find_index = 0;
        self.sync_tsf_focus();
        self.render();
    }

    fn start_tsf(&mut self) {
        if self.params.probe == Probe::Virtual || self.tsf.is_some() {
            return;
        }
        // Large read-only documents still need a TSF store for their search fields.
        let state = self
            .state
            .clone()
            .unwrap_or_else(|| TextState::new(self.hwnd, ""));
        let overlay = TextState::new(self.hwnd, "");
        if !self.com_initialized {
            let com = unsafe { OleInitialize(None) };
            self.com_initialized = com.is_ok();
        }
        match Tsf::initialize(self.hwnd, state, overlay.clone()) {
            Ok(tsf) => {
                self.overlay_state = Some(overlay);
                self.tsf = Some(tsf);
                self.tsf_error = None;
                if unsafe { GetFocus() == self.hwnd } {
                    self.window_focused = true;
                }
                self.sync_tsf_focus();
            }
            Err(error) => {
                self.tsf_error = Some(format!("{error}"));
            }
        }
        self.mark_phase("tsf_ready");
        unsafe {
            SetTimer(Some(self.hwnd), TIMER_IME, 33, None);
        }
        self.render();
    }

    fn rebind_tsf_for_document(&mut self) {
        unsafe {
            let _ = KillTimer(Some(self.hwnd), TIMER_IME);
        }
        self.prepare_overlay_switch();
        self.tsf = None;
        self.overlay_state = None;
        self.last_overlay_tsf_revision = 0;
        self.state = None;
        self.last_tsf_revision = 0;
        self.composition_before = None;
        if self.document.is_read_only() {
            self.model.active_text = self.document.cursor_line_text();
            self.start_tsf();
            return;
        }
        let state = TextState::new(self.hwnd, "");
        let wrap_width = self.tsf_wrap_width();
        fill_tsf_window(&self.document, &mut state.borrow_mut(), false, wrap_width);
        self.last_tsf_revision = state.borrow().revision;
        self.model.active_text = self.document.cursor_line_text();
        self.state = Some(state);
        self.start_tsf();
    }

    fn cancel_input(&mut self) {
        self.pending_key = None;
    }

    fn focused_tsf(&self) -> Option<&Tsf> {
        let desired = self.desired_tsf_focus();
        self.tsf
            .as_ref()
            .filter(|tsf| desired != tsf::TsfFocus::None && tsf.focus_target() == desired)
    }

    fn wants_global_key(&self, key: u32) -> bool {
        if self.dialog.is_some() {
            return true;
        }
        if self.command_open || self.settings_open {
            return false;
        }
        let control = unsafe { GetKeyState(VK_CONTROL.0 as i32) < 0 };
        let shift = unsafe { GetKeyState(VK_SHIFT.0 as i32) < 0 };
        let alt = unsafe { GetKeyState(VK_MENU.0 as i32) < 0 };
        self.wants_find_input_shortcut(key, control, shift, alt)
            || self.settings.action_for(key, control, shift, alt).is_some()
    }

    fn wants_find_input_shortcut(&self, key: u32, control: bool, shift: bool, alt: bool) -> bool {
        self.model.find_open
            && self.find_focus
            && control
            && !shift
            && !alt
            && matches!(key, 0x08 | 0x43 | 0x56 | 0x58)
    }

    fn visible_rows(&self) -> usize {
        let rect = self.active_editor_rect();
        render::visible_whole_rows(rect.top, rect.bottom, self.line_height)
    }

    fn gutter_width(&self) -> f32 {
        let total_lines = if self.model.mode == render::Mode::Virtual {
            VIRTUAL_TOTAL
        } else {
            self.document.line_count()
        };
        render::gutter_width_for_lines(total_lines, GUTTER_WIDTH)
    }

    fn wrap_enabled(&self) -> bool {
        self.tabs
            .get(self.active_tab)
            .and_then(|tab| tab.panes.get(tab.active_pane))
            .is_some_and(|pane| pane.wrap)
    }

    fn active_pane_index(&self) -> usize {
        self.tabs
            .get(self.active_tab)
            .map(|tab| tab.active_pane)
            .unwrap_or(0)
    }

    fn split_axis(&self) -> Option<render::SplitAxis> {
        self.tabs.get(self.active_tab).and_then(|tab| tab.split)
    }

    fn split_active(&self) -> bool {
        self.split_axis().is_some()
    }

    fn editor_rects(&self) -> [render::EditorRect; 2] {
        let width = self.target_size.0 as f32 / self.scale.max(0.1);
        let height = self.target_size.1 as f32 / self.scale.max(0.1);
        let sidebar = if self.sidebar_visible {
            self.sidebar_width
        } else {
            0.0
        };
        let left = ACTIVITY_WIDTH + sidebar;
        let top = TITLE_HEIGHT + TABBAR_HEIGHT;
        let right = width;
        let bottom = height - STATUS_HEIGHT;
        match self.split_axis() {
            Some(render::SplitAxis::Columns) => {
                let middle = (left + right) / 2.0;
                [
                    render::EditorRect {
                        left,
                        top,
                        right: middle,
                        bottom,
                    },
                    render::EditorRect {
                        left: middle,
                        top,
                        right,
                        bottom,
                    },
                ]
            }
            Some(render::SplitAxis::Rows) => {
                let middle = (top + bottom) / 2.0;
                [
                    render::EditorRect {
                        left,
                        top,
                        right,
                        bottom: middle,
                    },
                    render::EditorRect {
                        left,
                        top: middle,
                        right,
                        bottom,
                    },
                ]
            }
            None => [
                render::EditorRect {
                    left,
                    top,
                    right,
                    bottom,
                },
                render::EditorRect {
                    left,
                    top,
                    right,
                    bottom,
                },
            ],
        }
    }

    fn active_editor_rect(&self) -> render::EditorRect {
        self.editor_rects()[self.active_pane_index()]
    }

    fn pane_at(&self, x: f32, y: f32) -> Option<usize> {
        if !self.split_active() {
            return Some(0);
        }
        self.editor_rects()
            .iter()
            .position(|rect| x >= rect.left && x < rect.right && y >= rect.top && y < rect.bottom)
    }

    fn wrap_width_cells(&self) -> usize {
        (self.editor_code_width() / self.mono_advance.max(1.0))
            .floor()
            .max(8.0) as usize
    }

    fn layout_width_cells(&self) -> usize {
        if self.wrap_enabled() {
            self.wrap_width_cells()
        } else {
            usize::MAX / 4
        }
    }

    fn wants_layout_index(&self) -> bool {
        self.wrap_enabled() || self.fold.any_collapsed()
    }

    fn layout_hidden(&self) -> Vec<bool> {
        if self.fold.any_collapsed() {
            self.fold.hidden_lines(self.document.line_count())
        } else {
            Vec::new()
        }
    }

    fn wrap_active(&self) -> bool {
        self.wants_layout_index()
            && self.wrap_index.as_ref().is_some_and(|index| {
                index.width_cells == self.layout_width_cells()
                    && index.revision == self.document.revision()
                    && index.line_count() == self.document.line_count()
            })
    }

    fn tsf_wrap_width(&self) -> Option<usize> {
        self.wrap_active()
            .then(|| self.wrap_index.as_ref().map(|index| index.width_cells))
            .flatten()
    }

    fn indent_language_name(&self) -> String {
        self.syntax_language
            .map(|language| language.label().to_ascii_lowercase())
            .or_else(|| {
                self.udl_language
                    .as_ref()
                    .map(|language| language.name.clone())
            })
            .unwrap_or_else(|| "plain".to_string())
    }

    fn indent_width(&self) -> usize {
        self.settings
            .indent_width(&self.indent_language_name())
            .max(1) as usize
    }

    fn comment_tokens(&self) -> (Option<String>, Option<(String, String)>) {
        if let Some(udl) = &self.udl_language {
            return (
                udl.line_comment.clone(),
                udl.block_comment_start
                    .clone()
                    .zip(udl.block_comment_end.clone()),
            );
        }
        let Some(language) = self.syntax_language else {
            return (None, None);
        };
        let line = line_comment_token(language).map(str::to_string);
        let block = match language {
            LanguageId::Css
            | LanguageId::JavaScript
            | LanguageId::TypeScript
            | LanguageId::Tsx
            | LanguageId::Java
            | LanguageId::CSharp
            | LanguageId::Go
            | LanguageId::Php
            | LanguageId::Sql
            | LanguageId::Rust
            | LanguageId::C
            | LanguageId::Cpp => Some(("/*".to_string(), "*/".to_string())),
            LanguageId::Html | LanguageId::Xml | LanguageId::Markdown => {
                Some(("<!--".to_string(), "-->".to_string()))
            }
            _ => None,
        };
        (line, block)
    }

    fn after_document_transform(&mut self, changed: bool) {
        if !changed {
            return;
        }
        self.sync_tsf_from_document();
        self.damage = Damage::Full;
        self.follow_cursor_x = true;
        self.render();
    }

    fn copy_selected_lines(&mut self) {
        let text = self.document.selected_lines_text();
        if let Err(error) = set_clipboard_text(self.hwnd, &text) {
            self.show_notice("复制失败", &error, dialog::Tone::Warning);
        }
    }

    fn open_word_completion(&mut self) {
        let prefix = self.document.current_word_prefix();
        let revision = self.document.revision();
        let Some(index) = self
            .word_index
            .as_ref()
            .filter(|index| index.revision == revision)
        else {
            self.schedule_word_index();
            self.show_notice(
                "词补全",
                "当前文档词索引正在后台建立，请稍后再试。",
                dialog::Tone::Info,
            );
            return;
        };
        let items = filter_completion_words(&index.words, &prefix);
        if items.is_empty() {
            self.show_notice(
                "词补全",
                if prefix.is_empty() {
                    "当前文档没有可补全的词。"
                } else {
                    "没有匹配当前前缀的词。"
                },
                dialog::Tone::Info,
            );
            return;
        }
        self.completion_prefix = prefix;
        self.completion_items = items;
        self.completion_selected = 0;
        self.completion_open = true;
        self.update_completion_layout();
        self.render();
    }

    fn schedule_word_index(&mut self) {
        if self.document.is_read_only() || self.document.is_large() {
            return;
        }
        let revision = self.document.revision();
        if revision == self.completion_scheduled_revision
            || self
                .word_index
                .as_ref()
                .is_some_and(|index| index.revision == revision)
        {
            return;
        }
        if self.completion_service.is_none() {
            self.completion_service = Some(CompletionService::new());
        }
        self.completion_scheduled_revision = revision;
        unsafe {
            SetTimer(Some(self.hwnd), TIMER_WORD_INDEX, 900, None);
        }
    }

    fn request_word_index(&mut self) {
        unsafe {
            let _ = KillTimer(Some(self.hwnd), TIMER_WORD_INDEX);
        }
        let Some((revision, snapshot)) = self.document.word_index_snapshot() else {
            return;
        };
        let Some(service) = &self.completion_service else {
            return;
        };
        self.completion_generation = self.completion_generation.wrapping_add(1);
        self.completion_requested_revision = Some(revision);
        self.completion_in_flight = service.request(self.completion_generation, revision, snapshot);
        if self.completion_in_flight {
            unsafe {
                SetTimer(Some(self.hwnd), TIMER_WORD_POLL, 50, None);
            }
        }
    }

    fn poll_word_index(&mut self) {
        let Some(service) = &self.completion_service else {
            return;
        };
        let mut received = None;
        while let Some(event) = service.try_recv() {
            received = Some(event);
        }
        if let Some(event) = received {
            if event.generation == self.completion_generation {
                self.word_index = Some(event.index);
                self.completion_in_flight = false;
                self.completion_requested_revision = None;
                if self.completion_open {
                    self.refresh_word_completion();
                }
            }
        }
        if self.completion_in_flight {
            unsafe {
                SetTimer(Some(self.hwnd), TIMER_WORD_POLL, 50, None);
            }
        } else {
            unsafe {
                let _ = KillTimer(Some(self.hwnd), TIMER_WORD_POLL);
            }
            if self
                .word_index
                .as_ref()
                .is_none_or(|index| index.revision != self.document.revision())
            {
                self.schedule_word_index();
            }
        }
    }

    fn refresh_word_completion(&mut self) {
        if !self.completion_open {
            return;
        }
        let prefix = self.document.current_word_prefix();
        let revision = self.document.revision();
        let Some(index) = self
            .word_index
            .as_ref()
            .filter(|index| index.revision == revision)
        else {
            self.completion_open = false;
            self.completion_items.clear();
            return;
        };
        let items = filter_completion_words(&index.words, &prefix);
        if prefix.is_empty() || items.is_empty() {
            self.completion_open = false;
            self.completion_items.clear();
            return;
        }
        self.completion_prefix = prefix;
        self.completion_items = items;
        self.completion_selected = self
            .completion_selected
            .min(self.completion_items.len().saturating_sub(1));
        self.update_completion_layout();
    }

    fn close_word_completion(&mut self) {
        self.completion_open = false;
        self.completion_items.clear();
        self.completion_prefix.clear();
    }

    fn accept_word_completion(&mut self) {
        let Some(item) = self.completion_items.get(self.completion_selected).cloned() else {
            self.close_word_completion();
            return;
        };
        let before_lines = self.document.line_count();
        let before_top = self.model.top_line;
        let before_dirty = self.document.is_dirty();
        let before_bracket = self.model.bracket_match;
        if let Some(change) = self.document.replace_current_word_prefix(&item) {
            self.sync_tsf_edit(change);
            self.notify_tsf_change(change);
            self.follow_cursor_x = true;
            self.close_word_completion();
            self.render_edit(
                before_lines,
                before_top,
                before_dirty,
                before_bracket,
                self.document.cursor().line,
            );
        } else {
            self.close_word_completion();
        }
    }

    fn update_completion_layout(&mut self) {
        if !self.completion_open {
            return;
        }
        let width = self.target_size.0 as f32 / self.scale.max(0.1);
        let height = self.target_size.1 as f32 / self.scale.max(0.1);
        let sidebar_w = if self.sidebar_visible {
            self.sidebar_width
        } else {
            0.0
        };
        let code_left = ACTIVITY_WIDTH + sidebar_w + self.gutter_width() + render::EDITOR_CODE_GAP;
        let cursor = self.document.cursor();
        let text = self.document.cursor_line_text();
        let prefix_chars = self.completion_prefix.chars().count();
        let start_column = cursor.column.saturating_sub(prefix_chars);
        let cursor_px = text
            .chars()
            .take(start_column)
            .map(tsf::char_width_units)
            .sum::<f32>()
            * self.mono_advance;
        let row = self.wrap_cursor_row().saturating_sub(self.model.top_line);
        let editor_top = TITLE_HEIGHT + TABBAR_HEIGHT + render::EDITOR_PAD_TOP;
        let status_top = height - STATUS_HEIGHT;
        let popup_width = 260.0f32.min((width - 24.0).max(120.0));
        let row_height = 22.0;
        let popup_height = (self.completion_items.len().min(8) as f32 * row_height + 8.0)
            .min((status_top - editor_top - 8.0).max(row_height));
        let x = (code_left + cursor_px - self.model.scroll_x)
            .clamp(8.0, (width - popup_width - 8.0).max(8.0));
        let below = editor_top + (row + 1) as f32 * self.line_height;
        let y = if below + popup_height <= status_top {
            below
        } else {
            (editor_top + row as f32 * self.line_height - popup_height).max(editor_top)
        };
        self.completion_rect = (x, y, popup_width, popup_height);
    }

    fn adjust_tab_width(&mut self, delta: i32) {
        let language = self.indent_language_name();
        let current = self.settings.indent_width(&language) as i32;
        self.settings
            .set_indent_width(&language, (current + delta).clamp(1, 16) as u32);
        self.persist_settings();
        self.ensure_layout_width();
    }

    fn ensure_layout_width(&mut self) {
        if self.wrap_enabled() {
            let width = self.wrap_width_cells();
            if width != self.wrap_width_cells {
                self.wrap_width_cells = width;
                self.request_wrap_rebuild();
            }
        }
    }

    fn toggle_wrap(&mut self) {
        if self.document.is_read_only() {
            self.show_notice(
                "无法开启软换行",
                "超过 50 MB 的只读文档暂不支持软换行。",
                dialog::Tone::Warning,
            );
            return;
        }
        let tab = self.active_tab;
        let pane = self.tabs[tab].active_pane.min(1);
        let enabled = !self.tabs[tab].panes[pane].wrap;
        self.tabs[tab].panes[pane].wrap = enabled;
        self.damage = Damage::Full;
        if enabled {
            self.wrap_width_cells = self.wrap_width_cells();
            self.model.top_line = self.document.cursor().line;
            self.wrap_anchor_line = self.document.cursor().line;
            self.request_wrap_rebuild();
        } else {
            if let Some(index) = &self.wrap_index {
                self.model.top_line = index
                    .line_for_row(self.model.top_line)
                    .min(self.document.line_count().saturating_sub(1));
            }
            self.model.scroll_x = 0.0;
            if self.fold.any_collapsed() {
                self.wrap_width_cells = self.layout_width_cells();
                self.request_wrap_rebuild();
            } else {
                self.wrap_index = None;
                self.wrap_pending = false;
                if let Some(service) = &self.wrap_service {
                    service.cancel(self.wrap_generation);
                }
                unsafe {
                    let _ = KillTimer(Some(self.hwnd), TIMER_WRAP);
                }
            }
        }
        self.recenter_tsf_window(true);
        self.render();
    }

    fn request_wrap_rebuild(&mut self) {
        if !self.wants_layout_index() {
            self.wrap_pending = false;
            return;
        }
        let Some(snapshot) = self.document.wrap_snapshot() else {
            self.wrap_pending = false;
            return;
        };
        self.wrap_generation = self.wrap_generation.wrapping_add(1);
        let revision = self.document.revision();
        let width = self.layout_width_cells();
        self.wrap_width_cells = width;
        self.wrap_requested_width = width;
        self.wrap_requested_revision = revision;
        self.wrap_pending = true;
        self.wrap_anchor_line = self
            .wrap_index
            .as_ref()
            .map(|index| index.line_for_row(self.model.top_line))
            .unwrap_or(self.model.top_line)
            .min(self.document.line_count().saturating_sub(1));
        let hidden = self.layout_hidden();
        let service = self.wrap_service.get_or_insert_with(WrapService::new);
        service.request(WrapRequest {
            generation: self.wrap_generation,
            revision,
            width_cells: width,
            snapshot,
            hidden,
        });
        unsafe {
            SetTimer(Some(self.hwnd), TIMER_WRAP, 80, None);
        }
    }

    fn poll_wrap(&mut self) -> bool {
        let mut changed = false;
        while let Some(response) = self.wrap_service.as_ref().and_then(WrapService::try_recv) {
            if response.generation != self.wrap_generation {
                continue;
            }
            if response.width_cells != self.wrap_width_cells
                || response.revision != self.document.revision()
            {
                continue;
            }
            self.wrap_index = Some(response.index);
            self.wrap_pending = false;
            self.model.top_line = self
                .wrap_index
                .as_ref()
                .map(|index| index.row_for_line(self.wrap_anchor_line))
                .unwrap_or(self.wrap_anchor_line);
            self.damage = Damage::Full;
            changed = true;
        }
        if changed {
            self.recenter_tsf_window(true);
            self.render();
        }
        changed
    }

    fn sync_wrap_index(&mut self) {
        self.sync_inactive_pane_wrap_indexes();
        if !self.wants_layout_index() {
            self.wrap_index = None;
            self.wrap_pending = false;
            return;
        }
        let width = self.layout_width_cells();
        if self.wrap_index.is_none() {
            if !self.wrap_pending {
                self.request_wrap_rebuild();
            }
            return;
        }
        let revision = self.document.revision();
        let hidden_serial_changed = self.fold.serial != self.fold_layout_serial;
        let Some(index) = self.wrap_index.as_ref() else {
            return;
        };
        if index.width_cells != width {
            if !self.wrap_pending {
                self.model.top_line = index.line_for_row(self.model.top_line);
                self.wrap_anchor_line = self.model.top_line;
                self.request_wrap_rebuild();
            }
            return;
        }
        if index.revision == revision {
            if hidden_serial_changed {
                let hidden = self.layout_hidden();
                if let Some(index) = self.wrap_index.as_mut() {
                    index.set_hidden(&hidden);
                }
                self.fold_layout_serial = self.fold.serial;
            }
            return;
        }
        if self.wrap_pending {
            return;
        }
        let Some(change) = self.document.last_change() else {
            self.wrap_index = None;
            self.request_wrap_rebuild();
            return;
        };
        if index.revision.wrapping_add(1) != revision {
            self.wrap_index = None;
            self.request_wrap_rebuild();
            return;
        }
        let start_line = self
            .document
            .position_for_char_offset(change.start)
            .map(|position| position.line)
            .unwrap_or(0);
        let end_line = self
            .document
            .position_for_char_offset(change.new_end)
            .map(|position| position.line)
            .unwrap_or(start_line);
        let Some(snapshot) = self.document.wrap_snapshot() else {
            self.wrap_index = None;
            return;
        };
        let line_count = self.document.line_count();
        let hidden = self.layout_hidden();
        let old_top_line = index.line_for_row(self.model.top_line);
        let Some(index) = self.wrap_index.as_mut() else {
            return;
        };
        if !index.apply_change(
            &snapshot,
            revision,
            width,
            wrap::WrapEdit {
                start_line,
                new_end_line: end_line,
                new_line_count: line_count,
            },
            &hidden,
        ) {
            self.wrap_index = None;
            self.request_wrap_rebuild();
        } else {
            self.fold_layout_serial = self.fold.serial;
            self.model.top_line = self
                .wrap_index
                .as_ref()
                .map(|index| index.row_for_line(old_top_line))
                .unwrap_or(old_top_line);
        }
    }

    fn sync_inactive_pane_wrap_indexes(&mut self) {
        let Some(tab) = self.tabs.get(self.active_tab) else {
            return;
        };
        if tab.split.is_none() {
            return;
        }
        let active = tab.active_pane.min(1);
        let revision = self.document.revision();
        let line_count = self.document.line_count();
        let fold_changed = self.fold.serial != self.fold_layout_serial;
        let incremental = line_count <= 16_384 && !self.fold.any_collapsed();
        let change = self.document.last_change();
        let snapshot = self.document.wrap_snapshot();
        let rects = self.editor_rects();
        for index in 0..2 {
            if index == active {
                continue;
            }
            let rect = rects[index];
            let gutter_w = self.gutter_width();
            let width = (((rect.right
                - rect.left
                - gutter_w
                - render::EDITOR_CODE_GAP
                - render::EDITOR_PAD_RIGHT)
                / self.mono_advance.max(1.0))
            .floor()
            .max(8.0)) as usize;
            let pane = &mut self.tabs[self.active_tab].panes[index];
            let Some(wrap) = pane.wrap_index.as_mut() else {
                continue;
            };
            if !pane.wrap || wrap.width_cells != width || wrap.line_count() != line_count {
                pane.wrap_index = None;
                continue;
            }
            if wrap.revision == revision {
                if fold_changed {
                    pane.wrap_index = None;
                }
                continue;
            }
            if !incremental {
                pane.wrap_index = None;
                continue;
            }
            let Some(change) = change else {
                pane.wrap_index = None;
                continue;
            };
            let Some(snapshot) = snapshot.as_ref() else {
                pane.wrap_index = None;
                continue;
            };
            if wrap.revision.wrapping_add(1) != revision {
                pane.wrap_index = None;
                continue;
            }
            let start_line = self
                .document
                .position_for_char_offset(change.start)
                .map(|position| position.line)
                .unwrap_or(0);
            let end_line = self
                .document
                .position_for_char_offset(change.new_end)
                .map(|position| position.line)
                .unwrap_or(start_line);
            let hidden_lines = Vec::new();
            if !wrap.apply_change(
                snapshot,
                revision,
                width,
                wrap::WrapEdit {
                    start_line,
                    new_end_line: end_line,
                    new_line_count: line_count,
                },
                &hidden_lines,
            ) {
                pane.wrap_index = None;
            }
        }
    }

    fn fold_language(&self) -> Option<LanguageId> {
        if self.document.byte_len() > FOLD_TEXT_LIMIT_BYTES {
            return None;
        }
        self.document.path().and_then(nib_syntax::detect)
    }

    fn schedule_fold_parse(&mut self) {
        if self.first_frame_instant.is_none() {
            unsafe {
                SetTimer(Some(self.hwnd), TIMER_FOLD, 400, None);
            }
            return;
        }
        if self.fold.pending {
            return;
        }
        let Some(language) = self.fold_language() else {
            return;
        };
        let revision = self.document.revision();
        if self.fold_language == Some(language) && self.fold.is_current(revision) {
            return;
        }
        if self.last_input.elapsed() < Duration::from_millis(SYNTAX_IDLE_MS) {
            unsafe {
                SetTimer(Some(self.hwnd), TIMER_FOLD, 220, None);
            }
            return;
        }
        self.request_fold_parse(language);
    }

    fn request_fold_parse(&mut self, language: LanguageId) {
        if self.fold.pending {
            return;
        }
        if self.document.byte_len() > FOLD_TEXT_LIMIT_BYTES {
            return;
        }
        let revision = self.document.revision();
        self.fold.generation = self.fold.generation.wrapping_add(1);
        let generation = self.fold.generation;
        self.fold.pending = true;
        self.fold_language = Some(language);
        self.fold_requested_revision = revision;
        let text = Arc::<str>::from(self.document.text());
        let service = self.fold_service.get_or_insert_with(FoldService::new);
        if !service.request(FoldRequest {
            generation,
            revision,
            language,
            text,
        }) {
            self.fold.pending = false;
            return;
        }
        unsafe {
            SetTimer(Some(self.hwnd), TIMER_FOLD, 80, None);
        }
    }

    fn poll_fold(&mut self) -> bool {
        let mut changed = false;
        while let Some(response) = self.fold_service.as_ref().and_then(FoldService::try_recv) {
            if response.generation != self.fold.generation
                || response.revision != self.document.revision()
            {
                self.fold.pending = false;
                continue;
            }
            self.fold_parse_ms = response.parse_ms;
            let line_count = self.document.line_count();
            let logical_top = self
                .wrap_index
                .as_ref()
                .map(|index| index.line_for_row(self.model.top_line))
                .unwrap_or(self.model.top_line);
            self.fold.apply(response, line_count);
            self.fold_layout_serial = u64::MAX;
            self.sync_fold_layout();
            self.model.top_line = self
                .wrap_index
                .as_ref()
                .map(|index| index.row_for_line(logical_top))
                .unwrap_or(logical_top);
            self.damage = Damage::Full;
            changed = true;
        }
        if changed {
            self.render();
        }
        changed
    }

    fn sync_fold_layout(&mut self) {
        let revision = self.document.revision();
        let width = self.layout_width_cells();
        let hidden = self.layout_hidden();
        if let Some(index) = self.wrap_index.as_mut() {
            if index.revision == revision && index.width_cells == width {
                index.set_hidden(&hidden);
                self.fold_layout_serial = self.fold.serial;
                return;
            }
        }
        if self.wants_layout_index() {
            self.request_wrap_rebuild();
        }
    }

    fn toggle_fold_at(&mut self, line: usize) -> bool {
        if !self.fold.is_current(self.document.revision()) {
            if let Some(language) = self.fold_language() {
                self.request_fold_parse(language);
            }
            return false;
        }
        let logical_top = self
            .wrap_index
            .as_ref()
            .map(|index| index.line_for_row(self.model.top_line))
            .unwrap_or(self.model.top_line);
        if !self.fold.toggle(line) {
            return false;
        }
        self.sync_fold_layout();
        self.model.top_line = self
            .wrap_index
            .as_ref()
            .map(|index| index.row_for_line(logical_top))
            .unwrap_or(logical_top);
        self.damage = Damage::Full;
        self.recenter_tsf_window(true);
        self.render();
        true
    }

    fn expand_fold_for_line(&mut self, line: usize) {
        if !self.fold.auto_expand(line) {
            return;
        }
        self.sync_fold_layout();
        self.damage = Damage::Full;
    }

    fn collapse_all_folds(&mut self) {
        if !self.fold.is_current(self.document.revision()) {
            if let Some(language) = self.fold_language() {
                self.request_fold_parse(language);
            }
            self.show_notice(
                "代码折叠",
                "折叠范围仍在后台解析，请稍后重试。",
                dialog::Tone::Info,
            );
            return;
        }
        if self.fold.collapse_all() {
            self.sync_fold_layout();
            self.damage = Damage::Full;
            self.recenter_tsf_window(true);
            self.render();
        }
    }

    fn expand_all_folds(&mut self) {
        if self.fold.expand_all() {
            self.sync_fold_layout();
            self.damage = Damage::Full;
            self.recenter_tsf_window(true);
            self.render();
        }
    }

    fn wrap_cursor_row(&self) -> usize {
        let Some(index) = self.wrap_index.as_ref() else {
            return self.document.cursor().line;
        };
        let cursor = self.document.cursor();
        let row = index.row_for_line(cursor.line);
        let text = self.document.line_text(cursor.line);
        let segments = wrap::segments_for_line(&text, index.width_cells);
        let (segment, _) = wrap::segment_index_for_column(&segments, cursor.column);
        row + segment
    }

    fn move_wrap_vertical(&mut self, delta: isize, extend: bool) {
        let Some(index) = self.wrap_index.as_ref() else {
            self.document.move_all(
                if delta < 0 {
                    MoveDirection::Up
                } else {
                    MoveDirection::Down
                },
                extend,
            );
            return;
        };
        let cursor = self.document.cursor();
        let current_row = self.wrap_cursor_row();
        let target_row = if delta < 0 {
            current_row.saturating_sub(delta.unsigned_abs())
        } else {
            (current_row + delta as usize).min(index.total_rows().saturating_sub(1))
        };
        if target_row == current_row {
            return;
        }
        let line = index.line_for_row(target_row);
        let line_row = index.row_for_line(line);
        let text = self.document.line_text(line);
        let segments = wrap::segments_for_line(&text, index.width_cells);
        let segment_index = (target_row - line_row).min(segments.len().saturating_sub(1));
        let segment = segments[segment_index];
        let current_text = self.document.line_text(cursor.line);
        let current_segments = wrap::segments_for_line(&current_text, index.width_cells);
        let (current_segment, _) = wrap::segment_index_for_column(&current_segments, cursor.column);
        let current_start = current_segments[current_segment].start;
        let x: usize = current_text
            .chars()
            .skip(current_start)
            .take(cursor.column.saturating_sub(current_start))
            .map(wrap::char_cells)
            .sum();
        let segment_text: String = text
            .chars()
            .skip(segment.start)
            .take(segment.end.saturating_sub(segment.start))
            .collect();
        let column = segment.start + wrap::column_for_visual_x(&segment_text, x);
        self.document
            .set_cursor(nib_core::Position::new(line, column), extend);
    }

    fn tab_document(&self, index: usize) -> Option<&Document> {
        if index == self.active_tab {
            Some(&self.document)
        } else {
            self.tabs.get(index)?.document.as_ref()
        }
    }

    fn tab_title(&self, index: usize) -> String {
        let Some(document) = self.tab_document(index) else {
            return "未命名".to_string();
        };
        let mut title = document.display_name();
        if document.has_recovery_conflict() {
            title.push_str(" [冲突]");
        }
        title
    }

    fn tab_path(&self, index: usize) -> Option<PathBuf> {
        self.tab_document(index)
            .and_then(Document::path)
            .map(Path::to_path_buf)
    }

    fn tab_dirty(&self, index: usize) -> bool {
        self.tab_document(index)
            .map(Document::is_dirty)
            .unwrap_or(false)
    }

    fn activate_tab(&mut self, index: usize) {
        if index >= self.tabs.len() || index == self.active_tab {
            return;
        }
        self.save_active_pane();
        self.tabs[self.active_tab].fold = std::mem::take(&mut self.fold);
        let Some(target) = self.tabs[index].document.take() else {
            return;
        };
        let previous = std::mem::replace(&mut self.document, target);
        self.tabs[self.active_tab].document = Some(previous);
        self.active_tab = index;
        self.fold = std::mem::take(&mut self.tabs[index].fold);
        self.restore_active_pane();
        self.reset_document_caches(true, true);
        self.follow_cursor_x = false;
        if self.wrap_enabled() || self.fold.any_collapsed() {
            self.wrap_width_cells = self.layout_width_cells();
            if !self.wrap_index.as_ref().is_some_and(|wrap| {
                wrap.revision == self.document.revision()
                    && wrap.width_cells == self.wrap_width_cells
            }) {
                self.wrap_index = None;
                self.model.top_line = self.document.cursor().line;
                self.request_wrap_rebuild();
            }
        }
        self.composition_before = None;
        self.rebind_tsf_for_document();
        self.check_external_change();
        self.refresh_tree();
        self.ensure_active_tab_visible();
        self.save_session();
        self.render();
    }

    fn save_active_pane(&mut self) {
        let Some(tab) = self.tabs.get_mut(self.active_tab) else {
            return;
        };
        let pane_index = tab.active_pane.min(1);
        let view = self.document.view_snapshot();
        let top_line = self.model.top_line;
        let scroll_x = self.model.scroll_x;
        let max_content_px = self.max_content_px;
        let wrap_index = self.wrap_index.take();
        let pane = &mut tab.panes[pane_index];
        pane.top_line = top_line;
        pane.scroll_x = scroll_x;
        pane.max_content_px = max_content_px;
        pane.wrap_index = wrap_index;
        pane.view = view;
    }

    fn restore_active_pane(&mut self) {
        let Some(tab) = self.tabs.get_mut(self.active_tab) else {
            return;
        };
        let pane_index = tab.active_pane.min(1);
        let pane = &mut tab.panes[pane_index];
        self.model.top_line = pane.top_line;
        self.model.scroll_x = pane.scroll_x;
        self.max_content_px = pane.max_content_px;
        self.wrap_index = pane.wrap_index.take();
        self.document.restore_view(&pane.view);
    }

    fn switch_active_pane(&mut self, index: usize) {
        let Some(tab) = self.tabs.get(self.active_tab) else {
            return;
        };
        if tab.split.is_none() || index > 1 || tab.active_pane == index {
            return;
        }
        self.save_active_pane();
        self.tabs[self.active_tab].active_pane = index;
        self.wrap_pending = false;
        self.restore_active_pane();
        self.recenter_tsf_window(true);
        self.render();
    }

    fn split_editor(&mut self, axis: render::SplitAxis) {
        if self.document.is_read_only() {
            self.show_notice(
                "无法分屏",
                "当前只读大文件暂不支持分屏编辑。",
                dialog::Tone::Warning,
            );
            return;
        }
        self.save_active_pane();
        let top_line = self.model.top_line;
        let scroll_x = self.model.scroll_x;
        let max_content_px = self.max_content_px;
        let view = self.document.view_snapshot();
        let tab_index = self.active_tab;
        let active_pane = self.tabs[tab_index].active_pane.min(1);
        let wrap_index = if self.tabs[tab_index].panes[active_pane].wrap {
            self.tabs[tab_index].panes[active_pane].wrap_index.clone()
        } else {
            None
        };
        let tab = &mut self.tabs[tab_index];
        if tab.split.is_some() {
            tab.split = Some(axis);
        } else {
            let wrap = tab.panes[tab.active_pane].wrap;
            tab.panes[1] = PaneState {
                top_line,
                scroll_x,
                max_content_px,
                wrap,
                wrap_index,
                view,
            };
            tab.split = Some(axis);
            tab.active_pane = 1;
        }
        self.wrap_pending = false;
        self.restore_active_pane();
        self.recenter_tsf_window(true);
        self.damage = Damage::Full;
        self.render();
    }

    fn close_split(&mut self) {
        let Some(tab) = self.tabs.get(self.active_tab) else {
            return;
        };
        if tab.split.is_none() {
            return;
        }
        let active = tab.active_pane.min(1);
        self.save_active_pane();
        let top_line = self.model.top_line;
        let scroll_x = self.model.scroll_x;
        let max_content_px = self.max_content_px;
        let view = self.document.view_snapshot();
        self.wrap_index.take();
        let tab = &mut self.tabs[self.active_tab];
        if active == 1 {
            let saved = PaneState {
                top_line,
                scroll_x,
                max_content_px,
                wrap: tab.panes[1].wrap,
                wrap_index: tab.panes[1].wrap_index.take(),
                view,
            };
            tab.panes[0] = saved;
        }
        tab.active_pane = 0;
        tab.split = None;
        self.restore_active_pane();
        self.recenter_tsf_window(true);
        self.damage = Damage::Full;
        self.render();
    }

    fn add_document_tab(&mut self, document: Document) {
        self.welcome = false;
        self.save_active_pane();
        let external_ack = document.disk_stamp();
        let backup_id = self.next_backup_id;
        self.next_backup_id = self.next_backup_id.wrapping_add(1);
        self.tabs.push(TabSlot {
            backup_id,
            panes: [
                PaneState {
                    view: document.view_snapshot(),
                    ..PaneState::default()
                },
                PaneState::default(),
            ],
            active_pane: 0,
            split: None,
            document: Some(document),
            external_ack,
            external_missing_ack: false,
            fold: fold::FoldState::default(),
        });
        self.activate_tab(self.tabs.len() - 1);
    }

    fn refresh_tree(&mut self) {
        let filter = self.tree_filter.to_lowercase();
        let mut rows = Vec::new();
        collect_tree_rows(
            &self.tree_root,
            &self.tree_children,
            &self.tree_expanded,
            &filter,
            0,
            &mut rows,
        );
        self.tree_rows = rows;
    }

    fn ensure_tree_dir(&mut self, path: &Path) {
        if !self.tree_children.contains_key(path) {
            if let Some(entries) = read_tree_dir(path) {
                self.tree_children.insert(path.to_path_buf(), entries);
            }
        }
    }

    fn set_tree_root(&mut self, root: PathBuf) {
        self.tree_root = root;
        self.tree_expanded.clear();
        self.tree_children.clear();
        if let Some(entries) = read_tree_dir(&self.tree_root) {
            self.tree_children.insert(self.tree_root.clone(), entries);
        }
        self.refresh_tree();
    }

    fn cycle_tab(&mut self, delta: isize) {
        let count = self.tabs.len();
        if count <= 1 {
            return;
        }
        let next = (self.active_tab as isize + delta).rem_euclid(count as isize) as usize;
        self.activate_tab(next);
    }

    fn open_path_in_tab(&mut self, path: PathBuf) {
        if let Some(index) = (0..self.tabs.len()).find(|index| {
            self.tab_path(*index)
                .is_some_and(|open| paths_equal(&open, &path))
        }) {
            self.activate_tab(index);
            return;
        }
        match Document::open(&path) {
            Ok(document) => {
                if self.workspace.is_none() {
                    if let Some(parent) = path.parent() {
                        self.set_tree_root(parent.to_path_buf());
                    }
                }
                self.record_recent(&path);
                self.add_document_tab(document);
            }
            Err(error) => self.show_notice("打开失败", &error, dialog::Tone::Warning),
        }
    }

    fn open_paths(&mut self, paths: Vec<PathBuf>) {
        for path in paths {
            if path.is_file() {
                self.open_path_in_tab(path);
            }
        }
    }

    fn record_recent(&mut self, path: &Path) {
        record_recent(&mut self.recent, path);
        {
            let mut shared = self.shared.borrow_mut();
            shared.recent = self.recent.clone();
            shared.epoch = shared.epoch.wrapping_add(1);
        }
        broadcast_shared_change(self.hwnd);
        self.save_session();
    }

    fn session_files(&self) -> (Vec<PathBuf>, usize) {
        let mut files = Vec::new();
        let mut active = 0usize;
        for index in 0..self.tabs.len() {
            if let Some(path) = self.tab_path(index) {
                if index == self.active_tab {
                    active = files.len();
                }
                files.push(path);
            }
        }
        (files, active)
    }

    fn save_session(&self) {
        if !self.session_enabled || !self.session_owner {
            return;
        }
        let (files, active) = self.session_files();
        let session = Session {
            files,
            recent: self.recent.clone(),
            active,
            workspace: self.workspace.clone(),
        };
        if let Err(error) = session.save() {
            eprintln!("save session: {error}");
        }
    }

    fn show_notice(&mut self, title: &str, text: &str, tone: dialog::Tone) {
        self.dialog = Some(dialog::Dialog::notice(title, text, tone));
        self.dialog_hover = None;
        self.dialog_pressed = None;
        self.dialog_tab = None;
        self.damage = Damage::Full;
        self.render();
    }

    fn open_unsaved_dialog(&mut self, next: dialog::UnsavedNext, from: usize) {
        for index in from..self.tabs.len() {
            if !self.tab_dirty(index) {
                continue;
            }
            let title = self.tab_title(index);
            self.dialog_tab = Some(index);
            self.dialog = Some(dialog::Dialog::unsaved(
                "保存更改？",
                format!("“{title}”有未保存的更改。"),
                next,
            ));
            self.dialog_hover = None;
            self.dialog_pressed = None;
            self.damage = Damage::Full;
            self.render();
            return;
        }
        self.finish_dialog_flow(next);
    }

    fn finish_dialog_flow(&mut self, next: dialog::UnsavedNext) {
        match next {
            dialog::UnsavedNext::CloseTab(index) => self.close_tab_now(index),
            dialog::UnsavedNext::CloseBatch { keep } => self.finish_close_batch(keep),
            dialog::UnsavedNext::CloseWindow => {
                self.delete_all_backups();
                self.save_session();
                unsafe {
                    let _ = DestroyWindow(self.hwnd);
                }
            }
            dialog::UnsavedNext::InstallUpdate(prepared) => {
                self.delete_all_backups();
                self.save_session();
                let _ = self.settings.save();
                match updater::launch_prepared_update(&prepared) {
                    Ok(()) => unsafe {
                        let _ = DestroyWindow(self.hwnd);
                    },
                    Err(error) => {
                        self.update_state = UpdateState::Error(error.clone());
                        self.show_notice("更新失败", &error, dialog::Tone::Danger);
                    }
                }
            }
        }
    }

    fn delete_all_backups(&mut self) {
        for index in 0..self.tabs.len() {
            if let Some(document) = self.tab_document(index) {
                let key = Self::backup_key(self.tabs[index].backup_id, document);
                self.delete_backup_for_key(&key);
            }
        }
    }

    fn close_dialog(&mut self) {
        self.dialog = None;
        self.dialog_hover = None;
        self.dialog_pressed = None;
        self.dialog_tab = None;
        self.damage = Damage::Full;
        self.render();
    }

    fn activate_dialog(&mut self, index: usize) {
        let Some(view) = self.dialog.as_ref() else {
            return;
        };
        let Some((intent, response)) = view.activation(index) else {
            return;
        };
        let tab = self.dialog_tab;
        self.dialog = None;
        self.dialog_hover = None;
        self.dialog_pressed = None;
        self.dialog_tab = None;
        self.damage = Damage::Full;
        match intent {
            dialog::Intent::Notice => self.render(),
            dialog::Intent::ReloadExternal(index) => {
                if response == dialog::Response::Accept && index == self.active_tab {
                    match self.document.reload_from_disk() {
                        Ok(()) => {
                            self.reset_document_caches(false, false);
                            self.model.top_line = 0;
                            self.model.scroll_x = 0.0;
                            self.max_content_px = 0.0;
                            self.follow_cursor_x = false;
                            self.rebind_tsf_for_document();
                        }
                        Err(error) => {
                            self.show_notice("重新加载失败", &error, dialog::Tone::Danger);
                            return;
                        }
                    }
                }
                self.render();
            }
            dialog::Intent::InstallUpdate(prepared) => {
                if response == dialog::Response::Accept {
                    self.open_unsaved_dialog(dialog::UnsavedNext::InstallUpdate(prepared), 0);
                } else {
                    self.render();
                }
            }
            dialog::Intent::Encoding(action) => {
                if response == dialog::Response::Accept {
                    match action {
                        dialog::EncodingAction::Reopen(encoding) => {
                            self.perform_encoding_reopen(encoding)
                        }
                        dialog::EncodingAction::Save {
                            path,
                            encoding,
                            line_ending,
                            allow_lossy,
                        } => self.perform_encoding_save(path, encoding, line_ending, allow_lossy),
                    }
                } else {
                    self.sync_tsf_focus();
                    self.render();
                }
            }
            dialog::Intent::ReplaceInFiles { generation } => {
                if response == dialog::Response::Accept {
                    self.confirm_project_replace(generation);
                } else {
                    self.render();
                }
            }
            dialog::Intent::Unsaved(next) => {
                let resume = tab.map(|index| index + 1).unwrap_or(0);
                match response {
                    dialog::Response::Cancel => self.render(),
                    dialog::Response::Accept | dialog::Response::Decline => {
                        if response == dialog::Response::Accept {
                            if let Some(index) = tab {
                                if index != self.active_tab {
                                    self.activate_tab(index);
                                }
                                if !self.save_document(false) {
                                    self.render();
                                    return;
                                }
                            }
                        }
                        match &next {
                            dialog::UnsavedNext::CloseTab(index) => self.close_tab_now(*index),
                            dialog::UnsavedNext::CloseBatch { keep } => {
                                if let Some(index) = tab {
                                    self.close_tab_now(index);
                                    let keep =
                                        keep.map(
                                            |target| {
                                                if index < target {
                                                    target - 1
                                                } else {
                                                    target
                                                }
                                            },
                                        );
                                    self.close_tabs_except(keep);
                                } else {
                                    self.finish_close_batch(*keep);
                                }
                            }
                            _ => self.open_unsaved_dialog(next, resume),
                        }
                    }
                }
            }
        }
    }

    fn dialog_layout(&mut self) -> Option<dialog::Layout> {
        let dialog = self.dialog.as_ref()?;
        let width = self.target_size.0 as f32 / self.scale.max(0.1);
        let height = self.target_size.1 as f32 / self.scale.max(0.1);
        Some(self.renderer.dialog_layout(width, height, dialog))
    }

    fn move_dialog_selection(&mut self, delta: isize) {
        let Some(dialog) = self.dialog.as_mut() else {
            return;
        };
        dialog.move_selection(delta);
        self.damage = Damage::Full;
        self.render();
    }

    fn dialog_key(&mut self, key: u32) -> bool {
        if self.dialog.is_none() {
            return false;
        }
        let shift = unsafe { GetKeyState(VK_SHIFT.0 as i32) < 0 };
        match key {
            0x1B => {
                let cancel = self.dialog.as_ref().and_then(|dialog| {
                    dialog
                        .buttons
                        .iter()
                        .position(|button| button.response == dialog::Response::Cancel)
                });
                match cancel {
                    Some(index) => self.activate_dialog(index),
                    None => self.close_dialog(),
                }
            }
            0x0D | 0x20 => {
                let selected = self
                    .dialog
                    .as_ref()
                    .map(dialog::Dialog::selected)
                    .unwrap_or(0);
                self.activate_dialog(selected);
            }
            0x25 | 0x26 => self.move_dialog_selection(-1),
            0x27 | 0x28 => self.move_dialog_selection(1),
            0x09 => {
                if shift {
                    self.move_dialog_selection(-1);
                } else {
                    self.move_dialog_selection(1);
                }
            }
            _ => {}
        }
        true
    }

    fn close_tab(&mut self, index: usize) {
        if index >= self.tabs.len() {
            return;
        }
        if self.tab_dirty(index) {
            self.open_unsaved_dialog(dialog::UnsavedNext::CloseTab(index), index);
            return;
        }
        self.close_tab_now(index);
    }

    fn close_tab_now(&mut self, index: usize) {
        if index >= self.tabs.len() {
            return;
        }
        if let Some(path) = self.tab_path(index) {
            remember_closed_tab(&mut self.closed_tabs, path);
        }
        if let Some(document) = self.tab_document(index) {
            let key = Self::backup_key(self.tabs[index].backup_id, document);
            self.delete_backup_for_key(&key);
        }
        if self.tabs.len() == 1 {
            self.document = Document::new();
            self.welcome = true;
            let backup_id = self.next_backup_id;
            self.next_backup_id = self.next_backup_id.wrapping_add(1);
            self.tabs[0] = TabSlot {
                document: None,
                backup_id,
                panes: [PaneState::default(), PaneState::default()],
                active_pane: 0,
                split: None,
                external_ack: None,
                external_missing_ack: false,
                fold: fold::FoldState::default(),
            };
            self.active_tab = 0;
            self.reset_document_caches(false, false);
            self.model.top_line = 0;
            self.model.scroll_x = 0.0;
            self.max_content_px = 0.0;
            self.follow_cursor_x = false;
            self.composition_before = None;
            self.rebind_tsf_for_document();
            self.tab_scroll = 0.0;
            self.save_session();
            self.render();
            return;
        }
        if index == self.active_tab {
            self.tabs.remove(index);
            let next = index.min(self.tabs.len() - 1);
            let Some(document) = self.tabs[next].document.take() else {
                return;
            };
            self.document = document;
            self.active_tab = next;
            self.restore_active_pane();
            self.fold = std::mem::take(&mut self.tabs[next].fold);
            self.reset_document_caches(true, true);
            self.follow_cursor_x = false;
            self.composition_before = None;
            self.rebind_tsf_for_document();
        } else {
            self.tabs.remove(index);
            if index < self.active_tab {
                self.active_tab -= 1;
            }
        }
        self.save_session();
        self.ensure_active_tab_visible();
        self.render();
    }

    fn open_folder(&mut self) {
        let Some(path) = pick_folder(self.hwnd) else {
            return;
        };
        self.workspace = Some(path.clone());
        self.set_tree_root(path);
        self.sidebar_visible = true;
        self.save_session();
        self.render();
    }

    fn reopen_closed_tab(&mut self) {
        while let Some(path) = self.closed_tabs.pop() {
            if path.is_file() {
                self.open_path_in_tab(path);
                return;
            }
        }
    }

    fn save_all_documents(&mut self) {
        let targets: Vec<usize> = (0..self.tabs.len())
            .filter(|index| self.tab_dirty(*index))
            .collect();
        let mut failures = 0usize;
        for index in targets {
            self.activate_tab(index);
            if !self.save_document(false) {
                failures += 1;
            }
        }
        self.save_session();
        if failures > 0 {
            self.show_notice(
                "全部保存",
                &format!("{failures} 个文件未能保存，请检查磁盘权限或文件状态。"),
                dialog::Tone::Warning,
            );
        } else {
            self.render();
        }
    }

    fn close_tabs_except(&mut self, keep: Option<usize>) {
        let dirty =
            (0..self.tabs.len()).find(|index| Some(*index) != keep && self.tab_dirty(*index));
        if let Some(index) = dirty {
            let title = self.tab_title(index);
            self.dialog_tab = Some(index);
            self.dialog = Some(dialog::Dialog::unsaved(
                "保存更改？",
                format!("“{title}”有未保存的更改。"),
                dialog::UnsavedNext::CloseBatch { keep },
            ));
            self.dialog_hover = None;
            self.dialog_pressed = None;
            self.damage = Damage::Full;
            self.render();
            return;
        }
        self.finish_close_batch(keep);
    }

    fn finish_close_batch(&mut self, keep: Option<usize>) {
        let mut keep = keep;
        for index in (0..self.tabs.len()).rev() {
            if Some(index) == keep {
                continue;
            }
            self.close_tab_now(index);
            if let Some(target) = keep {
                if index < target {
                    keep = Some(target - 1);
                }
            }
        }
        self.ensure_active_tab_visible();
        self.render();
    }

    fn move_tab(&mut self, from: usize, to: usize) {
        if from >= self.tabs.len() || to >= self.tabs.len() || from == to {
            return;
        }
        let slot = self.tabs.remove(from);
        let to = to.min(self.tabs.len());
        self.tabs.insert(to, slot);
        self.active_tab =
            moved_tab_active(from, to, self.active_tab).min(self.tabs.len().saturating_sub(1));
        self.save_session();
        self.ensure_active_tab_visible();
        self.render();
    }

    fn tab_insert_index_at(&self, x: f32) -> usize {
        let count = self.tabs.len();
        if count == 0 {
            return 0;
        }
        let width = self.target_size.0 as f32 / self.scale;
        let (strip_left, strip_right) = render::tab_strip_bounds(width);
        let tab_w = render::tab_width(strip_right - strip_left, count);
        tab_insert_index_at_position(x, count, tab_w, 4.0, strip_left - self.tab_scroll)
    }

    fn finish_tab_drag(&mut self) {
        let Some((from, _, moved)) = self.tab_drag.take() else {
            return;
        };
        unsafe {
            let _ = ReleaseCapture();
        }
        if moved {
            let mut point = POINT::default();
            unsafe {
                let _ = GetCursorPos(&mut point);
                let _ = ScreenToClient(self.hwnd, &mut point);
            }
            let x = point.x as f32 / self.scale;
            let target = self.tab_insert_index_at(x);
            let destination = if target > from { target - 1 } else { target };
            self.move_tab(from, destination);
        }
        self.damage = Damage::Full;
        self.render();
    }

    fn ensure_active_tab_visible(&mut self) {
        let width = self.target_size.0 as f32 / self.scale;
        let count = self.tabs.len();
        if count == 0 {
            self.tab_scroll = 0.0;
            return;
        }
        let (strip_left, strip_right) = render::tab_strip_bounds(width);
        let viewport = (strip_right - strip_left).max(0.0);
        let tab_w = render::tab_width(viewport, count);
        let gap = 4.0;
        let total = count as f32 * (tab_w + gap) - gap;
        let max_scroll = (total - viewport).max(0.0);
        let left = self.active_tab as f32 * (tab_w + gap);
        let right = left + tab_w;
        if left < self.tab_scroll {
            self.tab_scroll = left;
        } else if right > self.tab_scroll + viewport {
            self.tab_scroll = right - viewport;
        }
        self.tab_scroll = self.tab_scroll.clamp(0.0, max_scroll);
    }

    fn check_external_change(&mut self) {
        if self.dialog.is_some() {
            return;
        }
        let Some(path) = self.document.path().map(Path::to_path_buf) else {
            return;
        };
        if !self.document.disk_changed() {
            return;
        }
        let current = self.document.current_disk_stamp();
        let slot = &self.tabs[self.active_tab];
        let acknowledged =
            slot.external_ack == current && (current.is_some() || slot.external_missing_ack);
        if acknowledged {
            return;
        }
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.display().to_string());
        if self.document.is_dirty() {
            self.show_notice(
                "磁盘上的文件已被外部修改",
                &format!("“{name}”在 Nib 外被修改或删除。继续编辑并在之后保存会覆盖磁盘内容。"),
                dialog::Tone::Warning,
            );
        } else if current.is_none() {
            self.show_notice(
                "文件已被删除",
                &format!("“{name}”已不在磁盘上。当前缓冲区仍保留。"),
                dialog::Tone::Warning,
            );
        } else {
            self.dialog = Some(dialog::Dialog::confirm(
                "文件已在磁盘上更改",
                format!("“{name}”已在磁盘上被修改，是否重新加载？"),
                dialog::Tone::Warning,
                "重新加载",
                dialog::Intent::ReloadExternal(self.active_tab),
            ));
            self.dialog_hover = None;
            self.dialog_pressed = None;
            self.dialog_tab = None;
            self.damage = Damage::Full;
        }
        let current = self.document.current_disk_stamp();
        self.tabs[self.active_tab].external_ack = current;
        self.tabs[self.active_tab].external_missing_ack = current.is_none();
        self.render();
    }

    fn sync_model(&mut self) {
        if self.params.probe == Probe::Virtual {
            return;
        }
        self.drain_overlay_edits();
        let tsf_snapshot = self.state.as_ref().and_then(|state| {
            let mut state = state.borrow_mut();
            if state.revision == self.last_tsf_revision {
                return None;
            }
            Some((
                state.revision,
                std::mem::take(&mut state.pending_edits),
                state.composition,
                state.selection,
            ))
        });
        if let Some((revision, edits, composition, selection)) = tsf_snapshot {
            let composition_active = composition.is_some();
            if composition_active && self.composition_before.is_none() {
                self.composition_before = self.document.take_last_external_edit().or_else(|| {
                    Some((
                        self.document.text(),
                        self.document.cursor(),
                        self.document.anchor_position(),
                    ))
                });
            }
            if apply_tsf_edits(&mut self.document, edits, selection, !composition_active) {
                self.welcome = false;
            }
            if !composition_active {
                if let Some((before_text, before_cursor, before_anchor)) =
                    self.composition_before.take()
                {
                    self.document
                        .push_external_edit(before_text, before_cursor, before_anchor);
                }
            }
            self.last_tsf_revision = revision;
        }
        let tsf_start = Instant::now();
        self.recenter_tsf_window(false);
        if self.tsf_ms.len() < 1000 {
            self.tsf_ms.push(tsf_start.elapsed().as_secs_f64() * 1000.0);
        }

        let cursor = self.document.cursor();
        if self.fold.auto_expand(cursor.line) {
            self.sync_fold_layout();
        }
        let visible_rows = self.visible_rows();
        let wrap_active = self.wrap_active();
        let line_count = self.document.line_count();
        let cursor_row = if wrap_active {
            self.wrap_cursor_row()
        } else {
            self.wrap_index
                .as_ref()
                .map(|index| index.row_for_line(cursor.line))
                .unwrap_or(cursor.line)
        };
        let total_rows = self
            .wrap_index
            .as_ref()
            .map(WrapIndex::total_rows)
            .unwrap_or(line_count);
        self.model.top_line = compute_top_line_with_scrolloff(
            self.model.top_line,
            cursor_row,
            visible_rows,
            total_rows,
            render::SCROLLOFF_ROWS,
        );
        let mut logical_lines = Vec::with_capacity(visible_rows);
        let mut segment_starts = Vec::with_capacity(visible_rows);
        let mut segment_last = Vec::with_capacity(visible_rows);
        let lines: Vec<String> = if let Some(index) = &self.wrap_index {
            let mut lines = Vec::with_capacity(visible_rows);
            let total = index.total_rows();
            let mut row_global = self.model.top_line.min(total.saturating_sub(1));
            let mut row = 0usize;
            while row < visible_rows && row_global < total {
                let start_row = row_global;
                let line = index.line_for_row(row_global);
                if index.is_hidden(line) {
                    row_global += 1;
                    continue;
                }
                let text = self.document.line_text(line);
                let segments = if wrap_active {
                    wrap::segments_for_line(&text, index.width_cells)
                } else {
                    vec![wrap::WrapSegment {
                        start: 0,
                        end: text.chars().count(),
                    }]
                };
                let skip = row_global.saturating_sub(index.row_for_line(line));
                for (segment_index, segment) in segments.iter().enumerate().skip(skip) {
                    let content = line_segment_text(&text, segment.start, segment.end);
                    lines.push(content);
                    logical_lines.push(line);
                    segment_starts.push(segment.start);
                    segment_last.push(segment_index + 1 == segments.len());
                    row += 1;
                    row_global += 1;
                    if row >= visible_rows {
                        break;
                    }
                }
                if row_global == start_row {
                    row_global += 1;
                }
            }
            lines
        } else {
            (0..visible_rows)
                .map(|row| {
                    let line = self.model.top_line + row;
                    if line < line_count {
                        self.document.line_text(line)
                    } else {
                        String::new()
                    }
                })
                .collect()
        };
        if self.wrap_index.is_none() {
            logical_lines = (0..lines.len())
                .map(|row| {
                    let line = self.model.top_line + row;
                    if line < line_count {
                        line
                    } else {
                        usize::MAX
                    }
                })
                .collect();
            segment_starts = vec![0; lines.len()];
            segment_last = vec![true; lines.len()];
        }
        let mut lines = lines;
        while lines.len() < visible_rows {
            lines.push(String::new());
            logical_lines.push(usize::MAX);
            segment_starts.push(0);
            segment_last.push(true);
        }
        let viewport_w = self.editor_code_width();
        let visible_max_line_px = lines
            .iter()
            .map(|line| {
                let units: f32 = line.chars().map(tsf::char_width_units).sum();
                units * self.mono_advance
            })
            .fold(0.0f32, f32::max);
        let cursor_line_text = self.document.cursor_line_text();
        let cursor_px = cursor_line_text
            .chars()
            .take(cursor.column)
            .map(tsf::char_width_units)
            .sum::<f32>()
            * self.mono_advance;
        let follow_x = std::mem::take(&mut self.follow_cursor_x);
        let (scroll_x, max_scroll_x, next_max_content_px) = if wrap_active {
            (0.0, 0.0, 0.0)
        } else {
            compute_horizontal_scroll(
                self.model.scroll_x,
                self.max_content_px,
                visible_max_line_px,
                cursor_px,
                viewport_w,
                self.mono_advance,
                follow_x,
                self.hscrollbar_dragging,
            )
        };
        self.model.scroll_x = scroll_x;
        self.model.max_scroll_x = max_scroll_x;
        self.max_content_px = next_max_content_px;
        self.model.hscrollbar_hover = self.hscrollbar_hover || self.hscrollbar_dragging;
        let selection = self
            .document
            .selection()
            .map(|(start, end)| ((start.line, start.column), (end.line, end.column)));
        let composition = self.state.as_ref().and_then(|state| {
            let (start, end) = state.borrow().composition?;
            let start = self
                .document
                .position_for_utf16_offset(start.max(0) as usize)?;
            let end = self
                .document
                .position_for_utf16_offset(end.max(0) as usize)?;
            if start.line == cursor.line && end.line == cursor.line {
                Some((start.column, end.column))
            } else {
                None
            }
        });
        self.model.active_line = Some(cursor.line);
        self.model.active_text = self.document.cursor_line_text();
        self.model.composition = None;
        self.model.tabs = (0..self.tabs.len())
            .map(|index| TabView {
                title: self.tab_title(index),
                dirty: self.tab_dirty(index),
                active: index == self.active_tab,
            })
            .collect();
        self.model.hover_tab = self.hover_tab;
        self.model.hover_tab_close = self.hover_tab_close;
        self.model.tab_scroll = self.tab_scroll;
        self.model.title_hover = self.title_hover;
        self.model.title_pressed = self.title_pressed;
        self.model.status_hover = self.status_hover;
        self.model.ui_hover = self.ui_hover;
        self.model.ui_pressed = self.ui_pressed;
        self.model.settings_hover = self.settings_hover;
        self.model.settings_pressed = self.settings_pressed;
        if self.settings_open {
            let (_, max_scroll) = self.settings_shortcut_viewport();
            self.settings_scroll = self.settings_scroll.clamp(0.0, max_scroll);
        }
        self.model.settings_scroll = self.settings_scroll;
        self.model.dialog = self.dialog.as_ref().map(|dialog| render::DialogView {
            dialog: dialog.clone(),
            hover: self.dialog_hover,
            pressed: self.dialog_pressed,
        });
        self.model.update_badge = self.update_badge_text();
        self.model.bracket_match = self
            .document
            .bracket_pair()
            .map(|(start, end)| ((start.line, start.column), (end.line, end.column)));
        self.model.column_selection = self.column_selection();
        self.model.recent_files = self
            .recent
            .iter()
            .map(|path| {
                path.file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_else(|| path.display().to_string())
            })
            .collect();
        let mut syntax = if self.syntax_language.is_some() {
            (0..visible_rows)
                .map(|row| {
                    let line = logical_lines.get(row).copied().unwrap_or(usize::MAX);
                    if line == usize::MAX {
                        Vec::new()
                    } else {
                        self.syntax_lines.get(&line).cloned().unwrap_or_default()
                    }
                })
                .collect()
        } else if let Some(udl) = &self.udl_language {
            let lexed = self.udl_spans_for_visible(udl, &logical_lines);
            (0..visible_rows)
                .map(|row| {
                    let line = logical_lines.get(row).copied().unwrap_or(usize::MAX);
                    if line == usize::MAX {
                        Vec::new()
                    } else {
                        lexed.get(&line).cloned().unwrap_or_default()
                    }
                })
                .collect()
        } else {
            vec![Vec::new(); visible_rows]
        };
        let keyword_hits = self.apply_keyword_highlights(&mut syntax, &logical_lines);
        let fold_markers = if self.fold.ranges.is_empty() {
            HashMap::new()
        } else {
            let mut visible = logical_lines.clone();
            visible.sort_unstable();
            visible.dedup();
            visible
                .into_iter()
                .filter(|line| *line != usize::MAX)
                .filter(|line| self.fold.range_starting_at(*line).is_some())
                .map(|line| (line, self.fold.is_collapsed(line)))
                .collect::<HashMap<_, _>>()
        };
        let active_view = DocumentView {
            title: self.document.display_name(),
            lines,
            total_lines: self.document.line_count(),
            total_rows: if self.wrap_index.is_some() {
                self.wrap_index
                    .as_ref()
                    .map(WrapIndex::total_rows)
                    .unwrap_or_else(|| self.document.line_count())
            } else {
                self.document.line_count()
            },
            logical_lines,
            segment_starts,
            segment_last,
            welcome: self.welcome
                && self.document.path().is_none()
                && self.document.line_count() == 1
                && self.document.line_text(0).is_empty(),
            cursor: (cursor.line, cursor.column),
            selection,
            composition,
            selection_len: self.document.selection_text().chars().count(),
            status_items: {
                let detection = self.document.encoding_detection();
                let eol = if detection.mixed_line_endings {
                    format!("{} 混合", detection.line_ending.label())
                } else {
                    detection.line_ending.label().to_string()
                };
                let mut items = vec![
                    self.syntax_language
                        .map(LanguageId::label)
                        .or_else(|| {
                            self.udl_language
                                .as_ref()
                                .map(|language| language.name.as_str())
                        })
                        .unwrap_or("Plain Text")
                        .to_string(),
                    self.document.encoding().label().to_string(),
                    eol,
                    format_file_size(self.document.byte_len()),
                    format!("wrap={}", if self.wrap_enabled() { "on" } else { "off" }),
                ];
                if self.document.is_read_only() {
                    items.push("只读".to_string());
                }
                if keyword_hits > 0 {
                    items.push(format!("高亮 {keyword_hits}"));
                }
                items
            },
            find_query: if self.goto_mode {
                format!("转到行 {}", self.goto_text)
            } else {
                self.find_query.clone()
            },
            find_query_focus: self.model.find_open
                && self.find_focus
                && (self.goto_mode || self.find_field == FindField::Query),
            find_count: self.find_count.clone(),
            replace_text: self.replace_text.clone(),
            find_replace: self.find_replace_mode,
            find_case: self.find_options.case_sensitive,
            find_word: self.find_options.whole_word,
            find_regex: self.find_options.regex,
            find_replace_focus: self.model.find_open
                && self.find_focus
                && !self.goto_mode
                && self.find_replace_mode
                && self.find_field == FindField::Replace,
            find_composition: if self.model.find_open && self.find_focus && !self.goto_mode {
                self.overlay_composition
            } else {
                None
            },
            extra_cursors: self
                .document
                .extra_cursors()
                .iter()
                .map(|cursor| (cursor.cursor.line, cursor.cursor.column))
                .collect(),
            syntax,
            fold_markers,
        };
        self.model.split = self.tabs.get(self.active_tab).and_then(|tab| {
            let axis = tab.split?;
            let active = tab.active_pane.min(1);
            let make = |index: usize| {
                let document = if index == active {
                    active_view.clone()
                } else {
                    self.inactive_pane_view(&active_view, &tab.panes[index], index)
                };
                self.split_pane_view(document, &tab.panes[index], index == active)
            };
            Some(render::SplitView {
                axis,
                active,
                panes: [make(0), make(1)],
            })
        });
        self.model.document = Some(active_view);
        self.model.font_size = self.font_size;
        self.model.line_width = self.line_width;
        self.model.sidebar_width = self.sidebar_width;
        self.model.sidebar_visible = self.sidebar_visible;
        self.model.tree_filter = self.tree_filter.clone();
        self.model.find_hover = self.find_hover;
        self.model.find_pressed = self.find_pressed;
        self.model.tree_filter_focus = self.tree_filter_focus;
        self.model.scrollbar_hover = self.scrollbar_hover;
        self.model.maximized =
            self.maximize_restore.is_some() || unsafe { IsZoomed(self.hwnd).as_bool() };
        let active_path = self.document.path().map(Path::to_path_buf);
        self.model.tree_entries = self
            .tree_rows
            .iter()
            .map(|row| TreeEntryView {
                name: row.name.clone(),
                directory: row.directory,
                depth: row.depth,
                expanded: row.expanded,
                active: active_path
                    .as_deref()
                    .is_some_and(|active| paths_equal(active, &row.path)),
            })
            .collect();
        let viewport_height = self.target_size.1 as f32 / self.scale.max(0.1);
        let project_search = self.project_search.as_ref().map(|state| {
            let layout = render::project_search_layout(
                ACTIVITY_WIDTH,
                self.sidebar_width,
                TITLE_HEIGHT,
                viewport_height - STATUS_HEIGHT,
                state.replace_mode,
            );
            let visible = layout.visible_rows;
            let first = if visible > 0 && state.selected >= visible {
                state.selected + 1 - visible
            } else {
                0
            };
            let rows = state
                .results
                .iter()
                .enumerate()
                .skip(first)
                .take(visible)
                .map(|(index, found)| {
                    let path = found
                        .path
                        .strip_prefix(&state.root)
                        .unwrap_or(&found.path)
                        .to_string_lossy()
                        .replace('\\', "/");
                    let preview = state
                        .files
                        .get(&found.path)
                        .map(|file| {
                            format!(
                                "{} · {} · {}",
                                file.encoding.label(),
                                file.line_ending.label(),
                                found.preview
                            )
                        })
                        .unwrap_or_else(|| found.preview.clone());
                    render::ProjectSearchRowView {
                        index,
                        path,
                        location: format!("{}:{}", found.line, found.column),
                        preview,
                    }
                })
                .collect();
            render::ProjectSearchView {
                query: state.query.clone(),
                replacement: state.replacement.clone(),
                include: state.include.clone(),
                exclude: state.exclude.clone(),
                replace_mode: state.replace_mode,
                focus: match state.focus {
                    ProjectSearchField::Query => render::ProjectSearchFocus::Query,
                    ProjectSearchField::Replace => render::ProjectSearchFocus::Replace,
                    ProjectSearchField::Include => render::ProjectSearchFocus::Include,
                    ProjectSearchField::Exclude => render::ProjectSearchFocus::Exclude,
                },
                selected: state.selected,
                rows,
                status: state.status.clone(),
                running: state.running,
                error: state.error.clone(),
                can_replace: state.replace_mode
                    && !state.results.is_empty()
                    && !state.running
                    && !state.replacing,
            }
        });
        self.model.project_search = project_search;
        if self.command_open {
            let items = self.command_items();
            if !items.is_empty() {
                self.command_selected = self.command_selected.min(items.len() - 1);
            } else {
                self.command_selected = 0;
            }
            self.model.command_palette = Some(CommandPaletteView {
                query: self.command_query.clone(),
                items,
                selected: self.command_selected,
            });
        } else {
            self.model.command_palette = None;
        }
        if self.completion_open {
            self.update_completion_layout();
            let (x, y, width, height) = self.completion_rect;
            self.model.completion = Some(render::CompletionView {
                x,
                y,
                width,
                height,
                row_height: 22.0,
                items: self.completion_items.clone(),
                selected: self.completion_selected,
            });
        } else {
            self.model.completion = None;
        }
        if self.settings_open {
            let value = |index: usize| {
                if index == 0 {
                    if self.settings.dark {
                        "暗色".to_string()
                    } else {
                        "浅色".to_string()
                    }
                } else if index == 1 {
                    format!("{:.0} px", self.settings.font_size)
                } else if index == 2 {
                    format!("{} 列", self.settings.line_width)
                } else {
                    let action = Action::ALL[index - 3];
                    self.settings.chord(action).to_string()
                }
            };
            let mut rows = Vec::with_capacity(3 + settings::ACTION_COUNT);
            rows.push(SettingsRowView {
                label: "主题".to_string(),
                value: value(0),
                selected: self.settings_selected == 0,
                capturing: false,
            });
            rows.push(SettingsRowView {
                label: "编辑器字号".to_string(),
                value: value(1),
                selected: self.settings_selected == 1,
                capturing: false,
            });
            rows.push(SettingsRowView {
                label: "行宽参考线".to_string(),
                value: value(2),
                selected: self.settings_selected == 2,
                capturing: false,
            });
            for (slot, action) in Action::ALL.into_iter().enumerate() {
                let index = slot + 3;
                rows.push(SettingsRowView {
                    label: action.label().to_string(),
                    value: value(index),
                    selected: self.settings_selected == index,
                    capturing: self.shortcut_capture == Some(action),
                });
            }
            self.model.settings_page = Some(SettingsView {
                rows,
                update: self.update_settings_view(),
                keyword_summary: self.keywords.summary(),
                keyword_error: self.keywords.error().is_some(),
            });
        } else {
            self.model.settings_page = None;
        }
        if self.model.mode == Mode::Shell || self.model.mode == Mode::Ime {
            self.line_fetches += visible_rows.min(self.document.line_count());
        }
    }

    fn lose_window_focus(&mut self) {
        self.window_focused = false;
        self.sync_tsf_focus();
        for state in [&self.state, &self.overlay_state].into_iter().flatten() {
            let mut state = state.borrow_mut();
            if state.composition.take().is_some() {
                state.revision += 1;
            }
        }
        self.overlay_composition = None;
        // Focus loss can arrive while Windows is tearing down the render target.
        unsafe {
            let _ = InvalidateRect(Some(self.hwnd), None, false);
        }
    }

    fn ensure_target(&mut self) -> Result<(), Box<dyn Error>> {
        let mut client = RECT::default();
        unsafe { GetClientRect(self.hwnd, &mut client)? };
        let width = client.right.max(0) as u32;
        let height = client.bottom.max(0) as u32;
        if width == 0 || height == 0 {
            return Ok(());
        }
        let scale = unsafe { GetDpiForWindow(self.hwnd) } as f32 / 96.0;
        if self.params.render_dc {
            if self.dc_surface.is_none()
                || self.target_size != (width, height)
                || (self.target_scale - scale).abs() > 0.001
            {
                self.renderer.release_target_resources();
                self.dc_surface = Some(DcSurface::new(
                    &self.factory,
                    &self.renderer,
                    self.hwnd,
                    width,
                    height,
                    scale,
                )?);
                self.target = None;
                self.target_size = (width, height);
                self.target_scale = scale;
            }
        } else if self.target.is_none()
            || self.target_size != (width, height)
            || (self.target_scale - scale).abs() > 0.001
        {
            self.renderer.release_target_resources();
            self.target = Some(self.renderer.create_hwnd_target(
                &self.factory,
                self.hwnd,
                width,
                height,
                scale,
                self.params.render_software,
            )?);
            self.dc_surface = None;
            self.target_size = (width, height);
            self.target_scale = scale;
        }
        self.scale = scale;
        Ok(())
    }

    fn update_overlay_geometry(&self) {
        if self.desired_tsf_focus() != tsf::TsfFocus::Overlay {
            return;
        }
        let Some(state) = &self.overlay_state else {
            return;
        };
        let scale = self.scale.max(0.1);
        let width = self.target_size.0 as f32 / scale;
        let height = self.target_size.1 as f32 / scale;
        let ((x, y, w, h), font_size) = if self.command_open {
            let layout = self.command_layout(width, height);
            (
                (
                    layout.x + 36.0,
                    layout.y,
                    layout.width - 60.0,
                    layout.query_height,
                ),
                13.0,
            )
        } else if let Some(search) = &self.project_search {
            let layout = render::project_search_layout(
                ACTIVITY_WIDTH,
                self.sidebar_width,
                TITLE_HEIGHT,
                height - STATUS_HEIGHT,
                search.replace_mode,
            );
            let (x, y, w, h) = match search.focus {
                ProjectSearchField::Query => layout.query,
                ProjectSearchField::Replace => layout.replace.unwrap_or(layout.query),
                ProjectSearchField::Include => layout.include,
                ProjectSearchField::Exclude => layout.exclude,
            };
            ((x + 8.0, y, w - 16.0, h), 11.0)
        } else if self.tree_filter_focus {
            (
                (
                    ACTIVITY_WIDTH + 35.0,
                    render::SIDEBAR_FILTER_Y,
                    self.sidebar_width - 68.0,
                    render::SIDEBAR_FILTER_H,
                ),
                11.5,
            )
        } else {
            let layout = self.renderer.find_bar_layout(width, self.find_replace_mode);
            let input = if self.find_field == FindField::Replace {
                layout.replace_input.unwrap_or(layout.query_input)
            } else {
                layout.query_input
            };
            (input, 12.0)
        };
        let mut origin = POINT {
            x: (x * scale).round() as i32,
            y: (y * scale).round() as i32,
        };
        unsafe {
            let _ = ClientToScreen(self.hwnd, &mut origin);
        }
        let mut state = state.borrow_mut();
        state.screen_origin = (origin.x, origin.y);
        state.line_height = (h * scale).round().max(1.0) as i32;
        // doc_to_screen advances from the text origin in half-width and full-width cells.
        state.advance = font_size * 0.5 * scale;
        state.screen_ext = RECT {
            left: origin.x,
            top: origin.y,
            right: origin.x + (w * scale).round().max(1.0) as i32,
            bottom: origin.y + state.line_height,
        };
    }

    fn update_text_geometry(&mut self) {
        self.update_overlay_geometry();
        let Some(state) = &self.state else {
            return;
        };
        let scale = self.scale;
        let cursor = self.document.cursor();
        let wrap_active = self.wrap_active();
        let row = if wrap_active {
            self.wrap_cursor_row().saturating_sub(self.model.top_line)
        } else {
            cursor.line.saturating_sub(self.model.top_line)
        };
        let rect = self.active_editor_rect();
        let logical_x =
            rect.left + self.gutter_width() + render::EDITOR_CODE_GAP - self.model.scroll_x;
        let logical_y = rect.top + render::EDITOR_PAD_TOP + row as f32 * self.line_height;
        let mut origin = POINT {
            x: (logical_x * scale).round() as i32,
            y: (logical_y * scale).round() as i32,
        };
        unsafe {
            let _ = ClientToScreen(self.hwnd, &mut origin);
        }
        let mut editor_left = POINT {
            x: (rect.left * scale).round() as i32,
            y: (rect.top * scale).round() as i32,
        };
        let mut editor_right = POINT {
            x: (rect.right * scale).round() as i32,
            y: (rect.bottom * scale).round() as i32,
        };
        unsafe {
            let _ = ClientToScreen(self.hwnd, &mut editor_left);
            let _ = ClientToScreen(self.hwnd, &mut editor_right);
        }
        let mut state = state.borrow_mut();
        state.screen_origin = (origin.x, origin.y);
        state.line_height = (self.line_height * scale).round() as i32;
        state.advance = self.mono_advance * scale;
        state.caret_line = cursor.line;
        state.screen_ext = RECT {
            left: editor_left.x,
            top: editor_left.y,
            right: editor_right.x,
            bottom: editor_right.y,
        };
    }

    fn reset_syntax(&mut self) {
        self.syntax_lines.clear();
        self.syntax_language = None;
        self.syntax_revision = None;
        self.syntax_visible = None;
        self.syntax_in_flight = None;
        self.syntax_parse_ms = 0.0;
        self.syntax_reuse_tree = false;
        self.syntax_spans = 0;
        self.syntax_text = None;
    }

    fn reset_document_caches(&mut self, keep_fold: bool, keep_layout: bool) {
        self.prepare_overlay_switch();
        self.reset_syntax();
        self.udl_path = None;
        self.udl_language = None;
        if !keep_layout {
            self.wrap_index = None;
        }
        self.wrap_pending = false;
        self.fold_language = None;
        self.fold_requested_revision = 0;
        self.fold_layout_serial = u64::MAX;
        if !keep_fold {
            self.fold = fold::FoldState::default();
        }
        self.word_index = None;
        self.close_word_completion();
        self.completion_requested_revision = None;
        self.completion_scheduled_revision = 0;
        self.completion_in_flight = false;
        self.find_hover = None;
        self.find_pressed = None;
        self.model.find_open = false;
        self.find_focus = false;
        self.goto_mode = false;
        self.reset_find_state();
    }

    fn current_language(&self) -> Option<LanguageId> {
        if self.document.byte_len() > SYNTAX_TEXT_LIMIT_BYTES {
            return None;
        }
        self.document.path().and_then(nib_syntax::detect)
    }

    fn update_udl_language(&mut self) {
        let path = self.document.path().map(Path::to_path_buf);
        if path == self.udl_path {
            return;
        }
        self.udl_path = path.clone();
        self.udl_language = None;
        let Some(path) = path else {
            return;
        };
        if self.first_frame_instant.is_none() || nib_syntax::detect(&path).is_some() {
            return;
        }
        self.udl_language = self.languages.detect(&path);
        if let Some(error) = self.languages.take_error() {
            if self.dialog.is_none() {
                self.dialog = Some(dialog::Dialog::notice(
                    "自定义语言配置错误",
                    &error,
                    dialog::Tone::Warning,
                ));
                self.dialog_hover = None;
                self.dialog_pressed = None;
                self.dialog_tab = None;
                self.damage = Damage::Full;
            }
        }
    }

    fn udl_spans_for_visible(
        &self,
        udl: &UdlLanguage,
        logical_lines: &[usize],
    ) -> HashMap<usize, Vec<StyleSpan>> {
        let line_count = self.document.line_count();
        let mut visible = logical_lines
            .iter()
            .copied()
            .filter(|line| *line != usize::MAX && *line < line_count)
            .collect::<Vec<_>>();
        visible.sort_unstable();
        visible.dedup();
        let Some(first) = visible.first().copied() else {
            return HashMap::new();
        };
        let mut source = Vec::with_capacity(visible.len() + 2048);
        for line in first.saturating_sub(2048)..first {
            source.push((line, self.document.line_text(line)));
        }
        for line in visible {
            source.push((line, self.document.line_text(line)));
        }
        let lexed = udl.lex_lines(source);
        logical_lines
            .iter()
            .copied()
            .filter(|line| *line != usize::MAX)
            .filter_map(|line| lexed.get(&line).cloned().map(|spans| (line, spans)))
            .collect()
    }

    fn apply_keyword_highlights(
        &self,
        syntax: &mut [Vec<StyleSpan>],
        logical_lines: &[usize],
    ) -> usize {
        if !self.keywords.is_active() {
            return 0;
        }
        let extension = self
            .document
            .path()
            .and_then(Path::extension)
            .and_then(|extension| extension.to_str())
            .map(|extension| extension.trim_start_matches('.').to_ascii_lowercase());
        let mut cached: HashMap<usize, Vec<StyleSpan>> = HashMap::new();
        let mut counted = HashSet::new();
        let mut hits = 0usize;
        for (row, line) in logical_lines.iter().copied().enumerate() {
            if line == usize::MAX || row >= syntax.len() {
                continue;
            }
            cached.entry(line).or_insert_with(|| {
                let text = self.document.line_text(line);
                self.keywords.spans_for_line(&text, extension.as_deref())
            });
            let overrides = cached.get(&line).map(Vec::as_slice).unwrap_or_default();
            if !overrides.is_empty() {
                if counted.insert(line) {
                    hits += overrides.len();
                }
                syntax[row] = overlay_spans(&syntax[row], overrides);
            }
        }
        hits
    }

    fn poll_syntax(&mut self) -> Option<(usize, usize)> {
        let mut changed: Option<(usize, usize)> = None;
        while let Some(response) = self.syntax.try_recv() {
            if Some(response.generation) == self.syntax_in_flight
                && Some(response.language) == self.syntax_language
            {
                let next: HashMap<usize, Vec<StyleSpan>> = response
                    .lines
                    .into_iter()
                    .map(|line| (line.line, line.spans))
                    .collect();
                let mut first = usize::MAX;
                let mut last = 0usize;
                for line in self.syntax_lines.keys().chain(next.keys()) {
                    if self.syntax_lines.get(line) != next.get(line) {
                        first = first.min(*line);
                        last = last.max(*line);
                    }
                }
                if first != usize::MAX {
                    changed = Some(match changed {
                        Some((start, end)) => (start.min(first), end.max(last)),
                        None => (first, last),
                    });
                }
                self.syntax_lines = next;
                self.syntax_spans = self.syntax_lines.values().map(Vec::len).sum();
                self.syntax_parse_ms = response.parse_ms;
                self.syntax_reuse_tree = response.reuse_tree;
            }
            self.syntax_in_flight = None;
        }
        changed
    }

    fn maybe_request_syntax(&mut self) {
        let language = self.current_language();
        if language != self.syntax_language {
            self.reset_syntax();
            self.syntax_language = language;
        }
        let Some(language) = language else {
            return;
        };
        if self.syntax_in_flight.is_some() {
            return;
        }
        let line_count = self.document.line_count();
        if line_count == 0 {
            return;
        }
        let (start, end) = if self.wrap_active() {
            if let Some(index) = &self.wrap_index {
                let first = index.line_for_row(self.model.top_line);
                let last = index.line_for_row(self.model.top_line + self.visible_rows());
                (first, (last + 3).min(line_count))
            } else {
                let start = self.model.top_line.min(line_count - 1);
                (start, (start + self.visible_rows() + 2).min(line_count))
            }
        } else {
            let start = self.model.top_line.min(line_count - 1);
            (start, (start + self.visible_rows() + 2).min(line_count))
        };
        let visible = start..end;
        let revision = self.document.revision();
        let revision_changed = self.syntax_revision != Some(revision);
        let stale = revision_changed || self.syntax_visible.as_ref() != Some(&visible);
        if revision_changed && self.last_input.elapsed() < Duration::from_millis(SYNTAX_IDLE_MS) {
            unsafe {
                SetTimer(Some(self.hwnd), TIMER_SYNTAX, 200, None);
            }
            return;
        }
        let debounce = self.syntax_revision.is_none()
            || self.syntax_last_request.elapsed() >= Duration::from_millis(50);
        if !stale || !debounce {
            return;
        }
        self.syntax_generation = self.syntax_generation.wrapping_add(1);
        let generation = self.syntax_generation;
        let full_document_window = SYNTAX_WINDOW_LINES + SYNTAX_WINDOW_MARGIN * 2;
        let (base_line, end_line) = if line_count <= full_document_window {
            (0, line_count)
        } else {
            let anchor = start.saturating_sub(SYNTAX_WINDOW_MARGIN);
            let base = (anchor / SYNTAX_WINDOW_BUCKET) * SYNTAX_WINDOW_BUCKET;
            (base, (base + SYNTAX_WINDOW_LINES).min(line_count))
        };
        let text = match &self.syntax_text {
            Some(cache)
                if cache.revision == revision
                    && cache.base_line == base_line
                    && cache.end_line == end_line =>
            {
                cache.text.clone()
            }
            _ => {
                let char_start = self.document.line_start_offset(base_line).unwrap_or(0);
                let char_end = if end_line < line_count {
                    self.document
                        .line_start_offset(end_line)
                        .unwrap_or_else(|| self.document.char_len())
                } else {
                    self.document.char_len()
                };
                let text = Arc::<str>::from(self.document.text_slice(char_start, char_end));
                self.syntax_text = Some(SyntaxTextCache {
                    revision,
                    base_line,
                    end_line,
                    text: text.clone(),
                });
                self.syntax_text_copies = self.syntax_text_copies.wrapping_add(1);
                text
            }
        };
        let request = SyntaxRequest {
            generation,
            language,
            base_line,
            text,
            visible: visible.clone(),
        };
        if self.syntax.request(request) {
            self.syntax_requests = self.syntax_requests.wrapping_add(1);
            self.syntax_in_flight = Some(generation);
            self.syntax_revision = Some(revision);
            self.syntax_visible = Some(visible);
            self.syntax_last_request = Instant::now();
            unsafe {
                SetTimer(Some(self.hwnd), TIMER_SYNTAX, 35, None);
            }
        }
    }

    fn render(&mut self) {
        let started = Instant::now();
        let input_render = self.pending_key.is_some();
        self.render_inner();
        let elapsed = started.elapsed().as_secs_f64() * 1000.0;
        if elapsed < 1000.0 {
            push_sample(&mut self.render_ms, elapsed);
            if input_render {
                push_sample(&mut self.input_render_ms, elapsed);
            }
        }
    }

    fn render_edit(
        &mut self,
        before_lines: usize,
        before_top: usize,
        before_dirty: bool,
        before_bracket: Option<((usize, usize), (usize, usize))>,
        line: usize,
    ) {
        let mut first = line.saturating_sub(1);
        let mut last = line + 1;
        if let Some((start, end)) = self.document.selection() {
            first = first.min(start.line).min(end.line);
            last = last.max(start.line).max(end.line);
        }
        (first, last) = include_bracket_match(first, last, before_bracket);
        (first, last) = include_bracket_match(first, last, self.model.bracket_match);
        let overlay_open = self.model.find_open || self.command_open || self.settings_open;
        self.damage = if self.wrap_enabled() || self.split_active() {
            Damage::Full
        } else {
            edit_damage(
                before_top,
                self.model.top_line,
                before_dirty,
                self.document.is_dirty(),
                before_lines,
                self.document.line_count(),
                overlay_open,
                first,
                last,
            )
        };
        self.render();
    }

    fn render_inner(&mut self) {
        let frame_start = Instant::now();
        if let Err(error) = self.ensure_target() {
            eprintln!("render target: {error}");
            return;
        }
        self.schedule_word_index();
        self.sync_wrap_index();
        self.update_udl_language();
        self.sync_tsf_focus();
        self.schedule_fold_parse();
        let damage = if self.wrap_active() || self.split_active() {
            Damage::Full
        } else {
            self.damage
        };
        self.damage = Damage::Full;
        if self.params.probe == Probe::Virtual {
            self.line_fetches += VIRTUAL_ROWS;
        }
        let syntax_changed = self.poll_syntax();
        self.maybe_request_syntax();
        let pre_elapsed = frame_start.elapsed().as_secs_f64() * 1000.0;
        let sync_start = Instant::now();
        let before_scroll_x = self.model.scroll_x;
        let before_max_scroll_x = self.model.max_scroll_x;
        let before_has_hscroll = before_max_scroll_x > 0.5;
        let before_gutter_w = render::gutter_width_for_lines(
            self.model
                .document
                .as_ref()
                .map(|document| document.total_lines)
                .unwrap_or(1),
            GUTTER_WIDTH,
        );
        self.sync_model();
        let after_gutter_w = render::gutter_width_for_lines(
            self.model
                .document
                .as_ref()
                .map(|document| document.total_lines)
                .unwrap_or(1),
            GUTTER_WIDTH,
        );
        let hscroll_changed = (self.model.scroll_x - before_scroll_x).abs() > 0.01
            || (self.model.max_scroll_x > 0.5) != before_has_hscroll
            || (self.model.max_scroll_x - before_max_scroll_x).abs() > 0.5
            || (after_gutter_w - before_gutter_w).abs() > 0.5;
        self.update_text_geometry();
        let sync_elapsed = sync_start.elapsed().as_secs_f64() * 1000.0;
        let draw_start = Instant::now();
        let (width, height) = self.target_size;
        if width == 0 || height == 0 {
            return;
        }
        let damage_rows = match damage {
            Damage::Lines { top, first, last }
                if top == self.model.top_line && !hscroll_changed =>
            {
                let mut first = first;
                let mut last = last;
                if let Some((start, end)) = self.model.bracket_match {
                    first = first.min(start.0).min(end.0);
                    last = last.max(start.0).max(end.0);
                }
                if let Some(document) = &self.model.document {
                    first = first.min(document.cursor.0);
                    last = last.max(document.cursor.0);
                    if let Some(((start_line, _), (end_line, _))) = document.selection {
                        first = first.min(start_line).min(end_line);
                        last = last.max(start_line).max(end_line);
                    }
                }
                if let Some((start, end)) = syntax_changed {
                    first = first.min(start);
                    last = last.max(end);
                }
                Some((first, last))
            }
            _ => None,
        };
        let logical_width = width as f32 / self.scale;
        let logical_height = height as f32 / self.scale;
        let clip_top = damage_rows.map(|(first, _)| {
            let row = first.saturating_sub(self.model.top_line);
            TITLE_HEIGHT + TABBAR_HEIGHT + render::EDITOR_PAD_TOP + row as f32 * self.line_height
        });
        let clip = clip_top.map(|top| D2D_RECT_F {
            left: 0.0,
            top,
            right: logical_width,
            bottom: logical_height,
        });
        if self.params.render_dc {
            let Some(surface) = &self.dc_surface else {
                return;
            };
            surface.begin();
            if let Some(clip) = &clip {
                unsafe {
                    surface
                        .target
                        .PushAxisAlignedClip(clip, D2D1_ANTIALIAS_MODE_ALIASED)
                };
            }
            if let Some(rows) = damage_rows {
                self.renderer.draw_damage_rows(
                    &surface.target,
                    logical_width,
                    logical_height,
                    &self.model,
                    rows,
                );
            } else {
                self.renderer
                    .draw(&surface.target, logical_width, logical_height, &self.model);
            }
            if clip.is_some() {
                unsafe { surface.target.PopAxisAlignedClip() };
            }
            let flush_started = Instant::now();
            if let Err(error) = surface.end_draw() {
                eprintln!("DC EndDraw: {error}");
                self.dc_surface = None;
                self.renderer.release_target_resources();
                return;
            }
            push_sample(
                &mut self.flush_ms,
                flush_started.elapsed().as_secs_f64() * 1000.0,
            );
            let blit_started = Instant::now();
            if let Err(error) = surface.blit(self.hwnd) {
                eprintln!("DC blit: {error}");
                self.dc_surface = None;
                self.renderer.release_target_resources();
                return;
            }
            push_sample(
                &mut self.blit_ms,
                blit_started.elapsed().as_secs_f64() * 1000.0,
            );
        } else {
            let Some(target) = self.target.clone() else {
                return;
            };
            unsafe { target.BeginDraw() };
            if let Some(clip) = &clip {
                unsafe { target.PushAxisAlignedClip(clip, D2D1_ANTIALIAS_MODE_ALIASED) };
            }
            if let Some(rows) = damage_rows {
                self.renderer.draw_damage_rows(
                    &target,
                    logical_width,
                    logical_height,
                    &self.model,
                    rows,
                );
            } else {
                self.renderer
                    .draw(&target, logical_width, logical_height, &self.model);
            }
            if clip.is_some() {
                unsafe { target.PopAxisAlignedClip() };
            }
            if let Err(error) = unsafe { target.EndDraw(None, None) } {
                eprintln!("EndDraw: {error}");
                self.target = None;
                self.renderer.release_target_resources();
                return;
            }
        }
        let draw_elapsed = draw_start.elapsed().as_secs_f64() * 1000.0;
        if self.render_ms.len() < 1000 {
            push_sample(&mut self.pre_ms, pre_elapsed);
            push_sample(&mut self.sync_ms, sync_elapsed);
            push_sample(&mut self.draw_ms, draw_elapsed);
        }

        let now = Instant::now();
        if self.first_frame_unix_ms.is_none() {
            self.first_frame_instant = Some(now);
            self.first_frame_unix_ms = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .ok()
                .map(|value| value.as_millis());
            self.phases.push((
                "first_frame",
                self.boot_started.elapsed().as_secs_f64() * 1000.0,
            ));
            let snapshot = memory_snapshot();
            self.memory.push(("first_frame", snapshot.0, snapshot.1));
            self.ensure_backup_service();
            if let Some(service) = &self.backup {
                if !self.backup_scan_requested {
                    self.backup_scan_requested = service.request_scan();
                }
            }
        }
        let warmed_up = self
            .first_frame_instant
            .map(|started| started.elapsed() >= Duration::from_secs(1))
            .unwrap_or(false);
        if warmed_up {
            if let Some(previous) = self.last_frame {
                push_sample(
                    &mut self.frame_ms,
                    now.duration_since(previous).as_secs_f64() * 1000.0,
                );
            }
        }
        self.last_frame = Some(now);
        if let Some(pending) = self.pending_key.take() {
            let elapsed = now.duration_since(pending).as_secs_f64() * 1000.0;
            if elapsed <= 250.0 {
                push_sample(&mut self.key_ms, elapsed);
            }
        }

        if self.model.mode == Mode::Virtual && self.auto_scroll {
            self.model.top_line = (self.model.top_line + 1).min(VIRTUAL_TOTAL - VIRTUAL_ROWS);
        }
    }

    fn split_pane_view(
        &self,
        document: DocumentView,
        pane: &PaneState,
        active: bool,
    ) -> render::SplitPaneView {
        let cursor = pane.view.cursor;
        render::SplitPaneView {
            document,
            top_line: pane.top_line,
            scroll_x: pane.scroll_x,
            max_scroll_x: if pane.wrap {
                0.0
            } else if active {
                self.model.max_scroll_x
            } else {
                0.0
            },
            bracket_match: if active {
                self.model.bracket_match
            } else {
                None
            },
            column_selection: if active {
                self.model.column_selection
            } else {
                None
            },
            composition: if active { self.model.composition } else { None },
            preedit: if active {
                self.model.preedit.clone()
            } else {
                String::new()
            },
            mode: self.model.mode,
            active_line: Some(
                cursor
                    .line
                    .min(self.document.line_count().saturating_sub(1)),
            ),
            active_text: self.document.line_text(cursor.line),
            font_size: self.font_size,
            line_width: self.line_width,
            scrollbar_hover: active && self.scrollbar_hover,
            hscrollbar_hover: active && self.hscrollbar_hover,
        }
    }

    fn inactive_pane_view(
        &self,
        base: &DocumentView,
        pane: &PaneState,
        index: usize,
    ) -> DocumentView {
        let rect = self.editor_rects()[index.min(1)];
        let visible_rows =
            (((rect.bottom - rect.top) / self.line_height).ceil() as usize + 1).max(1);
        let gutter_w = self.gutter_width();
        let width_cells = if pane.wrap {
            (((rect.right
                - rect.left
                - gutter_w
                - render::EDITOR_CODE_GAP
                - render::EDITOR_PAD_RIGHT)
                / self.mono_advance.max(1.0))
            .floor()
            .max(8.0)) as usize
        } else {
            usize::MAX / 4
        };
        let wrap_index = pane
            .wrap_index
            .as_ref()
            .filter(|wrap| {
                wrap.revision == self.document.revision()
                    && wrap.width_cells == width_cells
                    && wrap.line_count() == self.document.line_count()
            })
            .or_else(|| {
                if !pane.wrap && !self.fold.any_collapsed() {
                    return None;
                }
                self.wrap_index.as_ref().filter(|wrap| {
                    wrap.revision == self.document.revision()
                        && wrap.width_cells == width_cells
                        && wrap.line_count() == self.document.line_count()
                })
            });
        let mut lines = Vec::with_capacity(visible_rows);
        let mut logical_lines = Vec::with_capacity(visible_rows);
        let mut segment_starts = Vec::with_capacity(visible_rows);
        let mut segment_last = Vec::with_capacity(visible_rows);
        if let Some(index) = wrap_index {
            let top = pane.top_line.min(index.total_rows().saturating_sub(1));
            let mut row_global = top;
            let mut line = index.line_for_row(row_global);
            let mut skip = row_global.saturating_sub(index.row_for_line(line));
            let mut row = 0usize;
            while row < visible_rows && row_global < index.total_rows() {
                let start_row = row_global;
                let text = self.document.line_text(line);
                if index.is_hidden(line) {
                    row_global += 1;
                    line = index.line_for_row(row_global);
                    continue;
                }
                let segments = wrap::segments_for_line(&text, index.width_cells);
                for (segment_index, segment) in segments.iter().enumerate().skip(skip) {
                    lines.push(line_segment_text(&text, segment.start, segment.end));
                    logical_lines.push(line);
                    segment_starts.push(segment.start);
                    segment_last.push(segment_index + 1 == segments.len());
                    row += 1;
                    row_global += 1;
                    if row >= visible_rows {
                        break;
                    }
                }
                skip = 0;
                if row < visible_rows {
                    line = index.line_for_row(row_global);
                }
                if row_global == start_row {
                    row_global += 1;
                    line = index.line_for_row(row_global);
                }
            }
        } else {
            for row in 0..visible_rows {
                let visual = pane.top_line + row;
                let last = self.document.line_count().saturating_sub(1);
                let text = if visual <= last {
                    self.document.line_text(visual)
                } else {
                    String::new()
                };
                lines.push(text);
                logical_lines.push(if visual <= last { visual } else { usize::MAX });
                segment_starts.push(0);
                segment_last.push(true);
            }
        }
        while lines.len() < visible_rows {
            lines.push(String::new());
            logical_lines.push(usize::MAX);
            segment_starts.push(0);
            segment_last.push(true);
        }
        let mut syntax = if self.syntax_language.is_some() {
            (0..visible_rows)
                .map(|row| {
                    let line = logical_lines.get(row).copied().unwrap_or(usize::MAX);
                    if line == usize::MAX {
                        Vec::new()
                    } else {
                        self.syntax_lines.get(&line).cloned().unwrap_or_default()
                    }
                })
                .collect()
        } else if let Some(udl) = &self.udl_language {
            let lexed = self.udl_spans_for_visible(udl, &logical_lines);
            (0..visible_rows)
                .map(|row| {
                    let line = logical_lines.get(row).copied().unwrap_or(usize::MAX);
                    if line == usize::MAX {
                        Vec::new()
                    } else {
                        lexed.get(&line).cloned().unwrap_or_default()
                    }
                })
                .collect()
        } else {
            vec![Vec::new(); visible_rows]
        };
        let _ = self.apply_keyword_highlights(&mut syntax, &logical_lines);
        let fold_markers = if self.fold.ranges.is_empty() {
            HashMap::new()
        } else {
            let mut visible = logical_lines.clone();
            visible.sort_unstable();
            visible.dedup();
            visible
                .into_iter()
                .filter(|line| *line != usize::MAX)
                .filter(|line| self.fold.range_starting_at(*line).is_some())
                .map(|line| (line, self.fold.is_collapsed(line)))
                .collect()
        };
        let cursor = nib_core::Position::new(
            pane.view
                .cursor
                .line
                .min(self.document.line_count().saturating_sub(1)),
            pane.view.cursor.column,
        );
        let anchor = nib_core::Position::new(
            pane.view
                .anchor
                .line
                .min(self.document.line_count().saturating_sub(1)),
            pane.view.anchor.column,
        );
        let selection = (cursor != anchor).then(|| {
            if (anchor.line, anchor.column) < (cursor.line, cursor.column) {
                ((anchor.line, anchor.column), (cursor.line, cursor.column))
            } else {
                ((cursor.line, cursor.column), (anchor.line, anchor.column))
            }
        });
        let mut view = base.clone();
        view.lines = lines;
        view.total_lines = self.document.line_count();
        view.total_rows = wrap_index
            .map(WrapIndex::total_rows)
            .unwrap_or_else(|| self.document.line_count());
        view.logical_lines = logical_lines;
        view.segment_starts = segment_starts;
        view.segment_last = segment_last;
        view.cursor = (cursor.line, cursor.column);
        view.selection = selection;
        view.composition = None;
        view.find_composition = None;
        view.selection_len = 0;
        view.extra_cursors = pane
            .view
            .extra_cursors
            .iter()
            .map(|cursor| (cursor.cursor.line, cursor.cursor.column))
            .collect();
        view.syntax = syntax;
        view.fold_markers = fold_markers;
        view
    }

    fn save_snapshot(&mut self) {
        self.sync_model();
        let (width, height) = self.target_size;
        if width == 0 || height == 0 {
            return;
        }
        if let Err(error) = capture_frame(
            &self.factory,
            &mut self.renderer,
            width,
            height,
            self.scale,
            &self.model,
            &self.snapshot_path,
        ) {
            eprintln!("snapshot failed: {error}");
        }
    }

    fn sync_tsf_from_document(&mut self) {
        let Some(state) = &self.state else {
            return;
        };
        let mut guard = state.borrow_mut();
        let old_len = guard.window_len();
        let wrap_width = self.tsf_wrap_width();
        let changed = fill_tsf_window(&self.document, &mut guard, true, wrap_width).is_some();
        let new_len = guard.window_len();
        if !changed {
            guard.revision += 1;
        }
        let revision = guard.revision;
        drop(guard);
        if let Some(tsf) = &self.tsf {
            tsf.notify_window_reset(old_len, new_len);
        }
        self.last_tsf_revision = revision;
    }

    fn sync_tsf_edit(&mut self, change: TextChange) {
        let Some(state) = &self.state else {
            return;
        };
        let inserted_text = self.document.text_slice(change.start, change.new_end);
        let inserted: Vec<u16> = inserted_text.encode_utf16().collect();
        let cursor = self
            .document
            .utf16_offset_for_char(self.document.cursor_char_offset());
        let anchor = self
            .document
            .utf16_offset_for_char(self.document.anchor_char_offset());
        let start = self.document.utf16_offset_for_char(change.start);
        let old_end = start + change.removed_utf16;
        let mut guard = state.borrow_mut();
        let local_start = start.saturating_sub(guard.window_start);
        let local_end = old_end.saturating_sub(guard.window_start);
        let fits = start >= guard.window_start
            && old_end <= guard.window_end
            && local_start <= guard.text.len()
            && local_end <= guard.text.len()
            && local_start <= local_end;
        if fits {
            guard.text.splice(local_start..local_end, inserted);
            guard.window_end = guard.window_start + guard.text.len();
            guard.rebuild_window_lines();
            guard.selection = (anchor as i32, cursor as i32);
        }
        guard.revision += 1;
        drop(guard);
        if !fits {
            self.recenter_tsf_window(true);
            return;
        }
        self.recenter_tsf_window(false);
        if let Some(state) = &self.state {
            self.last_tsf_revision = state.borrow().revision;
        }
    }

    fn notify_tsf_change(&self, change: TextChange) {
        let Some(tsf) = &self.tsf else {
            return;
        };
        let start = self.document.utf16_offset_for_char(change.start) as i32;
        let old_end = start + change.removed_utf16 as i32;
        let new_end = start + change.inserted_utf16 as i32;
        tsf.notify_text_change(start, old_end, new_end);
    }

    fn recenter_tsf_window(&mut self, force: bool) {
        let Some(state) = &self.state else {
            return;
        };
        let (anchor_utf16, cursor_utf16) = tsf_selection_utf16(&self.document);
        let notify_selection = {
            let mut guard = state.borrow_mut();
            let selection = (anchor_utf16, cursor_utf16);
            if guard.selection != selection {
                guard.selection = selection;
                guard.revision += 1;
            }
            let notify = guard.selection != guard.notified_selection;
            if notify {
                guard.notified_selection = guard.selection;
            }
            notify
        };
        if notify_selection {
            if let Some(tsf) = &self.tsf {
                tsf.notify_selection_change();
            }
        }
        let cursor_utf16 = cursor_utf16.max(0) as usize;
        let (_, end, start_utf16) =
            tsf_window_bounds(&self.document, self.document.cursor_char_offset());
        let end_utf16 = self.document.utf16_offset_for_char(end);
        let (old_len, needs) = {
            let guard = state.borrow();
            let safe_lo = guard.window_start + TSF_WINDOW_SAFE;
            let safe_hi = guard.window_end.saturating_sub(TSF_WINDOW_SAFE);
            let outside = cursor_utf16 < guard.window_start || cursor_utf16 > guard.window_end;
            let in_start_zone = cursor_utf16 < safe_lo && start_utf16 < guard.window_start;
            let in_end_zone = cursor_utf16 > safe_hi && end_utf16 > guard.window_end;
            let can_move = start_utf16 != guard.window_start || end_utf16 != guard.window_end;
            (
                guard.window_len(),
                force
                    || outside
                    || (guard.composition.is_none() && can_move && (in_start_zone || in_end_zone)),
            )
        };
        if !needs {
            return;
        }
        let mut guard = state.borrow_mut();
        let wrap_width = self.tsf_wrap_width();
        let changed = fill_tsf_window(&self.document, &mut guard, true, wrap_width).is_some();
        let new_len = guard.window_len();
        drop(guard);
        if changed {
            if let Some(tsf) = &self.tsf {
                tsf.notify_window_reset(old_len, new_len);
            }
        }
        self.last_tsf_revision = state.borrow().revision;
    }

    fn insert_text(&mut self, text: &str) {
        self.insert_text_origin(text, InsertOrigin::Programmatic);
    }

    fn insert_text_origin(&mut self, text: &str, _origin: InsertOrigin) {
        if !text.is_empty() {
            self.welcome = false;
        }
        let before_lines = self.document.line_count();
        let before_top = self.model.top_line;
        let before_dirty = self.document.is_dirty();
        let before_bracket = self.model.bracket_match;
        if let Some(state) = &self.state {
            tsf::log(state, "app_insert_text", &format!("{text:?}"));
        }
        if self.column_selection().is_some() {
            self.insert_at_columns(text);
            return;
        }
        if self.document.has_extra_cursors() {
            if self.document.insert_multi(text) {
                self.sync_tsf_from_document();
            }
            self.render();
            return;
        } else if let Some(change) = self.document.insert(text) {
            self.sync_tsf_edit(change);
            self.notify_tsf_change(change);
        }
        self.follow_cursor_x = true;
        self.render_edit(
            before_lines,
            before_top,
            before_dirty,
            before_bracket,
            self.document.cursor().line,
        );
    }

    fn insert_newline_auto(&mut self) {
        self.welcome = false;
        let before_lines = self.document.line_count();
        let before_top = self.model.top_line;
        let before_dirty = self.document.is_dirty();
        let before_bracket = self.model.bracket_match;
        if self.document.has_extra_cursors() {
            self.insert_text("\n");
            return;
        }
        if let Some(change) = self
            .document
            .insert_newline_auto(self.indent_width(), self.settings.use_spaces)
        {
            self.sync_tsf_edit(change);
            self.notify_tsf_change(change);
        }
        self.follow_cursor_x = true;
        self.render_edit(
            before_lines,
            before_top,
            before_dirty,
            before_bracket,
            self.document.cursor().line,
        );
    }

    fn insert_indent(&mut self) {
        if self.document.is_read_only() {
            return;
        }
        if self.settings.use_spaces {
            let width = self.indent_width();
            let column = self.document.cursor().column;
            let count = width - (column % width);
            self.insert_text(&" ".repeat(count));
        } else {
            self.insert_text("\t");
        }
    }

    fn dedent_line(&mut self) {
        let before_lines = self.document.line_count();
        let before_top = self.model.top_line;
        let before_dirty = self.document.is_dirty();
        let before_bracket = self.model.bracket_match;
        if let Some(change) = self.document.dedent_line(self.indent_width()) {
            self.sync_tsf_edit(change);
            self.notify_tsf_change(change);
        }
        self.follow_cursor_x = true;
        self.render_edit(
            before_lines,
            before_top,
            before_dirty,
            before_bracket,
            self.document.cursor().line,
        );
    }

    fn backspace(&mut self) {
        let before_lines = self.document.line_count();
        let before_top = self.model.top_line;
        let before_dirty = self.document.is_dirty();
        let before_bracket = self.model.bracket_match;
        if self.column_selection().is_some() {
            self.delete_column(true);
            return;
        }
        if self.document.has_extra_cursors() {
            if self.document.backspace_multi() {
                self.sync_tsf_from_document();
            }
        } else if let Some(change) = self.document.backspace() {
            if let Some(state) = &self.state {
                tsf::log(
                    state,
                    "app_backspace",
                    &format!(
                        "range={}..{} new_end={}",
                        change.start, change.old_end, change.new_end
                    ),
                );
            }
            self.sync_tsf_edit(change);
            self.notify_tsf_change(change);
        }
        self.follow_cursor_x = true;
        self.render_edit(
            before_lines,
            before_top,
            before_dirty,
            before_bracket,
            self.document.cursor().line,
        );
    }

    fn find_input_mut(&mut self) -> &mut String {
        if self.goto_mode {
            &mut self.goto_text
        } else if self.find_replace_mode && self.find_field == FindField::Replace {
            &mut self.replace_text
        } else {
            &mut self.find_query
        }
    }

    fn finish_find_input(&mut self) {
        if !self.goto_mode && !(self.find_replace_mode && self.find_field == FindField::Replace) {
            self.refresh_find_matches();
        }
        self.sync_tsf_overlay();
        self.render();
    }

    fn find_input_shortcut(&mut self, key: u32) {
        self.prepare_overlay_switch();
        match key {
            0x56 => match get_clipboard_text(self.hwnd) {
                Ok(clip) => {
                    let text = sanitize_single_line_paste(&clip, self.goto_mode);
                    if !text.is_empty() {
                        self.find_input_mut().push_str(&text);
                        self.finish_find_input();
                    }
                }
                Err(error) => self.show_notice("粘贴失败", &error, dialog::Tone::Danger),
            },
            0x43 | 0x58 => {
                let hwnd = self.hwnd;
                let text = self.find_input_mut();
                if !text.is_empty() {
                    if let Err(error) = set_clipboard_text(hwnd, text) {
                        self.show_notice("复制失败", &error, dialog::Tone::Danger);
                    } else if key == 0x58 {
                        text.clear();
                        self.finish_find_input();
                    }
                }
            }
            _ => {
                self.find_input_mut().clear();
                self.finish_find_input();
            }
        }
    }

    fn on_char(&mut self, code: u32) {
        if self.dialog.is_some() {
            return;
        }
        if let Some(state) = &self.state {
            tsf::log(state, "app_wm_char", &format!("code=0x{code:X}"));
        }
        if self.params.probe == Probe::Virtual {
            return;
        }
        let Some(character) = char::from_u32(code) else {
            return;
        };
        if character.is_control() {
            return;
        }
        if self.command_open {
            self.prepare_overlay_switch();
            self.command_query.push(character);
            self.command_selected = 0;
            self.sync_tsf_overlay();
            self.render();
            return;
        }
        if self.settings_open {
            return;
        }
        if self.project_search.is_some() {
            self.project_search_type(character);
            return;
        }
        if self.tree_filter_focus {
            self.prepare_overlay_switch();
            self.tree_filter.push(character);
            self.sync_tsf_overlay();
            self.refresh_tree();
            self.render();
            return;
        }
        if self.model.find_open && self.find_focus {
            if !self.goto_mode || character.is_ascii_digit() {
                self.prepare_overlay_switch();
                self.find_input_mut().push(character);
                self.finish_find_input();
            }
            return;
        }
        if self.completion_open {
            if character.is_alphanumeric() || character == '_' {
                self.insert_text_origin(&character.to_string(), InsertOrigin::Keyboard);
                self.refresh_word_completion();
                return;
            }
            self.close_word_completion();
        }
        if self.try_auto_pair(character) {
            return;
        }
        self.insert_text_origin(&character.to_string(), InsertOrigin::Keyboard);
    }

    fn try_auto_pair(&mut self, character: char) -> bool {
        if self.document.is_read_only() {
            return false;
        }
        if self.document.has_extra_cursors() {
            return false;
        }
        let next = self.document.text_char_after_cursor();
        if self.document.selection().is_none() && auto_pair_should_skip(character, next) {
            let cursor = self.document.cursor();
            self.document.set_cursor(
                nib_core::Position::new(cursor.line, cursor.column + 1),
                false,
            );
            self.sync_tsf_from_document();
            self.render();
            return true;
        }
        let Some((open, close)) = matching_pair(character) else {
            return false;
        };
        if self.document.selection().is_some() {
            let open = open.to_string();
            let close = close.to_string();
            let changed = self.document.wrap_selection(&open, &close);
            if changed {
                self.sync_tsf_from_document();
                self.damage = Damage::Full;
                self.follow_cursor_x = true;
                self.render();
            }
            return changed;
        }
        if auto_pair_is_suppressed(character, next) {
            return false;
        }
        let open = open.to_string();
        let close = close.to_string();
        let before_lines = self.document.line_count();
        let before_top = self.model.top_line;
        let before_dirty = self.document.is_dirty();
        let before_bracket = self.model.bracket_match;
        if let Some(change) = self.document.insert_pair(&open, &close) {
            self.sync_tsf_edit(change);
            self.notify_tsf_change(change);
            self.follow_cursor_x = true;
            self.render_edit(
                before_lines,
                before_top,
                before_dirty,
                before_bracket,
                self.document.cursor().line,
            );
            return true;
        }
        false
    }

    fn on_key(&mut self, key: u32) {
        if self.dialog_key(key) {
            return;
        }
        if self.completion_open {
            match key {
                0x1B => {
                    self.close_word_completion();
                    self.render();
                    return;
                }
                0x26 => {
                    if self.completion_selected > 0 {
                        self.completion_selected -= 1;
                        self.update_completion_layout();
                        self.render();
                    }
                    return;
                }
                0x28 => {
                    if self.completion_selected + 1 < self.completion_items.len() {
                        self.completion_selected += 1;
                        self.update_completion_layout();
                        self.render();
                    }
                    return;
                }
                0x0D | 0x09 => {
                    self.accept_word_completion();
                    return;
                }
                _ => {}
            }
        }
        let control = unsafe { GetKeyState(VK_CONTROL.0 as i32) < 0 };
        let shift = unsafe { GetKeyState(VK_SHIFT.0 as i32) < 0 };
        let alt = unsafe { GetKeyState(VK_MENU.0 as i32) < 0 };
        if key == 0x7B {
            self.save_snapshot();
            self.pending_key = None;
            return;
        }
        if self.command_open {
            match key {
                0x1B => self.close_command_palette(),
                0x26 => {
                    if self.command_selected > 0 {
                        self.command_selected -= 1;
                        self.render();
                    }
                }
                0x28 => {
                    let count = self.command_count();
                    if count > 0 && self.command_selected + 1 < count {
                        self.command_selected += 1;
                        self.render();
                    }
                }
                0x0D => match self.command_mode {
                    CommandMode::Actions => {
                        if let Some(action) =
                            self.filtered_actions().get(self.command_selected).copied()
                        {
                            self.execute_action(action);
                        }
                    }
                    CommandMode::Encoding => {
                        if let Some(command) = self
                            .filtered_encoding_commands()
                            .get(self.command_selected)
                            .copied()
                        {
                            self.execute_encoding_command(command);
                        }
                    }
                },
                0x08 => {
                    self.prepare_overlay_switch();
                    self.command_query.pop();
                    self.command_selected = 0;
                    self.sync_tsf_overlay();
                    self.render();
                }
                _ => {}
            }
            return;
        }
        if self.settings_open {
            if self.shortcut_capture.is_some() {
                if key == 0x1B {
                    self.shortcut_capture = None;
                    self.render();
                } else if let Some(chord) = chord_from_key(key, control, shift, alt) {
                    if let Some(action) = self.shortcut_capture.take() {
                        self.settings.set_chord(action, &chord);
                        self.persist_settings();
                    }
                    self.render();
                }
                return;
            }
            match key {
                0x1B => self.close_settings(),
                0x26 => {
                    self.settings_selected = self.settings_selected.saturating_sub(1);
                    self.ensure_settings_selection_visible();
                    self.render();
                }
                0x28 => {
                    let last = 3 + settings::ACTION_COUNT - 1;
                    self.settings_selected = (self.settings_selected + 1).min(last);
                    self.ensure_settings_selection_visible();
                    self.render();
                }
                0x25 => self.adjust_settings(-1),
                0x27 => self.adjust_settings(1),
                0x0D => {
                    if let Some(action) = self.settings_row_action(self.settings_selected) {
                        self.shortcut_capture = Some(action);
                        self.render();
                    } else {
                        self.adjust_settings(1);
                    }
                }
                _ => {}
            }
            return;
        }
        if self.project_search.is_some() && self.project_search_key(key, shift) {
            return;
        }
        if control && !shift && !alt && key == 0x42 {
            self.prepare_overlay_switch();
            if self.project_search.is_some() {
                self.stop_project_search();
            }
            self.tree_filter_focus = false;
            self.sync_tsf_focus();
            self.sidebar_visible = !self.sidebar_visible;
            self.sidebar_dragging = false;
            self.render();
            return;
        }
        if self.tree_filter_focus {
            match key {
                0x1B => {
                    self.prepare_overlay_switch();
                    self.tree_filter_focus = false;
                    self.tree_filter.clear();
                    self.refresh_tree();
                    self.sync_tsf_focus();
                }
                0x08 => {
                    self.prepare_overlay_switch();
                    self.tree_filter.pop();
                    self.refresh_tree();
                    self.sync_tsf_overlay();
                }
                0x0D => {
                    self.prepare_overlay_switch();
                    self.tree_filter_focus = false;
                    self.sync_tsf_focus();
                }
                _ => {}
            }
            self.render();
            return;
        }
        if control && shift && !alt && key == 0x48 {
            self.prepare_overlay_switch();
            if let Some(state) = self.project_search.as_mut() {
                state.replace_mode = true;
                state.focus = ProjectSearchField::Replace;
                self.sync_tsf_overlay();
                self.render();
            } else {
                self.open_project_search(true);
            }
            return;
        }
        if self.wants_find_input_shortcut(key, control, shift, alt) {
            self.find_input_shortcut(key);
            return;
        }
        if let Some(action) = self.settings.action_for(key, control, shift, alt) {
            self.execute_action(action);
            return;
        }
        if self.model.find_open && self.find_focus {
            match key {
                0x1B => self.close_find(),
                0x7B => {
                    self.save_snapshot();
                    self.pending_key = None;
                }
                0x0D => {
                    if self.goto_mode {
                        self.apply_goto();
                    } else if control && alt {
                        self.replace_all();
                    } else if control {
                        self.replace_current();
                    } else if shift {
                        self.find_previous();
                    } else {
                        self.find_next();
                    }
                }
                0x08 => {
                    self.prepare_overlay_switch();
                    self.find_input_mut().pop();
                    self.finish_find_input();
                }
                0x09 if self.find_replace_mode => {
                    let next = if self.find_field == FindField::Query {
                        FindField::Replace
                    } else {
                        FindField::Query
                    };
                    self.focus_find_field(next);
                    self.render();
                }
                _ => {}
            }
            return;
        }
        match key {
            0x1B => {
                if self.column_selection().is_some() || self.document.has_extra_cursors() {
                    self.clear_column_selection();
                    self.document.clear_extra_cursors();
                    self.render();
                } else if self.model.find_open {
                    self.close_find();
                } else if !(self.params.probe == Probe::Shell && self.params.seconds.is_none()) {
                    self.request_close();
                }
            }
            0x7B => {
                self.save_snapshot();
                self.pending_key = None;
            }
            0x08 => self.backspace(),
            0x09 => {
                if control {
                    self.cycle_tab(if shift { -1 } else { 1 });
                } else if shift {
                    self.dedent_line();
                } else {
                    self.insert_indent();
                }
            }
            0x0D => self.insert_newline_auto(),
            0x25 => {
                self.document.move_all(MoveDirection::Left, shift);
                self.follow_cursor_x = true;
                self.render();
            }
            0x26 => {
                if self.wrap_active() {
                    self.move_wrap_vertical(-1, shift);
                } else {
                    self.document.move_all(MoveDirection::Up, shift);
                }
                self.render();
            }
            0x27 => {
                self.document.move_all(MoveDirection::Right, shift);
                self.follow_cursor_x = true;
                self.render();
            }
            0x28 => {
                if self.wrap_active() {
                    self.move_wrap_vertical(1, shift);
                } else {
                    self.document.move_all(MoveDirection::Down, shift);
                }
                self.render();
            }
            0x21 => {
                for _ in 0..self.visible_rows() {
                    if self.wrap_active() {
                        self.move_wrap_vertical(-1, shift);
                    } else {
                        self.document.move_all(MoveDirection::Up, shift);
                    }
                }
                self.render();
            }
            0x22 => {
                for _ in 0..self.visible_rows() {
                    if self.wrap_active() {
                        self.move_wrap_vertical(1, shift);
                    } else {
                        self.document.move_all(MoveDirection::Down, shift);
                    }
                }
                self.render();
            }
            0x24 => {
                if control {
                    self.document.move_all(MoveDirection::DocumentStart, shift);
                } else {
                    self.document.move_all(MoveDirection::Home, shift);
                }
                self.follow_cursor_x = true;
                self.render();
            }
            0x23 => {
                if control {
                    self.document.move_all(MoveDirection::DocumentEnd, shift);
                } else {
                    self.document.move_all(MoveDirection::End, shift);
                }
                self.follow_cursor_x = true;
                self.render();
            }
            0x2E => self.delete_forward(),
            0x41 if control => {
                self.clear_column_selection();
                self.document.select_all();
                self.render();
            }
            0x43 if control => self.copy_selection(),
            0x58 if control => self.cut_selection(),
            0x56 if control => self.paste_clipboard(),
            0x5A if control => {
                if shift {
                    self.document.redo();
                } else {
                    self.document.undo();
                }
                self.follow_cursor_x = true;
                self.sync_tsf_from_document();
                self.render();
            }
            0x59 if control => {
                self.document.redo();
                self.follow_cursor_x = true;
                self.sync_tsf_from_document();
                self.render();
            }
            0x54 if control => self.new_document(),
            _ => {}
        }
    }

    fn close_find(&mut self) {
        self.prepare_overlay_switch();
        self.find_hover = None;
        self.find_pressed = None;
        self.model.find_open = false;
        self.find_focus = false;
        self.goto_mode = false;
        self.find_matches.clear();
        self.find_index = 0;
        self.find_count = "0/0".to_string();
        self.sync_tsf_focus();
        self.render();
    }

    fn reset_find_state(&mut self) {
        self.clear_column_selection();
        self.document.clear_extra_cursors();
        self.find_matches.clear();
        self.find_index = 0;
        self.find_truncated = false;
        self.find_count = "0/0".to_string();
        self.find_field = FindField::Query;
        self.find_replace_mode = false;
    }

    fn open_project_search(&mut self, replace: bool) {
        self.prepare_overlay_switch();
        self.tree_filter_focus = false;
        let root = if self.tree_root.is_dir() {
            self.tree_root.clone()
        } else if let Some(parent) = self.document.path().and_then(Path::parent) {
            parent.to_path_buf()
        } else {
            std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
        };
        let mut state = ProjectSearchState::new(root, self.find_options);
        state.replace_mode = replace;
        if replace {
            state.focus = ProjectSearchField::Replace;
        }
        let selection = self.document.selection_text();
        if !selection.is_empty() && !selection.contains('\n') && selection.chars().count() <= 200 {
            state.query = selection;
        }
        let has_query = !state.query.trim().is_empty();
        self.project_search = Some(state);
        self.sidebar_visible = true;
        if self.sidebar_width < 340.0 {
            self.sidebar_width = 340.0;
        }
        self.find_hover = None;
        self.find_pressed = None;
        self.model.find_open = false;
        self.find_focus = false;
        self.goto_mode = false;
        self.sync_tsf_focus();
        self.sync_tsf_overlay();
        unsafe {
            SetTimer(Some(self.hwnd), TIMER_SEARCH, 50, None);
        }
        if has_query {
            self.start_project_search();
        } else {
            self.render();
        }
    }

    fn stop_project_search(&mut self) {
        if self.project_search.is_none() {
            return;
        }
        self.prepare_overlay_switch();
        if let Some(state) = self.project_search.as_ref() {
            if let Some(service) = &self.project_search_service {
                if state.running {
                    service.cancel(state.generation);
                }
                if state.replacing {
                    service.cancel(state.replace_generation);
                }
            }
        }
        self.project_search = None;
        self.sync_tsf_focus();
        unsafe {
            let _ = KillTimer(Some(self.hwnd), TIMER_SEARCH);
        }
    }

    fn close_project_search(&mut self) {
        self.stop_project_search();
        self.sync_tsf_focus();
        self.render();
    }

    fn start_project_search(&mut self) {
        self.restart_project_search();
        self.render();
    }

    fn restart_project_search(&mut self) {
        let Some(request) = (|| {
            let state = self.project_search.as_mut()?;
            state.generation = state.generation.wrapping_add(1);
            if state.query.trim().is_empty() {
                state.results.clear();
                state.files.clear();
                state.selected = 0;
                state.running = false;
                state.done = false;
                state.truncated = false;
                state.error = None;
                state.status = "输入关键词开始搜索".to_string();
                return None;
            }
            state.results.clear();
            state.files.clear();
            state.selected = 0;
            state.running = true;
            state.done = false;
            state.truncated = false;
            state.error = None;
            state.status = "扫描中… 0 个文件 · 0 处".to_string();
            Some(SearchRequest {
                generation: state.generation,
                root: state.root.clone(),
                query: state.query.clone(),
                options: state.options,
                include_globs: file_search::split_globs(&state.include),
                exclude_globs: file_search::split_globs(&state.exclude),
                max_results: PROJECT_SEARCH_LIMIT,
            })
        })() else {
            return;
        };
        let service = self
            .project_search_service
            .get_or_insert_with(SearchService::new);
        service.search(request);
        unsafe {
            SetTimer(Some(self.hwnd), TIMER_SEARCH, 50, None);
        }
    }

    fn cancel_project_search(&mut self) -> bool {
        let Some(state) = self.project_search.as_mut() else {
            return false;
        };
        let Some(service) = &self.project_search_service else {
            return false;
        };
        if state.running {
            service.cancel(state.generation);
            state.running = false;
            state.status = "已取消".to_string();
            return true;
        }
        if state.replacing {
            service.cancel(state.replace_generation);
            state.replacing = false;
            state.status = "已取消替换".to_string();
            return true;
        }
        false
    }

    fn poll_project_search(&mut self) -> bool {
        let mut changed = false;
        while let Some(event) = self
            .project_search_service
            .as_ref()
            .and_then(SearchService::try_recv)
        {
            changed |= self.apply_project_search_event(event);
        }
        let idle = self
            .project_search
            .as_ref()
            .is_none_or(|state| !state.running && !state.replacing);
        if idle {
            unsafe {
                let _ = KillTimer(Some(self.hwnd), TIMER_SEARCH);
            }
        }
        changed
    }

    fn apply_project_search_event(&mut self, event: SearchEvent) -> bool {
        let mut notice = None;
        let changed = {
            let Some(state) = self.project_search.as_mut() else {
                return false;
            };
            match event {
                SearchEvent::Started { generation } if generation == state.generation => {
                    state.status = "扫描中… 0 个文件 · 0 处".to_string();
                    true
                }
                SearchEvent::Match { generation, found } if generation == state.generation => {
                    state.results.push(found);
                    true
                }
                SearchEvent::File { generation, file } if generation == state.generation => {
                    state.files.insert(file.path.clone(), file);
                    true
                }
                SearchEvent::Progress {
                    generation,
                    files,
                    matches,
                } if generation == state.generation => {
                    state.status = format!("扫描中… {files} 个文件 · {matches} 处");
                    true
                }
                SearchEvent::Done {
                    generation,
                    files,
                    matches,
                    truncated,
                } if generation == state.generation => {
                    state.running = false;
                    state.done = true;
                    state.truncated = truncated;
                    state.status = format!(
                        "{files} 个文件 · {matches} 处{}",
                        if truncated { " · 已达上限" } else { "" }
                    );
                    true
                }
                SearchEvent::Cancelled { generation } if generation == state.generation => {
                    state.running = false;
                    state.status = "已取消".to_string();
                    true
                }
                SearchEvent::Error { generation, error } if generation == state.generation => {
                    state.running = false;
                    state.error = Some(error);
                    true
                }
                SearchEvent::Replaced {
                    generation,
                    path,
                    matches,
                    backup,
                } if generation == state.replace_generation => {
                    state.replaced_files += 1;
                    state.replaced_matches += matches;
                    state.status = format!(
                        "替换中… {} 个文件 · {} 处 · {} → {}",
                        state.replaced_files,
                        state.replaced_matches,
                        path.file_name()
                            .map(|name| name.to_string_lossy().into_owned())
                            .unwrap_or_else(|| path.display().to_string()),
                        backup
                            .file_name()
                            .map(|name| name.to_string_lossy().into_owned())
                            .unwrap_or_else(|| backup.display().to_string())
                    );
                    true
                }
                SearchEvent::ReplaceFailed {
                    generation,
                    path,
                    error,
                } if generation == state.replace_generation => {
                    state.replace_failures += 1;
                    if state.replace_first_error.is_none() {
                        state.replace_first_error = Some(format!(
                            "{}: {error}",
                            path.file_name()
                                .map(|name| name.to_string_lossy().into_owned())
                                .unwrap_or_else(|| path.display().to_string())
                        ));
                    }
                    true
                }
                SearchEvent::ReplaceDone {
                    generation,
                    files,
                    matches,
                    skipped,
                } if generation == state.replace_generation => {
                    state.replacing = false;
                    state.status =
                        format!("替换完成：{files} 个文件 · {matches} 处 · 跳过 {skipped}");
                    state.results.clear();
                    state.files.clear();
                    state.selected = 0;
                    state.done = false;
                    state.running = false;
                    if state.replace_failures > 0 {
                        notice = Some(format!(
                            "{} 个文件未能替换。首个错误：{}",
                            state.replace_failures,
                            state.replace_first_error.as_deref().unwrap_or("未知错误")
                        ));
                    }
                    true
                }
                _ => false,
            }
        };
        if let Some(body) = notice {
            self.show_notice("部分文件未替换", &body, dialog::Tone::Warning);
        }
        changed
    }

    fn project_search_cycle_focus(&mut self, delta: isize) {
        self.prepare_overlay_switch();
        let Some(state) = self.project_search.as_mut() else {
            return;
        };
        let fields: &[ProjectSearchField] = if state.replace_mode {
            &[
                ProjectSearchField::Query,
                ProjectSearchField::Replace,
                ProjectSearchField::Include,
                ProjectSearchField::Exclude,
            ]
        } else {
            &[
                ProjectSearchField::Query,
                ProjectSearchField::Include,
                ProjectSearchField::Exclude,
            ]
        };
        let current = fields
            .iter()
            .position(|field| *field == state.focus)
            .unwrap_or(0) as isize;
        let next = (current + delta).rem_euclid(fields.len() as isize) as usize;
        state.focus = fields[next];
        self.sync_tsf_overlay();
    }

    fn project_search_backspace(&mut self) -> bool {
        let Some(state) = self.project_search.as_mut() else {
            return false;
        };
        match state.focus {
            ProjectSearchField::Query => {
                state.query.pop();
                true
            }
            ProjectSearchField::Replace => {
                state.replacement.pop();
                false
            }
            ProjectSearchField::Include => {
                state.include.pop();
                true
            }
            ProjectSearchField::Exclude => {
                state.exclude.pop();
                true
            }
        }
    }

    fn project_search_type(&mut self, character: char) {
        self.prepare_overlay_switch();
        let Some(state) = self.project_search.as_mut() else {
            return;
        };
        let restart = match state.focus {
            ProjectSearchField::Query => {
                state.query.push(character);
                true
            }
            ProjectSearchField::Replace => {
                state.replacement.push(character);
                false
            }
            ProjectSearchField::Include => {
                state.include.push(character);
                true
            }
            ProjectSearchField::Exclude => {
                state.exclude.push(character);
                true
            }
        };
        self.sync_tsf_overlay();
        if restart {
            self.start_project_search();
        } else {
            self.render();
        }
    }

    fn project_search_move(&mut self, delta: isize) {
        let Some(state) = self.project_search.as_mut() else {
            return;
        };
        if state.results.is_empty() {
            return;
        }
        let next = (state.selected as isize + delta)
            .clamp(0, state.results.len().saturating_sub(1) as isize) as usize;
        state.selected = next;
        self.render();
    }

    fn project_search_key(&mut self, key: u32, shift: bool) -> bool {
        if self.project_search.is_none() {
            return false;
        }
        match key {
            0x1B => {
                if !self.cancel_project_search() {
                    self.close_project_search();
                } else {
                    self.render();
                }
            }
            0x09 => {
                self.project_search_cycle_focus(if shift { -1 } else { 1 });
                self.render();
            }
            0x08 => {
                self.prepare_overlay_switch();
                let restart = self.project_search_backspace();
                self.sync_tsf_overlay();
                if restart {
                    self.start_project_search();
                } else {
                    self.render();
                }
            }
            0x0D => {
                let selected = self
                    .project_search
                    .as_ref()
                    .map(|state| state.selected)
                    .unwrap_or(0);
                let has_results = self
                    .project_search
                    .as_ref()
                    .is_some_and(|state| !state.results.is_empty());
                if has_results {
                    self.open_project_search_result(selected);
                } else {
                    self.start_project_search();
                }
            }
            0x26 => self.project_search_move(-1),
            0x28 => self.project_search_move(1),
            0x21 => self.project_search_move(-10),
            0x22 => self.project_search_move(10),
            _ => return false,
        }
        true
    }

    fn open_project_search_result(&mut self, index: usize) {
        let Some(found) = self
            .project_search
            .as_ref()
            .and_then(|state| state.results.get(index))
            .cloned()
        else {
            return;
        };
        self.stop_project_search();
        self.open_path_in_tab(found.path);
        self.document
            .select_char_offsets(found.match_start_char, found.match_end_char);
        self.expand_fold_for_line(self.document.cursor().line);
        self.follow_cursor_x = true;
        self.sync_tsf_from_document();
        self.sync_tsf_focus();
        self.render();
    }

    fn toggle_project_search_option(&mut self, target: render::ProjectSearchTarget) {
        let Some(state) = self.project_search.as_mut() else {
            return;
        };
        match target {
            render::ProjectSearchTarget::ToggleCase => {
                state.options.case_sensitive = !state.options.case_sensitive;
            }
            render::ProjectSearchTarget::ToggleWord => {
                state.options.whole_word = !state.options.whole_word;
            }
            render::ProjectSearchTarget::ToggleRegex => {
                state.options.regex = !state.options.regex;
            }
            _ => return,
        }
        self.find_options = state.options;
        self.start_project_search();
    }

    fn apply_project_search_target(&mut self, target: render::ProjectSearchTarget) {
        use render::ProjectSearchTarget as Target;
        if matches!(
            target,
            Target::Query
                | Target::Replace
                | Target::Include
                | Target::Exclude
                | Target::ToggleReplace
        ) {
            self.prepare_overlay_switch();
        }
        match target {
            render::ProjectSearchTarget::Close => self.close_project_search(),
            render::ProjectSearchTarget::ToggleReplace => {
                if let Some(state) = self.project_search.as_mut() {
                    state.replace_mode = !state.replace_mode;
                    state.focus = if state.replace_mode {
                        ProjectSearchField::Replace
                    } else {
                        ProjectSearchField::Query
                    };
                }
                self.sync_tsf_overlay();
                self.render();
            }
            render::ProjectSearchTarget::Query => {
                if let Some(state) = self.project_search.as_mut() {
                    state.focus = ProjectSearchField::Query;
                }
                self.sync_tsf_overlay();
                self.render();
            }
            render::ProjectSearchTarget::Replace => {
                if let Some(state) = self.project_search.as_mut() {
                    state.focus = ProjectSearchField::Replace;
                }
                self.sync_tsf_overlay();
                self.render();
            }
            render::ProjectSearchTarget::Include => {
                if let Some(state) = self.project_search.as_mut() {
                    state.focus = ProjectSearchField::Include;
                }
                self.sync_tsf_overlay();
                self.render();
            }
            render::ProjectSearchTarget::Exclude => {
                if let Some(state) = self.project_search.as_mut() {
                    state.focus = ProjectSearchField::Exclude;
                }
                self.sync_tsf_overlay();
                self.render();
            }
            render::ProjectSearchTarget::Run => {
                let running = self
                    .project_search
                    .as_ref()
                    .is_some_and(|state| state.running);
                if running {
                    if self.cancel_project_search() {
                        self.render();
                    }
                } else {
                    self.start_project_search();
                }
            }
            render::ProjectSearchTarget::ReplaceAll => self.request_project_replace(),
            render::ProjectSearchTarget::ToggleCase
            | render::ProjectSearchTarget::ToggleWord
            | render::ProjectSearchTarget::ToggleRegex => {
                self.toggle_project_search_option(target);
            }
            render::ProjectSearchTarget::Result(index) => {
                self.open_project_search_result(index);
            }
        }
    }

    fn request_project_replace(&mut self) {
        let Some(state) = self.project_search.as_ref() else {
            return;
        };
        if !state.replace_mode || state.running || state.replacing || state.files.is_empty() {
            return;
        }
        let mut files = 0usize;
        let mut matches = 0usize;
        let mut skipped = 0usize;
        for (path, preview) in &state.files {
            let dirty = (0..self.tabs.len()).any(|index| {
                self.tab_path(index)
                    .is_some_and(|open| paths_equal(&open, path))
                    && self.tab_dirty(index)
            });
            if !preview.writable || dirty {
                skipped += 1;
            } else {
                files += 1;
                matches += preview.matches;
            }
        }
        if files == 0 {
            if let Some(state) = self.project_search.as_mut() {
                state.status = format!("没有可替换文件 · 跳过 {skipped}");
            }
            self.render();
            return;
        }
        let generation = state.generation;
        self.dialog = Some(dialog::Dialog::confirm(
            "跨文件替换",
            format!(
                "将在 {files} 个文件中替换 {matches} 处匹配。{skipped} 个文件只读或有未保存更改，将被跳过。写入前会创建恢复副本，并使用临时文件原子替换。"
            ),
            dialog::Tone::Warning,
            "开始替换",
            dialog::Intent::ReplaceInFiles { generation },
        ));
        self.dialog_hover = None;
        self.dialog_pressed = None;
        self.dialog_tab = None;
        self.damage = Damage::Full;
        self.render();
    }

    fn confirm_project_replace(&mut self, generation: u64) {
        let dirty: Vec<PathBuf> = (0..self.tabs.len())
            .filter(|index| self.tab_dirty(*index))
            .filter_map(|index| self.tab_path(index))
            .collect();
        let Some(state) = self.project_search.as_mut() else {
            return;
        };
        if state.generation != generation || !state.replace_mode {
            state.status = "搜索结果已变化，请重新搜索".to_string();
            self.render();
            return;
        }
        let replace_generation = state.generation.wrapping_add(1);
        let mut files = HashMap::new();
        for (path, preview) in &state.files {
            if preview.writable && !dirty.iter().any(|open| paths_equal(open, path)) {
                files.insert(path.clone(), preview.stamp);
            }
        }
        if files.is_empty() {
            state.status = "没有可替换文件".to_string();
            self.render();
            return;
        }
        let request = ReplaceRequest {
            generation: replace_generation,
            query: state.query.clone(),
            options: state.options,
            replacement: state.replacement.clone(),
            files,
        };
        state.replace_generation = replace_generation;
        state.replacing = true;
        state.replace_failures = 0;
        state.replace_first_error = None;
        state.replaced_files = 0;
        state.replaced_matches = 0;
        state.error = None;
        state.status = "替换中…".to_string();
        let service = self
            .project_search_service
            .get_or_insert_with(SearchService::new);
        service.replace(request);
        unsafe {
            SetTimer(Some(self.hwnd), TIMER_SEARCH, 50, None);
        }
        self.render();
    }

    fn open_find(&mut self, replace: bool) {
        self.prepare_overlay_switch();
        self.tree_filter_focus = false;
        self.stop_project_search();
        if !self.model.find_open {
            let selection = self.document.selection_text();
            if !selection.is_empty()
                && !selection.contains('\n')
                && selection.chars().count() <= 200
            {
                self.find_query = selection;
            }
        }
        self.model.find_open = true;
        self.find_focus = true;
        self.goto_mode = false;
        self.find_replace_mode = replace;
        self.find_field = FindField::Query;
        self.refresh_find_matches();
        self.sync_tsf_focus();
        self.sync_tsf_overlay();
        self.render();
    }

    fn refresh_find_matches(&mut self) {
        self.find_matches.clear();
        self.find_index = 0;
        self.find_truncated = false;
        if self.find_query.is_empty() {
            self.find_count = "0/0".to_string();
            return;
        }
        if self.document.byte_len() > SEARCH_TEXT_LIMIT_BYTES {
            self.find_count = "文件过大".to_string();
            return;
        }
        match self
            .document
            .search(&self.find_query, self.find_options, SEARCH_MATCH_LIMIT)
        {
            Ok(result) => {
                self.find_truncated = result.truncated;
                self.find_matches = result.matches;
                self.find_count = if self.find_matches.is_empty() {
                    "无结果".to_string()
                } else if self.find_truncated {
                    format!("{SEARCH_MATCH_LIMIT}+")
                } else {
                    self.find_matches.len().to_string()
                };
            }
            Err(_) => {
                self.find_count = "正则错误".to_string();
            }
        }
    }

    fn select_find_match(&mut self, index: usize) {
        let Some(found) = self.find_matches.get(index).copied() else {
            return;
        };
        self.find_index = index;
        self.document.select_char_offsets(found.start, found.end);
        self.expand_fold_for_line(self.document.cursor().line);
        self.follow_cursor_x = true;
        self.find_count = format!(
            "{}/{}{}",
            index + 1,
            self.find_matches.len(),
            if self.find_truncated { "+" } else { "" }
        );
        self.render();
    }

    fn find_next(&mut self) {
        self.refresh_find_matches();
        if self.find_matches.is_empty() {
            if self.find_query.is_empty() {
                self.find_count = "0/0".to_string();
            }
            self.render();
            return;
        }
        let cursor = self
            .document
            .selection_char_offsets()
            .map(|(_, end)| end)
            .unwrap_or_else(|| self.document.cursor_char_offset());
        let index = self
            .find_matches
            .iter()
            .position(|found| found.start >= cursor)
            .unwrap_or(0);
        self.select_find_match(index);
    }

    fn find_previous(&mut self) {
        self.refresh_find_matches();
        if self.find_matches.is_empty() {
            self.render();
            return;
        }
        let cursor = self
            .document
            .selection_char_offsets()
            .map(|(start, _)| start)
            .unwrap_or_else(|| self.document.cursor_char_offset());
        let index = self
            .find_matches
            .iter()
            .rposition(|found| found.end <= cursor)
            .unwrap_or(self.find_matches.len() - 1);
        self.select_find_match(index);
    }

    fn replace_current(&mut self) {
        if self.document.is_read_only() {
            self.show_notice("无法替换", "该文档以只读模式打开。", dialog::Tone::Warning);
            return;
        }
        if self.document.byte_len() > SEARCH_TEXT_LIMIT_BYTES {
            self.show_notice(
                "无法替换",
                "文件超过 32 MB，当前版本暂不支持替换。",
                dialog::Tone::Warning,
            );
            return;
        }
        let selection_start = self
            .document
            .selection_char_offsets()
            .map(|(start, _)| start);
        let previous_start = self
            .find_matches
            .get(self.find_index)
            .map(|found| found.start);
        self.refresh_find_matches();
        if self.find_matches.is_empty() {
            self.find_count = "无结果".to_string();
            self.render();
            return;
        }
        let anchor = selection_start.or(previous_start);
        let index = anchor
            .and_then(|start| {
                self.find_matches
                    .iter()
                    .position(|found| found.start == start)
            })
            .unwrap_or_else(|| self.find_index.min(self.find_matches.len() - 1));
        let found = self.find_matches[index];
        self.find_index = index;
        let text = self.document.text();
        match search::replace_one(
            &text,
            &self.find_query,
            &self.replace_text,
            self.find_options,
            found.start,
        ) {
            Ok(Some(replaced)) => {
                let old_chars = text.chars().count();
                let new_chars = replaced.chars().count();
                let inserted = replaced_cursor_offset(found.start, found.end, old_chars, new_chars);
                if self.document.replace_whole_text(&replaced).is_some() {
                    self.sync_tsf_from_document();
                    self.document.select_char_offsets(inserted, inserted);
                    self.refresh_find_matches();
                    self.find_next();
                }
            }
            Ok(None) => {
                self.refresh_find_matches();
                self.find_next();
            }
            Err(error) => {
                self.find_count = "正则错误".to_string();
                self.show_notice("替换失败", &error, dialog::Tone::Danger);
                self.render();
            }
        }
    }

    fn replace_all(&mut self) {
        if self.document.is_read_only() {
            self.show_notice("无法替换", "该文档以只读模式打开。", dialog::Tone::Warning);
            return;
        }
        if self.document.byte_len() > SEARCH_TEXT_LIMIT_BYTES {
            self.show_notice(
                "无法替换",
                "文件超过 32 MB，当前版本暂不支持替换。",
                dialog::Tone::Warning,
            );
            return;
        }
        let text = self.document.text();
        match search::replace_all(
            &text,
            &self.find_query,
            &self.replace_text,
            self.find_options,
        ) {
            Ok((replaced, count)) if count > 0 => {
                if self.document.replace_whole_text(&replaced).is_some() {
                    self.sync_tsf_from_document();
                    self.refresh_find_matches();
                    self.find_count = format!("替换 {count}");
                }
            }
            Ok(_) => {
                self.find_count = "无结果".to_string();
            }
            Err(error) => {
                self.find_count = "正则错误".to_string();
                self.show_notice("替换失败", &error, dialog::Tone::Danger);
            }
        }
        self.render();
    }

    fn apply_goto(&mut self) {
        match self.goto_text.trim().parse::<usize>() {
            Ok(line) if line > 0 => {
                self.document.goto_line(line - 1);
                self.expand_fold_for_line(self.document.cursor().line);
                self.close_find();
            }
            _ => {
                self.find_count = "行号无效".to_string();
                self.render();
            }
        }
    }

    fn delete_forward(&mut self) {
        if self.column_selection().is_some() {
            self.delete_column(false);
            return;
        }
        if self.document.has_extra_cursors() {
            if self.document.delete_multi() {
                self.sync_tsf_from_document();
            }
        } else if let Some(change) = self.document.delete_forward() {
            self.sync_tsf_edit(change);
            self.notify_tsf_change(change);
        }
        self.follow_cursor_x = true;
        self.render();
    }

    fn copy_selection(&mut self) {
        let text = self
            .column_text()
            .unwrap_or_else(|| self.document.selection_text());
        if text.is_empty() {
            return;
        }
        if let Err(error) = set_clipboard_text(self.hwnd, &text) {
            self.show_notice("复制失败", &error, dialog::Tone::Danger);
        }
    }

    fn cut_selection(&mut self) {
        self.copy_selection();
        if self.column_selection().is_some() {
            self.delete_column(false);
        } else if self.document.selection().is_some() {
            self.backspace();
        }
    }

    fn paste_clipboard(&mut self) {
        match get_clipboard_text(self.hwnd) {
            Ok(text) if !text.is_empty() => self.insert_text(&text),
            Ok(_) => {}
            Err(error) => self.show_notice("粘贴失败", &error, dialog::Tone::Danger),
        }
    }

    fn request_close(&mut self) {
        self.open_unsaved_dialog(dialog::UnsavedNext::CloseWindow, 0);
    }

    fn save_document(&mut self, save_as: bool) -> bool {
        let old_backup_key = Self::backup_key(self.tabs[self.active_tab].backup_id, &self.document);
        let needs_path = save_as || self.document.path().is_none();
        let path = if needs_path {
            let Some(path) = pick_save_file(self.hwnd, self.document.path()) else {
                return false;
            };
            path
        } else {
            self.document.path().unwrap().to_path_buf()
        };
        let result = if needs_path {
            self.document.save_as(&path)
        } else {
            self.document.save()
        };
        match result {
            Ok(()) => {
                self.record_recent(&path);
                self.delete_backup_for_key(&old_backup_key);
                let new_key =
                    Self::backup_key(self.tabs[self.active_tab].backup_id, &self.document);
                self.delete_backup_for_key(&new_key);
                let stamp = self.document.disk_stamp();
                self.tabs[self.active_tab].external_ack = stamp;
                self.tabs[self.active_tab].external_missing_ack = false;
                self.save_session();
                self.render();
                true
            }
            Err(error) => {
                self.show_notice("保存失败", &error, dialog::Tone::Danger);
                false
            }
        }
    }

    fn open_document(&mut self) {
        let Some(path) = pick_open_file(self.hwnd) else {
            return;
        };
        self.open_path_in_tab(path);
    }

    fn new_document(&mut self) {
        self.welcome = false;
        self.add_document_tab(Document::new());
    }

    fn open_new_window(&mut self) -> Result<(), String> {
        let started = Instant::now();
        let instance: HINSTANCE = unsafe {
            GetModuleHandleW(None)
                .map_err(|error| error.to_string())?
                .into()
        };
        let hwnd = create_window(instance).map_err(|error| error.to_string())?;
        configure_window(hwnd, self.settings.dark);
        let factory = render::factory().map_err(|error| error.to_string())?;
        let renderer = Renderer::new().map_err(|error| error.to_string())?;
        let params = Params::new_window(self.settings.dark);
        let prefetched = Prefetched {
            settings: self.settings.clone(),
            keywords: self.keywords.clone(),
            factory,
            renderer,
        };
        let app = Box::new(
            App::new(
                params,
                hwnd,
                started,
                0.0,
                vec![("new_window", 0.0)],
                prefetched,
                self.shared.clone(),
                true,
            )
            .map_err(|error| error.to_string())?,
        );
        let pointer = Box::into_raw(app);
        register_pointer(pointer);
        register_window(hwnd);
        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, pointer as isize);
            DragAcceptFiles(hwnd, true);
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            let _ = UpdateWindow(hwnd);
            (*pointer).start_tsf();
            (*pointer).schedule_startup_update_check();
            if std::env::var_os("NIB_NO_FOREGROUND").is_none() {
                let _ = SetForegroundWindow(hwnd);
            }
            let _ = SetFocus(Some(hwnd));
        }
        Ok(())
    }

    fn on_timer(&mut self, id: usize) {
        if id == TIMER_DEADLINE {
            let snapshot = memory_snapshot();
            self.memory.push(("idle", snapshot.0, snapshot.1));
            unsafe {
                let _ = DestroyWindow(self.hwnd);
            }
        } else if id == TIMER_SCROLL && self.auto_scroll {
            self.render();
        } else if id == TIMER_IME {
            let editor_changed = self.state.as_ref().is_some_and(tsf::refresh_composition);
            let overlay_changed = self
                .overlay_state
                .as_ref()
                .is_some_and(tsf::refresh_composition);
            if editor_changed || overlay_changed {
                self.render();
            }
        } else if id == TIMER_SNAPSHOT {
            self.save_snapshot();
            unsafe {
                let _ = KillTimer(Some(self.hwnd), TIMER_SNAPSHOT);
            }
        } else if id == TIMER_DISK {
            self.check_external_change();
        } else if id == TIMER_UPDATE_STARTUP {
            unsafe {
                let _ = KillTimer(Some(self.hwnd), TIMER_UPDATE_STARTUP);
            }
            self.start_update_check(true);
        } else if id == TIMER_BACKUP {
            if !self.backup_enabled {
                return;
            }
            self.ensure_backup_service();
            if let Some(service) = &self.backup {
                if !self.backup_scan_requested {
                    self.backup_scan_requested = service.request_scan();
                }
            }
            self.poll_backup_events();
            self.maybe_queue_backups();
        } else if id == TIMER_SYNTAX {
            let changed = self.poll_syntax();
            self.maybe_request_syntax();
            if let Some((first, last)) = changed {
                let top = self.model.top_line;
                self.damage = if self.model.find_open || self.command_open || self.settings_open {
                    Damage::Full
                } else {
                    Damage::Lines { top, first, last }
                };
                self.render();
            }
            if self.syntax_in_flight.is_none() {
                let idle = self.last_input.elapsed();
                if idle >= Duration::from_millis(SYNTAX_IDLE_MS) {
                    unsafe {
                        let _ = KillTimer(Some(self.hwnd), TIMER_SYNTAX);
                    }
                } else {
                    let remaining = Duration::from_millis(SYNTAX_IDLE_MS) - idle;
                    unsafe {
                        SetTimer(
                            Some(self.hwnd),
                            TIMER_SYNTAX,
                            remaining.as_millis().max(20) as u32,
                            None,
                        );
                    }
                }
            }
        } else if id == TIMER_SEARCH {
            if self.poll_project_search() {
                self.render();
            }
        } else if id == TIMER_WRAP {
            self.poll_wrap();
        } else if id == TIMER_FOLD {
            self.poll_fold();
            if self.fold.pending {
                unsafe {
                    SetTimer(Some(self.hwnd), TIMER_FOLD, 120, None);
                }
            } else {
                unsafe {
                    let _ = KillTimer(Some(self.hwnd), TIMER_FOLD);
                }
                self.schedule_fold_parse();
            }
        } else if id == TIMER_WORD_INDEX {
            self.request_word_index();
        } else if id == TIMER_WORD_POLL {
            self.poll_word_index();
        }
    }

    fn on_click(&mut self, x: i32, y: i32) {
        let logical_x = x as f32 / self.scale;
        let logical_y = y as f32 / self.scale;
        let logical_width = self.target_size.0 as f32 / self.scale;
        let logical_height = self.target_size.1 as f32 / self.scale;
        if self.dialog.is_some() {
            if let Some(layout) = self.dialog_layout() {
                if let Some(index) = layout.button_at(logical_x, logical_y) {
                    self.dialog_hover = Some(index);
                    self.dialog_pressed = Some(index);
                    if let Some(dialog) = self.dialog.as_mut() {
                        dialog.select(index);
                    }
                    self.damage = Damage::Full;
                    self.render();
                }
            }
            return;
        }
        if self.completion_open {
            let (x, y, width, height) = self.completion_rect;
            if logical_x >= x && logical_x <= x + width && logical_y >= y && logical_y <= y + height
            {
                let first = self.completion_selected.saturating_sub(7);
                let row = ((logical_y - (y + 4.0)) / 22.0).floor().max(0.0) as usize;
                let index = first + row;
                if index < self.completion_items.len() {
                    self.completion_selected = index;
                    self.accept_word_completion();
                }
                return;
            }
            self.close_word_completion();
            self.render();
        }
        if self.command_open {
            if !self.command_contains(logical_x, logical_y, logical_width, logical_height) {
                self.close_command_palette();
            } else if let Some(index) =
                self.command_hit_at(logical_x, logical_y, logical_width, logical_height)
            {
                match self.command_mode {
                    CommandMode::Actions => {
                        if let Some(action) = self.filtered_actions().get(index).copied() {
                            self.execute_action(action);
                        }
                    }
                    CommandMode::Encoding => {
                        if let Some(command) = self.filtered_encoding_commands().get(index).copied()
                        {
                            self.execute_encoding_command(command);
                        }
                    }
                }
            }
            return;
        }
        if self.settings_open {
            let mut layout = self.renderer.settings_layout(logical_width, logical_height);
            layout.shortcut_scroll = self.settings_scroll;
            let inside = logical_x >= layout.x
                && logical_x < layout.x + layout.width
                && logical_y >= layout.y
                && logical_y < layout.y + layout.height;
            if !inside {
                self.close_settings();
            } else if let Some(target) =
                layout.target_at(logical_x, logical_y, settings::ACTION_COUNT)
            {
                self.settings_hover = Some(target);
                self.settings_pressed = Some(target);
                match target {
                    render::SettingsTarget::Close => {
                        self.render();
                    }
                    render::SettingsTarget::Theme(dark) => {
                        self.settings_selected = 0;
                        if self.settings.dark != dark {
                            self.toggle_theme();
                        } else {
                            self.render();
                        }
                    }
                    render::SettingsTarget::FontSize(slot) => {
                        self.settings_selected = 1;
                        self.settings.font_size = FONT_PRESETS[slot];
                        self.font_size = self.settings.font_size;
                        let (line_height, advance) = render::editor_metrics(self.font_size);
                        self.line_height = line_height;
                        self.mono_advance = advance;
                        self.persist_settings();
                        self.render();
                    }
                    render::SettingsTarget::LineWidth(slot) => {
                        self.settings_selected = 2;
                        self.settings.line_width = LINE_WIDTH_PRESETS[slot];
                        self.line_width = self.settings.line_width;
                        self.persist_settings();
                        self.render();
                    }
                    render::SettingsTarget::Shortcut(slot) => {
                        self.settings_selected = 3 + slot;
                        self.ensure_settings_selection_visible();
                        if let Some(action) = Action::ALL.get(slot).copied() {
                            self.shortcut_capture = Some(action);
                        }
                        self.render();
                    }
                    render::SettingsTarget::UpdateToggle => {
                        self.toggle_auto_check_updates();
                    }
                    render::SettingsTarget::UpdateAction => {
                        self.trigger_update_action();
                    }
                    render::SettingsTarget::KeywordImport => self.import_keyword_rules(),
                    render::SettingsTarget::KeywordExport => self.export_keyword_rules(),
                    render::SettingsTarget::KeywordEdit => self.edit_keyword_rules(),
                    render::SettingsTarget::KeywordReload => self.reload_keyword_rules(true),
                }
            } else if let Some(index) =
                self.settings_hit_at(logical_x, logical_y, logical_width, logical_height)
            {
                self.settings_selected = index;
                if index < 3 {
                    self.apply_settings_click(index, logical_x, layout);
                }
                self.render();
            }
            return;
        }
        if let Some(hit) = self.tab_hit_at(logical_x, logical_y) {
            match hit {
                TabHit::Tab(index) => {
                    self.tab_drag = Some((index, logical_x, false));
                    unsafe {
                        SetCapture(self.hwnd);
                    }
                    self.activate_tab(index);
                }
                TabHit::Close(index) => self.close_tab(index),
                TabHit::Plus => self.new_document(),
            }
            return;
        }
        let status_top = logical_height - STATUS_HEIGHT;
        if logical_y >= status_top {
            if let Some(target) = self.renderer.status_target_at(
                logical_width,
                status_top,
                STATUS_HEIGHT,
                logical_x,
                logical_y,
                &self.model,
            ) {
                self.apply_status_target(target);
            }
            return;
        }
        if let Some(layout) = self.find_layout_at(logical_x, logical_y) {
            let target = layout.target_at(logical_x, logical_y);
            self.find_hover = target;
            self.find_pressed = target.filter(|target| {
                !matches!(
                    target,
                    render::FindBarTarget::Query | render::FindBarTarget::Replace
                )
            });
            if let Some(hit) = target {
                self.apply_find_hit(hit);
            } else {
                self.focus_find_field(self.find_field);
                self.render();
            }
            return;
        }
        let sidebar_w = if self.sidebar_visible {
            self.sidebar_width
        } else {
            0.0
        };
        let active_rect = self.active_editor_rect();
        if logical_x >= active_rect.right - 12.0
            && logical_y >= active_rect.top
            && logical_y < active_rect.bottom
        {
            if self.scrollbar_thumb_at(logical_y) {
                self.scrollbar_dragging = true;
                unsafe {
                    SetCapture(self.hwnd);
                }
            } else {
                self.scroll_at(logical_y, logical_height);
            }
            return;
        }
        if self.model.max_scroll_x > 0.5
            && logical_y >= active_rect.bottom - 12.0
            && logical_y < active_rect.bottom
            && logical_x >= active_rect.left + self.gutter_width()
            && logical_x < active_rect.right - 12.0
        {
            if let Some((thumb_left, thumb_width, _, _, _)) = self.hscrollbar_metrics() {
                if logical_x >= thumb_left && logical_x < thumb_left + thumb_width {
                    self.hscrollbar_drag_offset = logical_x - thumb_left;
                } else {
                    self.hscrollbar_drag_offset = thumb_width / 2.0;
                    self.hscroll_at(logical_x - self.hscrollbar_drag_offset);
                }
                self.hscrollbar_dragging = true;
                unsafe {
                    SetCapture(self.hwnd);
                }
            }
            return;
        }
        if self.project_search.is_some() {
            let sidebar_right = ACTIVITY_WIDTH + sidebar_w;
            let on_edge =
                self.sidebar_visible && (logical_x - sidebar_right).abs() <= SIDEBAR_DRAG_EDGE;
            if self.sidebar_visible
                && logical_x >= ACTIVITY_WIDTH
                && logical_x < sidebar_right
                && logical_y >= TITLE_HEIGHT
                && logical_y < status_top
                && !on_edge
            {
                let (selected, replace_mode) = self
                    .project_search
                    .as_ref()
                    .map(|state| (state.selected, state.replace_mode))
                    .unwrap_or((0, false));
                let layout = render::project_search_layout(
                    ACTIVITY_WIDTH,
                    self.sidebar_width,
                    TITLE_HEIGHT,
                    status_top,
                    replace_mode,
                );
                let first = if selected >= layout.visible_rows {
                    selected + 1 - layout.visible_rows
                } else {
                    0
                };
                if let Some(target) = layout.target_at(logical_x, logical_y, first) {
                    self.apply_project_search_target(target);
                }
                return;
            }
            if logical_x >= sidebar_right && logical_y < status_top {
                self.stop_project_search();
                self.sync_tsf_focus();
            }
        }
        if let Some(button) = render::ui_button_at(
            logical_x,
            logical_y,
            TITLE_HEIGHT,
            ACTIVITY_WIDTH,
            self.sidebar_visible,
            self.sidebar_width,
            status_top,
        ) {
            self.ui_hover = Some(button);
            self.ui_pressed = Some(button);
            match button {
                render::UiButton::Activity(0) | render::UiButton::Activity(2) => {
                    if self.project_search.is_some() {
                        self.stop_project_search();
                        self.sync_tsf_focus();
                    }
                    self.sidebar_visible = !self.sidebar_visible;
                    self.render();
                }
                render::UiButton::Activity(1) => self.open_command_palette(),
                render::UiButton::Activity(3) => self.open_settings(),
                render::UiButton::SidebarAction(0) => self.new_document(),
                render::UiButton::SidebarAction(1) => {
                    self.tree_children.clear();
                    self.ensure_tree_dir(&self.tree_root.clone());
                    self.refresh_tree();
                    self.render();
                }
                render::UiButton::SidebarAction(2) => {
                    self.sidebar_visible = false;
                    self.render();
                }
                _ => {}
            }
            return;
        }
        if logical_x < ACTIVITY_WIDTH && logical_y > TITLE_HEIGHT {
            return;
        }
        if logical_y >= TITLE_HEIGHT
            && logical_y < status_top
            && (logical_x - (ACTIVITY_WIDTH + self.sidebar_width)).abs() <= SIDEBAR_DRAG_EDGE
            && self.sidebar_visible
        {
            self.sidebar_dragging = true;
            unsafe {
                SetCapture(self.hwnd);
            }
            return;
        }
        if self.sidebar_visible
            && logical_x >= ACTIVITY_WIDTH
            && logical_x < ACTIVITY_WIDTH + self.sidebar_width
            && logical_y >= TITLE_HEIGHT
            && logical_y < status_top
        {
            let sidebar_right = ACTIVITY_WIDTH + self.sidebar_width;
            if (render::SIDEBAR_FILTER_Y..render::SIDEBAR_FILTER_Y + render::SIDEBAR_FILTER_H)
                .contains(&logical_y)
                && logical_x >= ACTIVITY_WIDTH + 8.0
                && logical_x < sidebar_right - 8.0
            {
                let clear = logical_x > sidebar_right - 36.0 && !self.tree_filter.is_empty();
                let field_changed = !self.tree_filter_focus;
                if field_changed || clear {
                    self.prepare_overlay_switch();
                }
                if clear {
                    self.tree_filter.clear();
                    self.refresh_tree();
                }
                self.tree_filter_focus = true;
                self.find_focus = false;
                self.sync_tsf_focus();
                if field_changed || clear {
                    self.sync_tsf_overlay();
                }
                self.render();
                return;
            }
            if (TITLE_HEIGHT..TITLE_HEIGHT + 32.0).contains(&logical_y) {
                if logical_x >= sidebar_right - 34.0 {
                    self.prepare_overlay_switch();
                    self.tree_filter_focus = false;
                    self.sync_tsf_focus();
                    self.sidebar_visible = false;
                    self.render();
                    return;
                }
                if logical_x >= sidebar_right - 60.0 {
                    self.tree_children.clear();
                    self.ensure_tree_dir(&self.tree_root.clone());
                    self.refresh_tree();
                    self.render();
                    return;
                }
                if logical_x >= sidebar_right - 86.0 {
                    self.new_document();
                    return;
                }
            }
            if logical_y >= render::SIDEBAR_TREE_Y {
                let index = ((logical_y - render::SIDEBAR_TREE_Y) / render::SIDEBAR_ROW_H) as usize;
                if let Some(row) = self.tree_rows.get(index).cloned() {
                    if row.directory {
                        self.ensure_tree_dir(&row.path);
                        if !self.tree_expanded.remove(&row.path) {
                            self.tree_expanded.insert(row.path.clone());
                        }
                        self.refresh_tree();
                        self.render();
                    } else {
                        self.open_path_in_tab(row.path);
                    }
                    return;
                }
            }
            if self.tree_filter_focus {
                self.prepare_overlay_switch();
                self.tree_filter_focus = false;
                self.sync_tsf_focus();
            }
            self.render();
            return;
        }
        if let Some(index) = self.recent_hit_at(logical_x, logical_y) {
            if let Some(path) = self.recent.get(index).cloned() {
                self.open_path_in_tab(path);
            }
            return;
        }
        if let Some(pane) = self.pane_at(logical_x, logical_y) {
            if pane != self.active_pane_index() {
                self.switch_active_pane(pane);
            }
        }
        if let Some(line) = self.fold_marker_at(logical_x, logical_y) {
            self.toggle_fold_at(line);
            return;
        }
        if let Some(position) = self.editor_position_at(x, y) {
            let alt = unsafe { GetKeyState(VK_MENU.0 as i32) < 0 };
            if self.model.find_open || self.tree_filter_focus {
                self.prepare_overlay_switch();
                self.tree_filter_focus = false;
                self.find_hover = None;
                self.find_pressed = None;
                self.model.find_open = false;
                self.find_focus = false;
                self.goto_mode = false;
                self.overlay_composition = None;
                self.sync_tsf_focus();
            }
            if alt {
                self.column_anchor = Some(position);
                self.column_cursor = Some(position);
                self.column_selecting = true;
                self.mouse_selecting = false;
                self.render();
                return;
            }
            self.clear_column_selection();
            let shift = unsafe { GetKeyState(VK_SHIFT.0 as i32) < 0 };
            self.document.set_cursor(position, shift);
            self.mouse_selecting = true;
            self.render();
            return;
        }
        if logical_y > TITLE_HEIGHT {
            return;
        }
        if let Some(action) =
            render::title_action_at(logical_width, TITLE_HEIGHT, logical_x, logical_y)
        {
            self.title_hover = Some(action);
            self.title_pressed = Some(action);
            match action {
                render::TitleAction::Theme => self.toggle_theme(),
                render::TitleAction::Search => self.open_find(false),
                render::TitleAction::Minimize => unsafe {
                    let _ = ShowWindow(self.hwnd, SW_MINIMIZE);
                },
                render::TitleAction::Maximize => self.toggle_maximize(),
                render::TitleAction::Close => self.request_close(),
            }
        }
    }

    fn apply_status_target(&mut self, target: render::StatusTarget) {
        match target {
            render::StatusTarget::Position => self.open_goto(),
            render::StatusTarget::Selection => {
                self.sync_tsf_focus();
                self.render();
            }
            render::StatusTarget::Update => self.trigger_update_action(),
            render::StatusTarget::Info(1 | 2) => self.open_encoding_palette(),
            render::StatusTarget::Info(_) => self.open_command_palette(),
            render::StatusTarget::Settings => self.open_settings(),
            render::StatusTarget::Theme => self.toggle_theme(),
        }
    }

    fn client_cursor_kind(&mut self) -> PCWSTR {
        let mut point = POINT::default();
        unsafe {
            let _ = GetCursorPos(&mut point);
            let _ = ScreenToClient(self.hwnd, &mut point);
        }
        let x = point.x as f32 / self.scale.max(0.1);
        let y = point.y as f32 / self.scale.max(0.1);
        let width = self.target_size.0 as f32 / self.scale.max(0.1);
        let height = self.target_size.1 as f32 / self.scale.max(0.1);
        let status_top = height - STATUS_HEIGHT;
        if self.dialog.is_some() {
            return if self
                .dialog_layout()
                .and_then(|layout| layout.button_at(x, y))
                .is_some()
            {
                IDC_HAND
            } else {
                IDC_ARROW
            };
        }
        if self.settings_open {
            let mut layout = self.renderer.settings_layout(width, height);
            layout.shortcut_scroll = self.settings_scroll;
            return if layout.target_at(x, y, settings::ACTION_COUNT).is_some() {
                IDC_HAND
            } else {
                IDC_ARROW
            };
        }
        if self.command_open {
            return if self.command_hit_at(x, y, width, height).is_some() {
                IDC_HAND
            } else {
                IDC_ARROW
            };
        }
        if let Some(layout) = self.find_layout_at(x, y) {
            return match layout.target_at(x, y) {
                Some(render::FindBarTarget::Query | render::FindBarTarget::Replace) => IDC_IBEAM,
                Some(_) => IDC_HAND,
                None => IDC_ARROW,
            };
        }
        if self.sidebar_dragging || self.sidebar_edge_screen() {
            return IDC_SIZEWE;
        }
        if render::title_action_at(width, TITLE_HEIGHT, x, y).is_some()
            || render::ui_button_at(
                x,
                y,
                TITLE_HEIGHT,
                ACTIVITY_WIDTH,
                self.sidebar_visible,
                self.sidebar_width,
                status_top,
            )
            .is_some()
            || self.tab_hit_at(x, y).is_some()
            || self
                .renderer
                .status_target_at(width, status_top, STATUS_HEIGHT, x, y, &self.model)
                .is_some()
            || self.recent_hit_at(x, y).is_some()
        {
            return IDC_HAND;
        }
        if self.sidebar_visible
            && x >= ACTIVITY_WIDTH
            && x < ACTIVITY_WIDTH + self.sidebar_width
            && y >= render::SIDEBAR_TREE_Y
            && y < status_top
        {
            let index = ((y - render::SIDEBAR_TREE_Y) / render::SIDEBAR_ROW_H) as usize;
            if index < self.tree_rows.len() {
                return IDC_HAND;
            }
        }
        let pane = self
            .pane_at(x, y)
            .unwrap_or_else(|| self.active_pane_index());
        let rect = self.editor_rects()[pane];
        let code_x = rect.left + self.gutter_width() + render::EDITOR_CODE_GAP;
        if y >= rect.top
            && y < rect.bottom
                - if self.model.max_scroll_x > 0.5 {
                    12.0
                } else {
                    0.0
                }
            && x >= code_x
            && x < rect.right - 12.0
        {
            return IDC_IBEAM;
        }
        IDC_ARROW
    }

    fn sidebar_edge_screen(&self) -> bool {
        let mut point = POINT::default();
        unsafe {
            let _ = GetCursorPos(&mut point);
            let _ = ScreenToClient(self.hwnd, &mut point);
        }
        let logical_x = point.x as f32 / self.scale;
        let logical_y = point.y as f32 / self.scale;
        let status_top = self.target_size.1 as f32 / self.scale - STATUS_HEIGHT;
        self.sidebar_visible
            && logical_y >= TITLE_HEIGHT
            && logical_y < status_top
            && (logical_x - (ACTIVITY_WIDTH + self.sidebar_width)).abs() <= SIDEBAR_DRAG_EDGE
    }

    fn scrollbar_metrics(&self) -> Option<(f32, f32, f32, f32, f32)> {
        let total = if self.wrap_active() {
            self.wrap_index
                .as_ref()
                .map(WrapIndex::total_rows)
                .unwrap_or_else(|| self.document.line_count())
        } else {
            self.document.line_count()
        };
        let visible = self.visible_rows();
        if total <= visible {
            return None;
        }
        let rect = self.active_editor_rect();
        let editor_top = rect.top;
        let status_top = rect.bottom;
        let track_top = editor_top + 6.0;
        let track_height = (status_top - 6.0 - track_top).max(1.0);
        let thumb_height = (track_height * visible as f32 / total as f32)
            .max(28.0)
            .min(track_height);
        let max_scroll = total.saturating_sub(visible) as f32;
        let top = self.model.top_line.min(max_scroll as usize) as f32;
        let thumb_top = track_top + (track_height - thumb_height) * (top / max_scroll.max(1.0));
        Some((thumb_top, thumb_height, track_top, track_height, max_scroll))
    }

    fn scrollbar_thumb_at(&self, y: f32) -> bool {
        self.scrollbar_metrics()
            .is_some_and(|(thumb_top, thumb_height, _, _, _)| {
                y >= thumb_top && y < thumb_top + thumb_height
            })
    }

    fn scroll_at(&mut self, y: f32, _height: f32) {
        let Some((_, thumb_height, track_top, track_height, max_scroll)) = self.scrollbar_metrics()
        else {
            return;
        };
        let travel = (track_height - thumb_height).max(1.0);
        let fraction = ((y - track_top - thumb_height / 2.0) / travel).clamp(0.0, 1.0);
        let line = (fraction * max_scroll).round() as usize;
        if self.wrap_active() {
            if let Some(index) = &self.wrap_index {
                let logical = index.line_for_row(line);
                self.document.goto_line(logical);
                self.model.top_line = index.row_for_line(logical);
            } else {
                self.model.top_line = line;
            }
            self.sync_tsf_from_document();
        } else {
            self.document.goto_line(line);
            self.sync_tsf_from_document();
        }
        self.render();
    }

    fn editor_code_width(&self) -> f32 {
        let rect = self.active_editor_rect();
        (rect.right
            - rect.left
            - self.gutter_width()
            - render::EDITOR_CODE_GAP
            - render::EDITOR_PAD_RIGHT)
            .max(1.0)
    }

    fn hscrollbar_metrics(&self) -> Option<(f32, f32, f32, f32, f32)> {
        let max_scroll = self.model.max_scroll_x;
        if max_scroll <= 0.5 {
            return None;
        }
        let rect = self.active_editor_rect();
        let track_left = rect.left + self.gutter_width() + 6.0;
        let track_width = (rect.right - 14.0 - track_left).max(1.0);
        let code_w = self.editor_code_width();
        let content_width = code_w + max_scroll;
        let thumb_width = (track_width * (code_w / content_width))
            .max(28.0)
            .min(track_width);
        let fraction = (self.model.scroll_x / max_scroll).clamp(0.0, 1.0);
        let thumb_left = track_left + (track_width - thumb_width) * fraction;
        Some((thumb_left, thumb_width, track_left, track_width, max_scroll))
    }

    fn hscroll_at(&mut self, desired_thumb_left: f32) {
        let Some((_, thumb_width, track_left, track_width, max_scroll)) = self.hscrollbar_metrics()
        else {
            return;
        };
        let travel = (track_width - thumb_width).max(1.0);
        let fraction = ((desired_thumb_left - track_left) / travel).clamp(0.0, 1.0);
        self.model.scroll_x = fraction * max_scroll;
        self.damage = Damage::Full;
        self.render();
    }

    fn scroll_horizontal_by(&mut self, delta_px: f32) {
        if self.model.max_scroll_x <= 0.5 {
            return;
        }
        let next = (self.model.scroll_x + delta_px).clamp(0.0, self.model.max_scroll_x);
        if (next - self.model.scroll_x).abs() > 0.01 {
            self.model.scroll_x = next;
            self.damage = Damage::Full;
            self.render();
        }
    }

    fn on_mouse_move(&mut self, x: i32, y: i32) {
        if let Some((from, start_x, moved)) = self.tab_drag {
            let logical_x = x as f32 / self.scale;
            self.tab_drag = Some((from, start_x, moved || (logical_x - start_x).abs() > 4.0));
            return;
        }
        if self.scrollbar_dragging {
            let height = self.target_size.1 as f32 / self.scale;
            self.scroll_at(y as f32 / self.scale, height);
            return;
        }
        if self.hscrollbar_dragging {
            let logical_x = x as f32 / self.scale;
            self.hscroll_at(logical_x - self.hscrollbar_drag_offset);
            return;
        }
        if self.sidebar_dragging {
            let logical_x = x as f32 / self.scale;
            self.sidebar_width =
                (logical_x - ACTIVITY_WIDTH).clamp(SIDEBAR_MIN_WIDTH, SIDEBAR_MAX_WIDTH);
            self.render();
            return;
        }
        if self.dialog.is_some() {
            let logical_x = x as f32 / self.scale;
            let logical_y = y as f32 / self.scale;
            let hover = self
                .dialog_layout()
                .and_then(|layout| layout.button_at(logical_x, logical_y));
            if hover != self.dialog_hover {
                self.dialog_hover = hover;
                self.damage = Damage::Full;
                self.render();
            }
            return;
        }
        if self.column_selecting {
            if let Some(position) = self.editor_position_at(x, y) {
                self.column_cursor = Some(position);
                self.render();
            }
            return;
        }
        if self.mouse_selecting {
            if let Some(position) = self.editor_position_at(x, y) {
                self.document.set_cursor(position, true);
                self.render();
            }
            return;
        }
        let logical_x = x as f32 / self.scale;
        let logical_y = y as f32 / self.scale;
        let width = self.target_size.0 as f32 / self.scale;
        let height = self.target_size.1 as f32 / self.scale;
        if self.settings_open {
            let mut layout = self.renderer.settings_layout(width, height);
            layout.shortcut_scroll = self.settings_scroll;
            let settings_hover = layout.target_at(logical_x, logical_y, settings::ACTION_COUNT);
            if settings_hover != self.settings_hover {
                self.settings_hover = settings_hover;
                self.damage = Damage::Full;
                self.render();
            }
            return;
        }
        let find_layout = if self.command_open {
            None
        } else {
            self.find_layout_at(logical_x, logical_y)
        };
        let find_hover = find_layout.and_then(|layout| layout.target_at(logical_x, logical_y));
        let overlay = self.command_open || find_layout.is_some();
        let title_hover = if overlay {
            None
        } else {
            render::title_action_at(width, TITLE_HEIGHT, logical_x, logical_y)
        };
        let ui_hover = if overlay || self.project_search.is_some() {
            None
        } else {
            render::ui_button_at(
                logical_x,
                logical_y,
                TITLE_HEIGHT,
                ACTIVITY_WIDTH,
                self.sidebar_visible,
                self.sidebar_width,
                height - STATUS_HEIGHT,
            )
        };
        let status_hover = if overlay {
            None
        } else {
            self.renderer.status_target_at(
                width,
                height - STATUS_HEIGHT,
                STATUS_HEIGHT,
                logical_x,
                logical_y,
                &self.model,
            )
        };
        let scrollbar_hover = !overlay
            && logical_x >= width - 12.0
            && logical_y >= TITLE_HEIGHT + TABBAR_HEIGHT
            && logical_y < height - STATUS_HEIGHT;
        let sidebar_w = if self.sidebar_visible {
            self.sidebar_width
        } else {
            0.0
        };
        let hscrollbar_hover = !overlay
            && self.model.max_scroll_x > 0.5
            && logical_y >= height - STATUS_HEIGHT - 12.0
            && logical_y < height - STATUS_HEIGHT
            && logical_x >= ACTIVITY_WIDTH + sidebar_w + self.gutter_width()
            && logical_x < width - 12.0;
        let (hovered, hovered_close) = match self.tab_hit_at(logical_x, logical_y) {
            Some(TabHit::Tab(index)) => (Some(index), false),
            Some(TabHit::Close(index)) => (Some(index), true),
            Some(TabHit::Plus) | None => (None, false),
        };
        if find_hover != self.find_hover
            || scrollbar_hover != self.scrollbar_hover
            || hscrollbar_hover != self.hscrollbar_hover
            || hovered != self.hover_tab
            || hovered_close != self.hover_tab_close
            || title_hover != self.title_hover
            || ui_hover != self.ui_hover
            || status_hover != self.status_hover
        {
            self.find_hover = find_hover;
            self.scrollbar_hover = scrollbar_hover;
            self.hscrollbar_hover = hscrollbar_hover;
            self.hover_tab = hovered;
            self.hover_tab_close = hovered_close;
            self.title_hover = title_hover;
            self.ui_hover = ui_hover;
            self.status_hover = status_hover;
            self.damage = Damage::Full;
            self.render();
        }
    }

    fn finish_mouse_selection(&mut self) {
        self.mouse_selecting = false;
        let find_pressed = self.find_pressed.take();
        if self.tab_drag.is_some() {
            self.finish_tab_drag();
            return;
        }
        if self.dialog.is_some() {
            let pressed = self.dialog_pressed.take();
            if let Some(index) = pressed {
                if self.dialog_hover == Some(index) {
                    self.activate_dialog(index);
                    return;
                }
            }
            self.damage = Damage::Full;
            self.render();
            return;
        }
        let pressed_settings = self.settings_pressed.take();
        let ui_pressed = self.ui_pressed.take();
        let title_pressed = self.title_pressed.take();
        let had_press = find_pressed.is_some()
            || pressed_settings.is_some()
            || ui_pressed.is_some()
            || title_pressed.is_some();
        if pressed_settings == Some(render::SettingsTarget::Close)
            && self.settings_open
            && self.settings_hover == Some(render::SettingsTarget::Close)
        {
            self.close_settings();
            return;
        }
        if self.scrollbar_dragging {
            self.scrollbar_dragging = false;
            unsafe {
                let _ = ReleaseCapture();
            }
            self.render();
            return;
        }
        if self.hscrollbar_dragging {
            self.hscrollbar_dragging = false;
            unsafe {
                let _ = ReleaseCapture();
            }
            self.render();
            return;
        }
        if self.sidebar_dragging {
            self.sidebar_dragging = false;
            unsafe {
                let _ = ReleaseCapture();
            }
            self.settings.sidebar_width = self.sidebar_width.round() as u32;
            self.persist_settings();
            self.render();
            return;
        }
        if had_press {
            self.damage = Damage::Full;
            self.render();
        }
        if !self.column_selecting {
            return;
        }
        self.column_selecting = false;
        if let Some(((start_line, start_column), (end_line, end_column))) = self.column_selection()
        {
            if start_line == end_line && start_column == end_column {
                self.column_anchor = None;
                self.column_cursor = None;
                self.document
                    .toggle_extra_cursor(nib_core::Position::new(start_line, start_column));
            } else {
                self.document.clear_extra_cursors();
            }
        }
        self.render();
    }

    fn tab_hit_at(&self, x: f32, y: f32) -> Option<TabHit> {
        let logical_width = self.target_size.0 as f32 / self.scale;
        tab_hit_layout_scroll(
            x,
            y,
            logical_width,
            self.sidebar_visible,
            self.sidebar_width,
            self.tabs.len(),
            self.tab_scroll,
        )
    }

    fn recent_hit_at(&self, x: f32, y: f32) -> Option<usize> {
        if !self
            .model
            .document
            .as_ref()
            .is_some_and(|document| document.welcome)
        {
            return None;
        }
        let rect = self.active_editor_rect();
        welcome_recent_hit(
            x,
            y,
            rect.left,
            rect.right,
            rect.top,
            rect.bottom,
            self.recent.len(),
        )
    }

    fn column_selection(&self) -> Option<((usize, usize), (usize, usize))> {
        let anchor = self.column_anchor?;
        let cursor = self.column_cursor?;
        Some(((anchor.line, anchor.column), (cursor.line, cursor.column)))
    }

    fn column_bounds(&self) -> Option<(usize, usize, usize, usize)> {
        let ((start_line, start_column), (end_line, end_column)) = self.column_selection()?;
        Some((
            start_line.min(end_line),
            start_line.max(end_line),
            start_column.min(end_column),
            start_column.max(end_column),
        ))
    }

    fn column_ranges(&self) -> Vec<(usize, usize)> {
        let Some((start_line, end_line, start_column, end_column)) = self.column_bounds() else {
            return Vec::new();
        };
        let mut ranges = Vec::new();
        for line in start_line..=end_line {
            let Some(line_start) = self.document.line_start_offset(line) else {
                continue;
            };
            let length = self.document.line_len_chars(line);
            let start = start_column.min(length);
            let end = end_column.min(length);
            ranges.push((line_start + start, line_start + end));
        }
        ranges
    }

    fn column_text(&self) -> Option<String> {
        let (start_line, end_line, start_column, end_column) = self.column_bounds()?;
        let mut lines = Vec::new();
        for line in start_line..=end_line {
            let text = self.document.line_text(line);
            let length = text.chars().count();
            let start = start_column.min(length);
            let end = end_column.min(length);
            lines.push(
                text.chars()
                    .skip(start)
                    .take(end - start)
                    .collect::<String>(),
            );
        }
        Some(lines.join("\n"))
    }

    fn clear_column_selection(&mut self) {
        self.column_anchor = None;
        self.column_cursor = None;
        self.column_selecting = false;
    }

    fn insert_at_columns(&mut self, text: &str) {
        let ranges = self.column_ranges();
        if ranges.is_empty() {
            return;
        }
        if self.document.apply_multi_replace(&ranges, text, 0) {
            self.sync_tsf_from_document();
        }
        self.clear_column_selection();
        self.render();
    }

    fn delete_column(&mut self, backspace: bool) {
        let Some((start_line, end_line, start_column, end_column)) = self.column_bounds() else {
            return;
        };
        let mut ranges = Vec::new();
        for line in start_line..=end_line {
            let Some(line_start) = self.document.line_start_offset(line) else {
                continue;
            };
            let length = self.document.line_len_chars(line);
            let start = start_column.min(length);
            let end = end_column.min(length);
            if start != end {
                ranges.push((line_start + start, line_start + end));
            } else if backspace && start > 0 {
                ranges.push((line_start + start - 1, line_start + start));
            } else if !backspace && start < length {
                ranges.push((line_start + start, line_start + start + 1));
            }
        }
        if !ranges.is_empty() && self.document.apply_multi_replace(&ranges, "", 0) {
            self.sync_tsf_from_document();
        }
        self.clear_column_selection();
        self.render();
    }

    fn find_layout_at(&self, x: f32, y: f32) -> Option<render::FindBarLayout> {
        if !self.model.find_open {
            return None;
        }
        let width = self.target_size.0 as f32 / self.scale;
        let layout = self.renderer.find_bar_layout(width, self.find_replace_mode);
        layout.contains(x, y).then_some(layout)
    }

    fn command_layout(&self, width: f32, height: f32) -> render::CommandLayout {
        let count = self.command_count();
        self.renderer
            .command_layout(width, height, count, self.command_selected)
    }

    fn command_contains(&self, x: f32, y: f32, width: f32, height: f32) -> bool {
        let layout = self.command_layout(width, height);
        x >= layout.x
            && x < layout.x + layout.width
            && y >= layout.y
            && y < layout.y + layout.height
    }

    fn command_hit_at(&self, x: f32, y: f32, width: f32, height: f32) -> Option<usize> {
        let layout = self.command_layout(width, height);
        if x < layout.x
            || x >= layout.x + layout.width
            || y < layout.row_top
            || y >= layout.y + layout.height
        {
            return None;
        }
        let row = ((y - layout.row_top) / layout.row_height) as usize;
        (row < layout.count.min(8)).then_some(layout.first + row)
    }

    fn settings_hit_at(&self, x: f32, y: f32, width: f32, height: f32) -> Option<usize> {
        let mut layout = self.renderer.settings_layout(width, height);
        layout.shortcut_scroll = self.settings_scroll;
        if x < layout.x
            || x >= layout.x + layout.width
            || y < layout.y + layout.header_height
            || y >= layout.y + layout.height
        {
            return None;
        }
        if (layout.theme_top..layout.theme_top + layout.row_height).contains(&y) {
            return Some(0);
        }
        if (layout.font_top..layout.font_top + layout.row_height).contains(&y) {
            return Some(1);
        }
        if (layout.line_top..layout.line_top + layout.row_height).contains(&y) {
            return Some(2);
        }
        if y < layout.shortcut_top {
            return None;
        }
        if y >= layout.update_top - 26.0 {
            return None;
        }
        let row = ((y - layout.shortcut_top + layout.shortcut_scroll.max(0.0))
            / layout.shortcut_row_height) as usize;
        let column = if x < layout.x + 24.0 + layout.column_width {
            0
        } else {
            1
        };
        let index = 3 + row * 2 + column;
        (index < 3 + settings::ACTION_COUNT).then_some(index)
    }

    fn apply_settings_click(&mut self, index: usize, x: f32, layout: render::SettingsLayout) {
        let (count, width) = match index {
            0 => (2, 72.0),
            1 => (5, 30.0),
            _ => (5, 46.0),
        };
        let total = count as f32 * width + (count - 1) as f32 * 4.0;
        let start = layout.x + layout.width - 12.0 - total;
        if x < start {
            return;
        }
        let slot = (((x - start) / (width + 4.0)).floor() as usize).min(count - 1);
        match index {
            0 => {
                let dark = slot == 1;
                if self.settings.dark != dark {
                    self.toggle_theme();
                }
            }
            1 => {
                self.settings.font_size = FONT_PRESETS[slot];
                self.font_size = self.settings.font_size;
                let (line_height, advance) = render::editor_metrics(self.font_size);
                self.line_height = line_height;
                self.mono_advance = advance;
                self.max_content_px = 0.0;
                self.persist_settings();
                self.render();
            }
            _ => {
                self.settings.line_width = LINE_WIDTH_PRESETS[slot];
                self.line_width = self.settings.line_width;
                self.persist_settings();
                self.render();
            }
        }
    }

    fn focus_find_field(&mut self, field: FindField) {
        let changed = !self.find_focus || self.find_field != field || self.tree_filter_focus;
        if changed {
            self.prepare_overlay_switch();
            self.tree_filter_focus = false;
            self.find_focus = true;
            self.find_field = field;
        }
        self.sync_tsf_focus();
        if changed {
            self.sync_tsf_overlay();
        }
    }

    fn apply_find_hit(&mut self, hit: render::FindBarTarget) {
        if hit == render::FindBarTarget::Close {
            self.close_find();
            return;
        }
        let field = match hit {
            render::FindBarTarget::Query => FindField::Query,
            render::FindBarTarget::Replace => FindField::Replace,
            _ => self.find_field,
        };
        self.focus_find_field(field);
        match hit {
            render::FindBarTarget::Query | render::FindBarTarget::Replace => self.render(),
            render::FindBarTarget::Previous => self.find_previous(),
            render::FindBarTarget::Next => self.find_next(),
            render::FindBarTarget::Close => unreachable!(),
            render::FindBarTarget::ToggleCase => {
                self.find_options.case_sensitive = !self.find_options.case_sensitive;
                self.refresh_find_matches();
                self.render();
            }
            render::FindBarTarget::ToggleWord => {
                self.find_options.whole_word = !self.find_options.whole_word;
                self.refresh_find_matches();
                self.render();
            }
            render::FindBarTarget::ToggleRegex => {
                self.find_options.regex = !self.find_options.regex;
                self.refresh_find_matches();
                self.render();
            }
            render::FindBarTarget::ReplaceOne => self.replace_current(),
            render::FindBarTarget::ReplaceAll => self.replace_all(),
        }
    }

    fn on_mouse_wheel(&mut self, delta: i16) {
        if self.dialog.is_some() || self.command_open {
            return;
        }
        if self.settings_open {
            let (_, max_scroll) = self.settings_shortcut_viewport();
            let step = (delta as f32 / 120.0) * 56.0;
            self.settings_scroll = (self.settings_scroll - step).clamp(0.0, max_scroll);
            self.damage = Damage::Full;
            self.render();
            return;
        }
        let mut point = POINT::default();
        unsafe {
            let _ = GetCursorPos(&mut point);
            let _ = ScreenToClient(self.hwnd, &mut point);
        }
        let logical_x = point.x as f32 / self.scale;
        let logical_y = point.y as f32 / self.scale;
        if let Some(pane) = self.pane_at(logical_x, logical_y) {
            if pane != self.active_pane_index() {
                self.switch_active_pane(pane);
            }
        }
        let width = self.target_size.0 as f32 / self.scale;
        let (strip_left, strip_right) = render::tab_strip_bounds(width);
        if logical_x >= strip_left
            && logical_x < strip_right
            && (0.0..TITLE_HEIGHT).contains(&logical_y)
        {
            self.scroll_tabs(delta);
            return;
        }
        let shift = unsafe { GetKeyState(VK_SHIFT.0 as i32) < 0 };
        if shift {
            let delta_px = -(delta as f32 / 120.0) * self.mono_advance * 8.0;
            self.scroll_horizontal_by(delta_px);
            return;
        }
        let steps = (delta as i32 / 120) * 3;
        if steps == 0 {
            return;
        }
        for _ in 0..steps.unsigned_abs() {
            if steps > 0 {
                if self.wrap_active() {
                    self.move_wrap_vertical(-1, false);
                } else {
                    self.document.move_up(false);
                }
            } else {
                if self.wrap_active() {
                    self.move_wrap_vertical(1, false);
                } else {
                    self.document.move_down(false);
                }
            }
        }
        self.render();
    }

    fn scroll_tabs(&mut self, delta: i16) {
        let width = self.target_size.0 as f32 / self.scale;
        let count = self.tabs.len();
        if count == 0 {
            return;
        }
        let (strip_left, strip_right) = render::tab_strip_bounds(width);
        let viewport = (strip_right - strip_left).max(0.0);
        let tab_w = render::tab_width(viewport, count);
        let gap = 4.0;
        let total = count as f32 * (tab_w + gap) - gap;
        let max_scroll = (total - viewport).max(0.0);
        let step = (delta as f32 / 120.0) * (tab_w + gap) * 0.75;
        self.tab_scroll = (self.tab_scroll - step).clamp(0.0, max_scroll);
        self.damage = Damage::Full;
        self.render();
    }

    fn on_mouse_hwheel(&mut self, delta: i16) {
        if self.dialog.is_some() || self.settings_open || self.command_open {
            return;
        }
        let delta_px = (delta as f32 / 120.0) * self.mono_advance * 6.0;
        self.scroll_horizontal_by(delta_px);
    }

    fn editor_position_at(&mut self, x: i32, y: i32) -> Option<nib_core::Position> {
        if self.model.mode == Mode::Virtual {
            return None;
        }
        let logical_x = x as f32 / self.scale;
        let logical_y = y as f32 / self.scale;
        let rect = self.active_editor_rect();
        let code_x = rect.left + self.gutter_width() + render::EDITOR_CODE_GAP;
        if logical_y < rect.top || logical_y >= rect.bottom || logical_x < code_x {
            return None;
        }
        let content_top = rect.top + render::EDITOR_PAD_TOP;
        let max_row = self.visible_rows().saturating_sub(1);
        let row = if logical_y < content_top {
            0
        } else {
            (((logical_y - content_top) / self.line_height).floor() as usize).min(max_row)
        };
        if self.wrap_active() {
            if let Some(index) = &self.wrap_index {
                let visual_row = self.model.top_line + row;
                let line = index.line_for_row(visual_row);
                let line_row = index.row_for_line(line);
                let text = self.document.line_text(line);
                let segments = wrap::segments_for_line(&text, index.width_cells);
                let segment = segments
                    .get(visual_row.saturating_sub(line_row))
                    .copied()
                    .unwrap_or_else(|| {
                        segments
                            .last()
                            .copied()
                            .unwrap_or(wrap::WrapSegment { start: 0, end: 0 })
                    });
                let segment_text = line_segment_text(&text, segment.start, segment.end);
                let column = segment.start
                    + self.renderer.column_for_x(
                        &segment_text,
                        logical_x - code_x,
                        self.font_size,
                        self.mono_advance,
                    );
                return Some(nib_core::Position::new(line, column));
            }
        }
        let line = (self.model.top_line + row).min(self.document.line_count().saturating_sub(1));
        let text = self.document.line_text(line);
        let column = self.renderer.column_for_x(
            &text,
            logical_x - code_x + self.model.scroll_x,
            self.font_size,
            self.mono_advance,
        );
        Some(nib_core::Position::new(line, column))
    }

    fn fold_marker_at(&self, x: f32, y: f32) -> Option<usize> {
        let rect = self.active_editor_rect();
        let content_top = rect.top + render::EDITOR_PAD_TOP;
        let content_bottom = rect.bottom - render::EDITOR_PAD_BOTTOM;
        let gutter_w = self.gutter_width();
        if y < content_top
            || y >= content_bottom
            || x < rect.left + gutter_w - 20.0
            || x >= rect.left + gutter_w
        {
            return None;
        }
        let row = ((y - content_top) / self.line_height).floor() as usize;
        if row >= self.visible_rows() {
            return None;
        }
        let visual_row = self.model.top_line + row;
        let line = if self.wrap_active() {
            self.wrap_index
                .as_ref()
                .map(|index| index.line_for_row(visual_row))
                .unwrap_or(visual_row)
        } else {
            visual_row
        };
        self.fold.range_starting_at(line).is_some().then_some(line)
    }

    fn hit_test(&self, x: i32, y: i32) -> LRESULT {
        let border = (6.0 * self.scale).round() as i32;
        let mut rect = RECT::default();
        unsafe {
            let _ = GetWindowRect(self.hwnd, &mut rect);
        }
        let left = x >= rect.left && x < rect.left + border;
        let right = x >= rect.right - border && x < rect.right;
        let top = y >= rect.top && y < rect.top + border;
        let bottom = y >= rect.bottom - border && y < rect.bottom;
        let code = if top && left {
            HTTOPLEFT
        } else if top && right {
            HTTOPRIGHT
        } else if bottom && left {
            HTBOTTOMLEFT
        } else if bottom && right {
            HTBOTTOMRIGHT
        } else if left {
            HTLEFT
        } else if right {
            HTRIGHT
        } else if top {
            HTTOP
        } else if bottom {
            HTBOTTOM
        } else {
            let logical_width = (rect.right - rect.left) as f32 / self.scale.max(0.1);
            let logical_x = (x - rect.left) as f32 / self.scale.max(0.1);
            let logical_y = (y - rect.top) as f32 / self.scale.max(0.1);
            if logical_y < TITLE_HEIGHT
                && render::title_action_at(logical_width, TITLE_HEIGHT, logical_x, logical_y)
                    .is_none()
                && self.tab_hit_at(logical_x, logical_y).is_none()
            {
                HTCAPTION
            } else {
                HTCLIENT
            }
        };
        LRESULT(code as isize)
    }

    fn write_summary(&self) {
        let Ok(path) = std::env::var("NIB_PROBE_SUMMARY") else {
            return;
        };
        let mut frames = self.frame_ms.clone();
        frames.sort_by(|a, b| a.total_cmp(b));
        let mut keys = self.key_ms.clone();
        keys.sort_by(|a, b| a.total_cmp(b));
        let mut renders = self.render_ms.clone();
        renders.sort_by(|a, b| a.total_cmp(b));
        let mut input_renders = self.input_render_ms.clone();
        input_renders.sort_by(|a, b| a.total_cmp(b));
        let mut pres = self.pre_ms.clone();
        pres.sort_by(|a, b| a.total_cmp(b));
        let mut syncs = self.sync_ms.clone();
        syncs.sort_by(|a, b| a.total_cmp(b));
        let mut draws = self.draw_ms.clone();
        draws.sort_by(|a, b| a.total_cmp(b));
        let mut tsfs = self.tsf_ms.clone();
        tsfs.sort_by(|a, b| a.total_cmp(b));
        let mut flushes = self.flush_ms.clone();
        flushes.sort_by(|a, b| a.total_cmp(b));
        let mut blits = self.blit_ms.clone();
        blits.sort_by(|a, b| a.total_cmp(b));
        let startup_ms = self
            .phases
            .iter()
            .rev()
            .find(|(name, _)| *name == "first_frame")
            .map(|(_, value)| *value)
            .unwrap_or(0.0);
        let percentile = |values: &[f64], q: f64| -> f64 {
            if values.is_empty() {
                return 0.0;
            }
            let index = ((values.len() - 1) as f64 * q).round() as usize;
            values[index]
        };
        let first = self
            .first_frame_unix_ms
            .map(|value| value.to_string())
            .unwrap_or_else(|| "null".to_string());
        let mode = match self.model.mode {
            Mode::Shell => "Document",
            Mode::Virtual => "Virtual",
            Mode::Ime => "Ime",
        };
        let (set_text_calls, window_resets, composition_starts, composition_updates, tsf_calls) =
            if let Some(state) = &self.state {
                let state = state.borrow();
                (
                    state.set_text_calls,
                    state.window_resets,
                    state.composition_starts,
                    state.composition_updates,
                    state.calls,
                )
            } else {
                (0, 0, 0, 0, 0)
            };
        let total = if self.model.mode == Mode::Virtual {
            VIRTUAL_TOTAL
        } else {
            self.document.line_count()
        };
        let extra = format!(
            "mode={mode};total={total};rows={VIRTUAL_ROWS};line_fetches={};scale={:.2};renderer=Direct2D-{};tsf={};set_text_calls={set_text_calls};tsf_window_resets={window_resets};composition_starts={composition_starts};composition_updates={composition_updates};tsf_calls={tsf_calls};syntax={};syntax_parse_ms={:.3};syntax_spans={};syntax_reuse_tree={};syntax_requests={};syntax_text_copies={};tsf_error={}",
            self.line_fetches,
            self.scale,
            if self.params.render_dc { "dc" } else if self.params.render_software { "software" } else { "hardware" },
            if self.tsf.is_some() { "ready" } else { "off" },
            self.syntax_language
                .map(LanguageId::label)
                .unwrap_or("Plain Text"),
            self.syntax_parse_ms,
            self.syntax_spans,
            self.syntax_reuse_tree,
            self.syntax_requests,
            self.syntax_text_copies,
            self.tsf_error
                .as_deref()
                .unwrap_or("none")
                .replace([';', '"', '\n'], " ")
        );
        let memory = self
            .memory
            .iter()
            .map(|(name, private_mb, ws_mb)| {
                format!(
                    "{{\"name\":\"{name}\",\"private_mb\":{private_mb:.2},\"ws_mb\":{ws_mb:.2}}}"
                )
            })
            .collect::<Vec<_>>()
            .join(",");
        let (private_mb, ws_mb) = self
            .memory
            .last()
            .map(|(_, private_mb, ws_mb)| (*private_mb, *ws_mb))
            .unwrap_or((0.0, 0.0));
        let json = format!(
            "{{\"first_frame_unix_ms\":{first},\"pre_main_ms\":{:.3},\"startup_ms\":{startup_ms:.3},\"frames\":{},\"p50_ms\":{:.3},\"p95_ms\":{:.3},\"p99_ms\":{:.3},\"max_ms\":{:.3},\"render_p50_ms\":{:.3},\"render_p95_ms\":{:.3},\"input_render_p50_ms\":{:.3},\"input_render_p95_ms\":{:.3},\"pre_p50_ms\":{:.3},\"pre_p95_ms\":{:.3},\"sync_p50_ms\":{:.3},\"sync_p95_ms\":{:.3},\"draw_p50_ms\":{:.3},\"draw_p95_ms\":{:.3},\"tsf_p50_ms\":{:.3},\"tsf_p95_ms\":{:.3},\"flush_p50_ms\":{:.3},\"flush_p95_ms\":{:.3},\"blit_p50_ms\":{:.3},\"blit_p95_ms\":{:.3},\"inputs\":{},\"key_p50_ms\":{:.3},\"key_p95_ms\":{:.3},\"key_max_ms\":{:.3},\"private_mb\":{private_mb:.2},\"ws_mb\":{ws_mb:.2},\"memory\":[{memory}],\"extra\":\"{}\"}}\n",
            self.pre_main_ms,
            frames.len(),
            percentile(&frames, 0.50),
            percentile(&frames, 0.95),
            percentile(&frames, 0.99),
            frames.last().copied().unwrap_or(0.0),
            percentile(&renders, 0.50),
            percentile(&renders, 0.95),
            percentile(&input_renders, 0.50),
            percentile(&input_renders, 0.95),
            percentile(&pres, 0.50),
            percentile(&pres, 0.95),
            percentile(&syncs, 0.50),
            percentile(&syncs, 0.95),
            percentile(&draws, 0.50),
            percentile(&draws, 0.95),
            percentile(&tsfs, 0.50),
            percentile(&tsfs, 0.95),
            percentile(&flushes, 0.50),
            percentile(&flushes, 0.95),
            percentile(&blits, 0.50),
            percentile(&blits, 0.95),
            keys.len(),
            percentile(&keys, 0.50),
            percentile(&keys, 0.95),
            keys.last().copied().unwrap_or(0.0),
            extra
        );
        if let Some(parent) = Path::new(&path).parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let _ = std::fs::write(path, json);
        if let Ok(path) = std::env::var("NIB_PHASE_SUMMARY") {
            if let Some(parent) = Path::new(&path).parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let items = self
                .phases
                .iter()
                .map(|(name, ms)| format!("{{\"name\":\"{name}\",\"ms\":{ms:.3}}}"))
                .collect::<Vec<_>>()
                .join(",");
            let _ = std::fs::write(path, format!("[{items}]\n"));
        }
    }
}

fn sanitize_single_line_paste(text: &str, goto: bool) -> String {
    text.chars()
        .filter(|&ch| ch != '\r' && ch != '\n' && (!goto || ch.is_ascii_digit()))
        .collect()
}

fn set_clipboard_text(hwnd: HWND, text: &str) -> Result<(), String> {
    let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        OpenClipboard(Some(hwnd)).map_err(|error| format!("打开剪贴板失败: {error}"))?;
        let _ = EmptyClipboard();
        let global = GlobalAlloc(GMEM_MOVEABLE, wide.len() * 2)
            .map_err(|error| format!("分配剪贴板内存失败: {error}"))?;
        let pointer = GlobalLock(global) as *mut u16;
        if pointer.is_null() {
            let _ = CloseClipboard();
            return Err("锁定剪贴板内存失败".to_string());
        }
        std::ptr::copy_nonoverlapping(wide.as_ptr(), pointer, wide.len());
        let _ = GlobalUnlock(global);
        let result = SetClipboardData(CF_UNICODETEXT.0 as u32, Some(HANDLE(global.0)));
        let _ = CloseClipboard();
        result
            .map(|_| ())
            .map_err(|error| format!("写入剪贴板失败: {error}"))
    }
}

fn get_clipboard_text(hwnd: HWND) -> Result<String, String> {
    unsafe {
        OpenClipboard(Some(hwnd)).map_err(|error| format!("打开剪贴板失败: {error}"))?;
        let handle = match GetClipboardData(CF_UNICODETEXT.0 as u32) {
            Ok(handle) => handle,
            Err(error) => {
                let _ = CloseClipboard();
                return Err(format!("剪贴板没有文本: {error}"));
            }
        };
        let pointer = GlobalLock(HGLOBAL(handle.0)) as *const u16;
        if pointer.is_null() {
            let _ = CloseClipboard();
            return Err("锁定剪贴板内存失败".to_string());
        }
        let mut length = 0;
        while *pointer.add(length) != 0 {
            length += 1;
        }
        let text = String::from_utf16_lossy(std::slice::from_raw_parts(pointer, length));
        let _ = GlobalUnlock(HGLOBAL(handle.0));
        let _ = CloseClipboard();
        Ok(text)
    }
}

fn dialog_filter() -> Vec<u16> {
    "Text Files\0*.txt;*.rs;*.md;*.toml;*.log\0All Files\0*.*\0\0"
        .encode_utf16()
        .collect()
}

fn wide_to_string(buffer: &[u16]) -> String {
    let length = buffer
        .iter()
        .position(|unit| *unit == 0)
        .unwrap_or(buffer.len());
    String::from_utf16_lossy(&buffer[..length])
}

fn dropped_paths(hdrop: HDROP) -> Vec<PathBuf> {
    let count = unsafe { DragQueryFileW(hdrop, u32::MAX, None) };
    let mut paths = Vec::with_capacity(count as usize);
    for index in 0..count {
        let length = unsafe { DragQueryFileW(hdrop, index, None) } as usize;
        if length == 0 {
            continue;
        }
        let mut buffer = vec![0u16; length + 1];
        let written = unsafe { DragQueryFileW(hdrop, index, Some(&mut buffer)) };
        if written == 0 {
            continue;
        }
        paths.push(PathBuf::from(wide_to_string(&buffer)));
    }
    paths
}

fn paths_equal(left: &Path, right: &Path) -> bool {
    if left == right {
        return true;
    }
    fn comparable(path: &Path) -> String {
        let text = path.to_string_lossy();
        let text = text.strip_prefix(r"\\?\").unwrap_or(&text);
        let mut text = text.replace('/', "\\");
        if text.len() > 3 {
            text.truncate(text.trim_end_matches('\\').len());
        }
        text
    }
    comparable(left).eq_ignore_ascii_case(&comparable(right))
}

fn pick_open_file(hwnd: HWND) -> Option<PathBuf> {
    let mut file = vec![0u16; 1024];
    let filter = dialog_filter();
    let title: Vec<u16> = "打开文件\0".encode_utf16().collect();
    let mut dialog = OPENFILENAMEW {
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: hwnd,
        lpstrFilter: PCWSTR(filter.as_ptr()),
        lpstrFile: PWSTR(file.as_mut_ptr()),
        nMaxFile: file.len() as u32,
        lpstrTitle: PCWSTR(title.as_ptr()),
        Flags: OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_HIDEREADONLY,
        ..Default::default()
    };
    if !unsafe { GetOpenFileNameW(&mut dialog) }.as_bool() {
        return None;
    }
    Some(PathBuf::from(wide_to_string(&file)))
}

fn pick_folder(hwnd: HWND) -> Option<PathBuf> {
    unsafe {
        let dialog: IFileOpenDialog =
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let options = dialog.GetOptions().unwrap_or_default();
        let _ = dialog.SetOptions(options | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM);
        let _ = dialog.SetTitle(windows::core::w!("选择文件夹"));
        if dialog.Show(Some(hwnd)).is_err() {
            return None;
        }
        let item = dialog.GetResult().ok()?;
        let name = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let value = name.to_string().ok()?;
        CoTaskMemFree(Some(name.0 as *const _));
        Some(PathBuf::from(value))
    }
}

fn pick_save_file(hwnd: HWND, initial: Option<&Path>) -> Option<PathBuf> {
    let mut file = vec![0u16; 1024];
    let name = initial
        .and_then(|path| path.file_name())
        .and_then(|name| name.to_str())
        .unwrap_or("untitled.txt");
    for (slot, unit) in file.iter_mut().zip(name.encode_utf16()) {
        *slot = unit;
    }
    let filter = dialog_filter();
    let title: Vec<u16> = "另存为\0".encode_utf16().collect();
    let mut dialog = OPENFILENAMEW {
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: hwnd,
        lpstrFilter: PCWSTR(filter.as_ptr()),
        lpstrFile: PWSTR(file.as_mut_ptr()),
        nMaxFile: file.len() as u32,
        lpstrTitle: PCWSTR(title.as_ptr()),
        Flags: OFN_OVERWRITEPROMPT | OFN_PATHMUSTEXIST | OFN_HIDEREADONLY,
        lpstrDefExt: windows::core::w!("txt"),
        ..Default::default()
    };
    if !unsafe { GetSaveFileNameW(&mut dialog) }.as_bool() {
        return None;
    }
    Some(PathBuf::from(wide_to_string(&file)))
}

fn keyword_rules_filter() -> Vec<u16> {
    "Nib / Portix Keyword Rules (*.toml;*.json)\0*.toml;*.json\0All Files\0*.*\0\0"
        .encode_utf16()
        .collect()
}

fn keyword_rules_export_filter() -> Vec<u16> {
    "Nib Keyword Rules (*.toml)\0*.toml\0Portix Keyword Rules (*.json)\0*.json\0All Files\0*.*\0\0"
        .encode_utf16()
        .collect()
}

fn pick_keyword_rules_open(hwnd: HWND) -> Option<PathBuf> {
    let mut file = vec![0u16; 1024];
    let filter = keyword_rules_filter();
    let title: Vec<u16> = "导入关键词高亮规则\0".encode_utf16().collect();
    let mut dialog = OPENFILENAMEW {
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: hwnd,
        lpstrFilter: PCWSTR(filter.as_ptr()),
        lpstrFile: PWSTR(file.as_mut_ptr()),
        nMaxFile: file.len() as u32,
        lpstrTitle: PCWSTR(title.as_ptr()),
        Flags: OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_HIDEREADONLY,
        ..Default::default()
    };
    if !unsafe { GetOpenFileNameW(&mut dialog) }.as_bool() {
        return None;
    }
    Some(PathBuf::from(wide_to_string(&file)))
}

fn pick_keyword_rules_save(hwnd: HWND, initial: Option<&Path>) -> Option<PathBuf> {
    let mut file = vec![0u16; 1024];
    let name = initial
        .and_then(|path| path.file_name())
        .and_then(|name| name.to_str())
        .unwrap_or("keyword-highlights.toml");
    for (slot, unit) in file.iter_mut().zip(name.encode_utf16()) {
        *slot = unit;
    }
    let filter = keyword_rules_export_filter();
    let title: Vec<u16> = "导出关键词高亮规则\0".encode_utf16().collect();
    let mut dialog = OPENFILENAMEW {
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: hwnd,
        lpstrFilter: PCWSTR(filter.as_ptr()),
        lpstrFile: PWSTR(file.as_mut_ptr()),
        nMaxFile: file.len() as u32,
        lpstrTitle: PCWSTR(title.as_ptr()),
        nFilterIndex: 1,
        Flags: OFN_OVERWRITEPROMPT | OFN_PATHMUSTEXIST | OFN_HIDEREADONLY,
        ..Default::default()
    };
    if !unsafe { GetSaveFileNameW(&mut dialog) }.as_bool() {
        return None;
    }
    let mut path = PathBuf::from(wide_to_string(&file));
    if path
        .extension()
        .and_then(|extension| extension.to_str())
        .is_none_or(|extension| extension.is_empty())
    {
        path.set_extension(if dialog.nFilterIndex == 2 {
            "json"
        } else {
            "toml"
        });
    }
    Some(path)
}

fn kill_all_timers(hwnd: HWND) {
    for id in ALL_TIMERS {
        unsafe {
            let _ = KillTimer(Some(hwnd), id);
        }
    }
}

struct WindowDataGuard {
    hwnd: HWND,
    pointer: isize,
}

impl Drop for WindowDataGuard {
    fn drop(&mut self) {
        unsafe {
            SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, self.pointer);
        }
    }
}

unsafe extern "system" fn wndproc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let pointer = unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) };
    if pointer == 0 {
        if message == WM_DESTROY {
            kill_all_timers(hwnd);
            if unregister_window(hwnd) == 0 {
                unsafe {
                    PostQuitMessage(0);
                }
            }
        }
        return unsafe { DefWindowProcW(hwnd, message, wparam, lparam) };
    }
    let _guard = WindowDataGuard { hwnd, pointer };
    let app = unsafe { &mut *(pointer as *mut App) };
    match message {
        WM_PAINT => {
            let mut paint = PAINTSTRUCT::default();
            let _ = unsafe { BeginPaint(hwnd, &mut paint) };
            app.render();
            let _ = unsafe { EndPaint(hwnd, &paint) };
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_GETMINMAXINFO => {
            apply_work_area_minmax(hwnd, lparam);
            LRESULT(0)
        }
        WM_SIZE => {
            app.target = None;
            app.renderer.release_target_resources();
            app.render();
            LRESULT(0)
        }
        WM_DPICHANGED => {
            app.target = None;
            app.dc_surface = None;
            app.renderer.release_target_resources();
            unsafe {
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
            LRESULT(0)
        }
        WM_TIMER => {
            app.on_timer(wparam.0);
            LRESULT(0)
        }
        WM_CHAR => {
            app.on_char(wparam.0 as u32);
            LRESULT(0)
        }
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            app.on_key(wparam.0 as u32);
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let x = (lparam.0 & 0xFFFF) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            unsafe {
                let _ = SetFocus(Some(hwnd));
            }
            if unsafe { GetFocus() == hwnd } {
                app.window_focused = true;
                app.sync_tsf_focus();
            }
            app.on_click(x, y);
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let x = (lparam.0 & 0xFFFF) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            app.on_mouse_move(x, y);
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let delta = ((wparam.0 >> 16) & 0xFFFF) as u16 as i16;
            app.on_mouse_wheel(delta);
            LRESULT(0)
        }
        WM_MOUSEHWHEEL => {
            let delta = ((wparam.0 >> 16) & 0xFFFF) as u16 as i16;
            app.on_mouse_hwheel(delta);
            LRESULT(0)
        }
        WM_SETCURSOR => {
            if (lparam.0 as u32 & 0xFFFF) == HTCLIENT {
                let kind = app.client_cursor_kind();
                if let Ok(cursor) = unsafe { LoadCursorW(None, kind) } {
                    unsafe {
                        SetCursor(Some(cursor));
                    }
                    return LRESULT(1);
                }
            }
            unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
        }
        WM_LBUTTONUP => {
            app.finish_mouse_selection();
            LRESULT(0)
        }
        WM_NCHITTEST => {
            let x = (lparam.0 & 0xFFFF) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            app.hit_test(x, y)
        }
        WM_SETFOCUS | WM_ACTIVATE => {
            if message == WM_SETFOCUS || (wparam.0 & 0xFFFF) != 0 {
                app.window_focused = true;
                app.sync_tsf_focus();
            } else {
                app.lose_window_focus();
            }
            unsafe {
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
            LRESULT(0)
        }
        WM_KILLFOCUS => {
            app.lose_window_focus();
            LRESULT(0)
        }
        NIB_IME_DIRTY => {
            app.render();
            LRESULT(0)
        }
        NIB_UPDATE_EVENT => {
            app.poll_update_events();
            LRESULT(0)
        }
        WM_DROPFILES => {
            let hdrop = HDROP(wparam.0 as *mut _);
            let paths = dropped_paths(hdrop);
            unsafe {
                DragFinish(hdrop);
            }
            app.open_paths(paths);
            LRESULT(0)
        }
        WM_CLOSE => {
            app.request_close();
            LRESULT(0)
        }
        WM_DESTROY => {
            kill_all_timers(hwnd);
            unsafe {
                if unregister_window(hwnd) == 0 {
                    PostQuitMessage(0);
                }
            }
            LRESULT(0)
        }
        NIB_SHARED_CHANGED => {
            app.apply_shared_change();
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
    }
}

fn register_window_class() -> Result<(HSTRING, HINSTANCE), Box<dyn Error>> {
    let instance: HINSTANCE = unsafe { GetModuleHandleW(None)?.into() };
    let class = HSTRING::from("NibEditorWindow");
    let cursor = unsafe { LoadCursorW(None, IDC_ARROW)? };
    let icon = unsafe { LoadIconW(Some(instance), PCWSTR(std::ptr::without_provenance(1))) }
        .unwrap_or_default();
    let window_class = WNDCLASSW {
        style: CS_HREDRAW | CS_VREDRAW,
        lpfnWndProc: Some(wndproc),
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: instance,
        hIcon: icon,
        hCursor: cursor,
        hbrBackground: Default::default(),
        lpszMenuName: PCWSTR::null(),
        lpszClassName: PCWSTR(class.as_ptr()),
    };
    let atom = unsafe { RegisterClassW(&window_class) };
    if atom == 0 {
        return Err("RegisterClassW returned zero".into());
    }
    Ok((class, instance))
}

fn create_window(instance: HINSTANCE) -> Result<HWND, Box<dyn Error>> {
    let dpi = unsafe { GetDpiForSystem() };
    let scale = dpi as f32 / 96.0;
    let width = (1280.0 * scale).round() as i32;
    let height = (720.0 * scale).round() as i32;
    let screen_width = unsafe { GetSystemMetrics(SM_CXSCREEN) };
    let screen_height = unsafe { GetSystemMetrics(SM_CYSCREEN) };
    let x = ((screen_width - width) / 2).max(0);
    let y = ((screen_height - height) / 2).max(0);
    let class = HSTRING::from("NibEditorWindow");
    let title = HSTRING::from("Nib");
    let style = WS_POPUP | WS_THICKFRAME | WS_MINIMIZEBOX | WS_MAXIMIZEBOX | WS_SYSMENU;
    let hwnd = unsafe {
        CreateWindowExW(
            Default::default(),
            &class,
            &title,
            style,
            x,
            y,
            width,
            height,
            None,
            None,
            Some(instance),
            None,
        )?
    };
    Ok(hwnd)
}

fn configure_window(hwnd: HWND, dark: bool) {
    let enabled: i32 = if dark { 1 } else { 0 };
    let round = DWMWCP_ROUND;
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            &enabled as *const _ as *const _,
            std::mem::size_of_val(&enabled) as u32,
        );
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            &round as *const _ as *const _,
            std::mem::size_of_val(&round) as u32,
        );
    }
}

fn monitor_info(hwnd: HWND) -> Option<MONITORINFO> {
    let monitor = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if !unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool() {
        return None;
    }
    Some(info)
}

fn apply_work_area_minmax(hwnd: HWND, lparam: LPARAM) {
    if lparam.0 == 0 {
        return;
    }
    let Some(info) = monitor_info(hwnd) else {
        return;
    };
    let minmax = unsafe { &mut *(lparam.0 as *mut MINMAXINFO) };
    minmax.ptMaxPosition.x = info.rcWork.left - info.rcMonitor.left;
    minmax.ptMaxPosition.y = info.rcWork.top - info.rcMonitor.top;
    minmax.ptMaxSize.x = info.rcWork.right - info.rcWork.left;
    minmax.ptMaxSize.y = info.rcWork.bottom - info.rcWork.top;
}

fn run_app(
    mut params: Params,
    boot_started: Instant,
    pre_main_ms: f64,
    mut phases: Vec<(&'static str, f64)>,
    prefetch: JoinHandle<Result<Prefetched, String>>,
) -> Result<(), Box<dyn Error>> {
    unsafe { timeBeginPeriod(1) };
    phases.push((
        "run_app_entry",
        boot_started.elapsed().as_secs_f64() * 1000.0,
    ));
    let (_class, instance) = register_window_class()?;
    phases.push(("class_ready", boot_started.elapsed().as_secs_f64() * 1000.0));
    let hwnd = create_window(instance)?;
    phases.push((
        "window_created",
        boot_started.elapsed().as_secs_f64() * 1000.0,
    ));
    let prefetched = prefetch
        .join()
        .map_err(|_| "startup prefetch thread panicked")?
        .map_err(std::io::Error::other)?;
    if !params.theme_explicit {
        params.dark = prefetched.settings.dark;
    }
    phases.push((
        "prefetch_ready",
        boot_started.elapsed().as_secs_f64() * 1000.0,
    ));
    configure_window(hwnd, params.dark);
    phases.push((
        "window_configured",
        boot_started.elapsed().as_secs_f64() * 1000.0,
    ));
    let shared = Rc::new(RefCell::new(SharedUi {
        settings: prefetched.settings.clone(),
        keywords: prefetched.keywords.clone(),
        recent: Vec::new(),
        epoch: 0,
    }));
    let app = Box::new(App::new(
        params,
        hwnd,
        boot_started,
        pre_main_ms,
        phases,
        prefetched,
        shared,
        false,
    )?);
    let pointer = Box::into_raw(app);
    register_pointer(pointer);
    register_window(hwnd);
    unsafe {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, pointer as isize);
        if let Ok(value) = std::env::var("NIB_OPEN_FIND") {
            if let Ok(query) = std::env::var("NIB_FIND_QUERY") {
                (*pointer).find_query = query;
            }
            if let Ok(options) = std::env::var("NIB_FIND_OPTIONS") {
                (*pointer).find_options.case_sensitive = options.contains("case");
                (*pointer).find_options.whole_word = options.contains("word");
                (*pointer).find_options.regex = options.contains("regex");
            }
            (*pointer).open_find(value == "replace");
        }
        (*pointer).mark_phase("before_show");
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
    }
    unsafe { (*pointer).mark_phase("after_show") };
    let _ = unsafe { InvalidateRect(Some(hwnd), None, true) };
    unsafe { (*pointer).mark_phase("after_invalidate") };
    let _ = unsafe { UpdateWindow(hwnd) };
    unsafe { (*pointer).mark_phase("after_update") };
    unsafe {
        DragAcceptFiles(hwnd, true);
        if (*pointer).params.english {
            if let Ok(layout) = LoadKeyboardLayoutW(windows::core::w!("00000409"), KLF_ACTIVATE) {
                let _ = ActivateKeyboardLayout(layout, KLF_SETFORPROCESS);
            }
        }
    }
    unsafe { (*pointer).mark_phase("after_deferred_startup") };
    if std::env::var_os("NIB_NO_FOREGROUND").is_none() {
        let _ = unsafe { SetForegroundWindow(hwnd) };
    }
    unsafe { (*pointer).mark_phase("after_foreground") };
    let _ = unsafe { SetFocus(Some(hwnd)) };
    unsafe { (*pointer).mark_phase("after_focus") };
    unsafe { (*pointer).mark_phase("before_tsf") };
    unsafe { (*pointer).start_tsf() };
    unsafe { (*pointer).schedule_startup_update_check() };

    let mut message = MSG::default();
    'main: loop {
        if unsafe { (*pointer).auto_scroll } {
            loop {
                let mut pending = MSG::default();
                if unsafe { PeekMessageW(&mut pending, None, 0, 0, PM_REMOVE) }.as_bool() {
                    if pending.message == WM_QUIT {
                        break 'main;
                    }
                    unsafe {
                        let _ = TranslateMessage(&pending);
                        DispatchMessageW(&pending);
                    }
                    continue;
                }
                break;
            }
            let frame_started = Instant::now();
            unsafe { (*pointer).render() };
            if unsafe { (*pointer).params.render_dc } {
                let target = Duration::from_micros(15_500);
                if let Some(remaining) = target.checked_sub(frame_started.elapsed()) {
                    std::thread::sleep(remaining);
                }
            } else {
                let _ = unsafe { DwmFlush() };
            }
            continue;
        }
        let result = unsafe { GetMessageW(&mut message, None, 0, 0) };
        if result.0 == -1 || result.0 == 0 {
            break;
        }
        let app = unsafe {
            if message.hwnd.0.is_null() {
                &mut *pointer
            } else {
                let raw = GetWindowLongPtrW(message.hwnd, GWLP_USERDATA) as *mut App;
                if raw.is_null() {
                    &mut *pointer
                } else {
                    &mut *raw
                }
            }
        };
        let mut eaten = false;
        if message.message == WM_KEYDOWN || message.message == WM_SYSKEYDOWN {
            app.mark_input();
            if let Some(state) = &app.state {
                tsf::log(
                    state,
                    "app_keydown",
                    &format!("vk=0x{:X}", message.wParam.0),
                );
            }
            if app.wants_global_key(message.wParam.0 as u32) {
                app.on_key(message.wParam.0 as u32);
                eaten = true;
            } else if let Some(tsf) = app.focused_tsf() {
                eaten = tsf
                    .key_down(true, message.wParam, message.lParam)
                    .unwrap_or(false);
                if let Some(state) = &app.state {
                    tsf::log(state, "tsf_keydown", &format!("eaten={eaten}"));
                }
            }
            if eaten {
                app.cancel_input();
            }
        } else if message.message == WM_KEYUP || message.message == WM_SYSKEYUP {
            if let Some(tsf) = app.focused_tsf() {
                eaten = tsf
                    .key_down(false, message.wParam, message.lParam)
                    .unwrap_or(false);
            }
        }
        if !eaten {
            unsafe {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
    }

    let pointers = app_registry()
        .lock()
        .map(|mut registry| std::mem::take(&mut *registry))
        .unwrap_or_default();
    for pointer in pointers {
        let app = unsafe { Box::from_raw(pointer as *mut App) };
        app.write_summary();
        let com_initialized = app.com_initialized;
        drop(app);
        if com_initialized {
            unsafe { OleUninitialize() };
        }
    }
    unsafe { timeEndPeriod(1) };
    Ok(())
}

fn capture_frame(
    factory: &ID2D1Factory,
    renderer: &mut Renderer,
    width: u32,
    height: u32,
    scale: f32,
    model: &Model,
    path: &Path,
) -> Result<(), Box<dyn Error>> {
    let screen = unsafe { GetDC(None) };
    let memory = unsafe { CreateCompatibleDC(Some(screen)) };
    let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
    let bitmap_info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width as i32,
            biHeight: -(height as i32),
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            biSizeImage: width * height * 4,
            biXPelsPerMeter: 0,
            biYPelsPerMeter: 0,
            biClrUsed: 0,
            biClrImportant: 0,
        },
        bmiColors: [Default::default()],
    };
    let bitmap: HBITMAP = unsafe {
        CreateDIBSection(
            Some(memory),
            &bitmap_info,
            DIB_RGB_COLORS,
            &mut bits,
            None,
            0,
        )?
    };
    let previous = unsafe { SelectObject(memory, HGDIOBJ(bitmap.0)) };
    renderer.release_target_resources();
    let target = renderer.create_dc_target(factory, scale)?;
    let bounds = render::bind_rect(width, height);
    unsafe {
        target.BindDC(memory, &bounds)?;
        target.BeginDraw();
    }
    renderer.draw(&target, width as f32 / scale, height as f32 / scale, model);
    let draw_result = unsafe { target.EndDraw(None, None) };
    let save_result = match draw_result {
        Ok(()) => {
            let pixels = unsafe {
                std::slice::from_raw_parts(bits as *const u32, (width * height) as usize)
            };
            save_png(path, width, height, pixels)
        }
        Err(error) => Err(Box::new(error) as Box<dyn Error>),
    };
    unsafe {
        SelectObject(memory, previous);
        let _ = DeleteObject(HGDIOBJ(bitmap.0));
        let _ = DeleteDC(memory);
        ReleaseDC(None, screen);
    }
    renderer.release_target_resources();
    save_result
}

fn save_png(path: &Path, width: u32, height: u32, pixels: &[u32]) -> Result<(), Box<dyn Error>> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let file = File::create(path)?;
    let mut encoder = png::Encoder::new(file, width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header()?;
    let mut rgba = Vec::with_capacity(pixels.len() * 4);
    for pixel in pixels {
        rgba.push(((pixel >> 16) & 0xFF) as u8);
        rgba.push(((pixel >> 8) & 0xFF) as u8);
        rgba.push((pixel & 0xFF) as u8);
        rgba.push(0xFF);
    }
    writer.write_image_data(&rgba)?;
    Ok(())
}

const CAPTURE_CODE: &[&str] = &[
    "use std::sync::Arc;",
    "",
    "use windows::Win32::Graphics::Direct2D::ID2D1RenderTarget;",
    "",
    "use crate::tokens::Tokens;",
    "",
    "/// Draws the viewport without allocating per frame.",
    "pub struct Viewport {",
    "    pub generation: u64,",
    "    lines: Vec<Arc<str>>,",
    "    syntax: Vec<Vec<StyleSpan>>,",
    "}",
    "",
    "impl Viewport {",
    "    pub fn new(lines: Vec<Arc<str>>) -> Self {",
    "        Self {",
    "            generation: 1,",
    "            lines,",
    "            syntax: Vec::new(),",
    "        }",
    "    }",
    "",
    "    pub fn draw(&mut self, target: &ID2D1RenderTarget) -> Result<(), Error> {",
    "        if self.lines.is_empty() {",
    "            return Ok(());",
    "        }",
    "",
    "        for (index, line) in self.lines.iter().enumerate() {",
    "            let y = index as f32 * 22.0;",
    "            self.draw_line(target, y, line)?;",
    "        }",
    "",
    "        self.draw_scrollbar(target)?;",
    "        Ok(())",
    "    }",
    "",
    "    fn draw_line(&self, target: &ID2D1RenderTarget, y: f32, line: &str) {",
    "        let tokens = Tokens::load();",
    "        let inset = tokens.px(\"space-4\");",
    "        let baseline = y + inset;",
    "        self.paint_text(target, line, baseline);",
    "    }",
    "}",
    "",
    "#[cfg(test)]",
    "mod tests {",
    "    use super::Viewport;",
    "",
    "    #[test]",
    "    fn keeps_empty_viewport_stable() {",
    "        let mut viewport = Viewport::new(Vec::new());",
    "        assert!(viewport.lines.is_empty());",
    "    }",
    "}",
];

fn capture_line_spans(line: &str) -> Vec<StyleSpan> {
    let chars: Vec<char> = line.chars().collect();
    let trimmed = line.trim_start();
    if trimmed.starts_with("//") {
        return vec![StyleSpan {
            start: 0,
            end: chars.len(),
            style: Style::Comment,
        }];
    }
    let mut spans = Vec::new();
    let mut index = 0;
    while index < chars.len() {
        if chars[index] == '"' {
            let start = index;
            index += 1;
            while index < chars.len() {
                if chars[index] == '\\' {
                    index = (index + 2).min(chars.len());
                } else if chars[index] == '"' {
                    index += 1;
                    break;
                } else {
                    index += 1;
                }
            }
            spans.push(StyleSpan {
                start,
                end: index,
                style: Style::String,
            });
            continue;
        }
        if chars[index].is_ascii_digit() {
            let start = index;
            while index < chars.len()
                && (chars[index].is_ascii_alphanumeric()
                    || chars[index] == '_'
                    || chars[index] == '.')
            {
                index += 1;
            }
            spans.push(StyleSpan {
                start,
                end: index,
                style: Style::Number,
            });
            continue;
        }
        if chars[index].is_alphabetic() || chars[index] == '_' {
            let start = index;
            while index < chars.len() && (chars[index].is_alphanumeric() || chars[index] == '_') {
                index += 1;
            }
            let token: String = chars[start..index].iter().collect();
            let previous = start.checked_sub(1).and_then(|slot| chars.get(slot));
            let next = chars[index..]
                .iter()
                .copied()
                .find(|character| !character.is_whitespace());
            let style = if matches!(
                token.as_str(),
                "use"
                    | "pub"
                    | "struct"
                    | "impl"
                    | "fn"
                    | "let"
                    | "mut"
                    | "if"
                    | "else"
                    | "for"
                    | "in"
                    | "return"
                    | "as"
                    | "mod"
                    | "crate"
                    | "self"
                    | "super"
                    | "where"
                    | "enum"
                    | "match"
                    | "loop"
                    | "while"
                    | "const"
                    | "static"
                    | "trait"
                    | "type"
                    | "unsafe"
                    | "async"
                    | "await"
                    | "move"
                    | "ref"
            ) {
                Style::Keyword
            } else if matches!(
                token.as_str(),
                "true" | "false" | "None" | "Some" | "Ok" | "Err"
            ) {
                Style::Constant
            } else if token.chars().next().is_some_and(char::is_uppercase) {
                Style::Type
            } else if previous == Some(&'.') {
                Style::Property
            } else if next == Some('(') {
                Style::Function
            } else {
                continue;
            };
            spans.push(StyleSpan {
                start,
                end: index,
                style,
            });
            continue;
        }
        index += 1;
    }
    spans
}

fn capture_syntax(lines: &[String]) -> Vec<Vec<StyleSpan>> {
    lines.iter().map(|line| capture_line_spans(line)).collect()
}

fn capture_tree_entries(nested: bool) -> Vec<TreeEntryView> {
    let root = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let Some(entries) = read_tree_dir(&root) else {
        return Vec::new();
    };
    let mut rows = Vec::new();
    for entry in entries
        .into_iter()
        .filter(|entry| !matches!(entry.name.as_str(), "target" | "dist"))
        .take(12)
    {
        rows.push(TreeEntryView {
            name: entry.name.clone(),
            directory: entry.directory,
            depth: 0,
            expanded: nested && entry.directory && entry.name == "crates",
            active: false,
        });
        if !nested || entry.name != "crates" || !entry.directory {
            continue;
        }
        let Some(children) = read_tree_dir(&entry.path) else {
            continue;
        };
        for child in children {
            rows.push(TreeEntryView {
                name: child.name.clone(),
                directory: child.directory,
                depth: 1,
                expanded: child.directory && child.name == "nib-app",
                active: false,
            });
            if child.name != "nib-app" || !child.directory {
                continue;
            }
            let Some(package_entries) = read_tree_dir(&child.path) else {
                continue;
            };
            for package_entry in package_entries {
                rows.push(TreeEntryView {
                    name: package_entry.name.clone(),
                    directory: package_entry.directory,
                    depth: 2,
                    expanded: package_entry.directory && package_entry.name == "src",
                    active: false,
                });
                if package_entry.name != "src" || !package_entry.directory {
                    continue;
                }
                let Some(source_entries) = read_tree_dir(&package_entry.path) else {
                    continue;
                };
                for source in source_entries {
                    rows.push(TreeEntryView {
                        name: source.name.clone(),
                        directory: source.directory,
                        depth: 3,
                        expanded: false,
                        active: source.name == "render.rs",
                    });
                }
            }
        }
    }
    rows.truncate(32);
    rows
}

fn capture_document(scene: CaptureScene, top_line: usize) -> DocumentView {
    if scene == CaptureScene::Welcome {
        return DocumentView {
            title: "未命名".to_string(),
            lines: vec![String::new()],
            total_lines: 1,
            total_rows: 1,
            logical_lines: vec![0],
            segment_starts: vec![0],
            segment_last: vec![true],
            welcome: true,
            cursor: (0, 0),
            selection: None,
            composition: None,
            selection_len: 0,
            status_items: vec![
                "Plain Text".to_string(),
                "UTF-8".to_string(),
                "LF".to_string(),
                "0 B".to_string(),
            ],
            find_query: String::new(),
            find_query_focus: false,
            find_count: "0/0".to_string(),
            replace_text: String::new(),
            find_replace: false,
            find_case: false,
            find_word: false,
            find_regex: false,
            find_composition: None,
            find_replace_focus: false,
            extra_cursors: Vec::new(),
            syntax: vec![Vec::new()],
            fold_markers: HashMap::new(),
        };
    }
    let all: Vec<String> = CAPTURE_CODE.iter().map(|line| line.to_string()).collect();
    let visible_rows = 30usize;
    let lines: Vec<String> = all
        .iter()
        .skip(top_line)
        .take(visible_rows)
        .cloned()
        .collect();
    let syntax = capture_syntax(&lines);
    let cursor_line = 21usize.max(top_line);
    let cursor_column = 12;
    let mut selection = None;
    let mut selection_len = 0;
    if top_line <= 28 {
        let selected = "self.draw_line(target, y, line)?;";
        let start = all.get(28).and_then(|line| line.find(selected));
        if let Some(start) = start {
            let start = all[28][..start].chars().count();
            let end = start + selected.chars().count();
            selection = Some(((28, start), (28, end)));
            selection_len = selected.chars().count();
        }
    }
    DocumentView {
        title: "render.rs".to_string(),
        total_rows: all.len(),
        logical_lines: (top_line..top_line + lines.len()).collect(),
        segment_starts: vec![0; lines.len()],
        segment_last: vec![true; lines.len()],
        lines,
        total_lines: all.len(),
        welcome: false,
        cursor: (cursor_line, cursor_column),
        selection,
        composition: None,
        selection_len,
        status_items: vec![
            "Rust".to_string(),
            "UTF-8".to_string(),
            "LF".to_string(),
            format!(
                "{:.1} KB",
                CAPTURE_CODE
                    .iter()
                    .map(|line| line.len() + 1)
                    .sum::<usize>() as f32
                    / 1024.0
            ),
        ],
        find_query: if scene == CaptureScene::Multitab {
            "draw".to_string()
        } else {
            String::new()
        },
        find_query_focus: scene == CaptureScene::Multitab,
        find_count: if scene == CaptureScene::Multitab {
            "4/12".to_string()
        } else {
            "0/0".to_string()
        },
        replace_text: if scene == CaptureScene::Multitab {
            "paint".to_string()
        } else {
            String::new()
        },
        find_replace: scene == CaptureScene::Multitab,
        find_case: false,
        find_word: scene == CaptureScene::Multitab,
        find_regex: false,
        find_composition: None,
        find_replace_focus: false,
        extra_cursors: Vec::new(),
        syntax,
        fold_markers: HashMap::new(),
    }
}

fn capture_tabs(active: usize) -> Vec<TabView> {
    [
        ("main.rs", false),
        ("render.rs", true),
        ("document.rs", false),
        ("tsf.rs", false),
    ]
    .into_iter()
    .enumerate()
    .map(|(index, (title, dirty))| TabView {
        title: title.to_string(),
        dirty,
        active: index == active,
    })
    .collect()
}

fn capture_model(params: &Params) -> Model {
    let top_line = match params.scene {
        CaptureScene::Welcome => 0,
        CaptureScene::Tree => 8,
        CaptureScene::Multitab => 6,
        _ => 6,
    };
    let active_line = if params.scene == CaptureScene::Welcome {
        Some(0)
    } else {
        Some(21)
    };
    let active_text = if params.scene == CaptureScene::Welcome {
        String::new()
    } else {
        CAPTURE_CODE[21].to_string()
    };
    let document = Some(capture_document(params.scene, top_line));
    let tabs = if params.scene == CaptureScene::Welcome {
        vec![TabView {
            title: "未命名".to_string(),
            dirty: false,
            active: true,
        }]
    } else {
        capture_tabs(1)
    };
    let command_palette = (params.scene == CaptureScene::Palette).then(|| CommandPaletteView {
        query: "文件".to_string(),
        items: [
            ("打开文件…", "Ctrl+O"),
            ("保存文件", "Ctrl+S"),
            ("查找文件", "Ctrl+P"),
            ("切换主题", "Ctrl+Alt+T"),
            ("命令面板", "Ctrl+Shift+P"),
            ("设置", "Ctrl+,"),
        ]
        .into_iter()
        .map(|(label, shortcut)| CommandItemView {
            label: label.to_string(),
            shortcut: shortcut.to_string(),
        })
        .collect(),
        selected: 0,
    });
    let settings_page = (params.scene == CaptureScene::Settings).then(|| SettingsView {
        rows: [
            ("主题", if params.dark { "暗色" } else { "浅色" }),
            ("字号", "13 px"),
            ("行宽参考线", "100 列"),
            ("打开文件", "Ctrl+O"),
            ("保存文件", "Ctrl+S"),
            ("查找", "Ctrl+F"),
            ("替换", "Ctrl+H"),
            ("命令面板", "Ctrl+Shift+P"),
            ("设置", "Ctrl+,"),
        ]
        .into_iter()
        .enumerate()
        .map(|(index, (label, value))| SettingsRowView {
            label: label.to_string(),
            value: value.to_string(),
            selected: index == 1,
            capturing: index == 7,
        })
        .collect(),
        update: UpdateSettingsView {
            version: updater::CURRENT_VERSION.to_string(),
            status: format!("已是最新 (v{})", updater::CURRENT_VERSION),
            auto_check: true,
            action_label: "检查更新".to_string(),
            action_primary: false,
            busy: false,
        },
        keyword_summary: "3 条规则 · 已启用".to_string(),
        keyword_error: false,
    });
    Model {
        mode: Mode::Shell,
        dark: params.dark,
        top_line,
        scroll_x: 0.0,
        max_scroll_x: 0.0,
        active_line,
        active_text,
        composition: None,
        preedit: String::new(),
        find_hover: None,
        find_pressed: None,
        find_open: params.scene == CaptureScene::Multitab,
        document,
        tabs,
        hover_tab: None,
        hover_tab_close: false,
        tab_scroll: 0.0,
        title_hover: None,
        title_pressed: None,
        status_hover: None,
        ui_hover: None,
        ui_pressed: None,
        settings_hover: None,
        settings_pressed: None,
        settings_scroll: 0.0,
        update_badge: None,
        recent_files: ["render.rs", "document.rs", "README.md"]
            .into_iter()
            .map(str::to_string)
            .collect(),
        bracket_match: if params.scene == CaptureScene::Welcome {
            None
        } else {
            Some(((26, 8), (35, 5)))
        },
        column_selection: None,
        font_size: 13.0,
        line_width: 100,
        sidebar_width: SIDEBAR_WIDTH,
        sidebar_visible: true,
        tree_entries: capture_tree_entries(params.scene == CaptureScene::Tree),
        tree_filter: String::new(),
        tree_filter_focus: false,
        project_search: None,
        scrollbar_hover: params.scene == CaptureScene::Tree,
        hscrollbar_hover: false,
        maximized: false,
        command_palette,
        completion: None,
        settings_page,
        dialog: match params.scene {
            CaptureScene::Dialog => Some(render::DialogView {
                dialog: dialog::Dialog::notice(
                    "打开失败",
                    "暂不支持非 UTF-8/UTF-16 编码的文本文件。请先将文件转换为 UTF-8 后再打开。",
                    dialog::Tone::Warning,
                ),
                hover: None,
                pressed: None,
            }),
            CaptureScene::Unsaved => Some(render::DialogView {
                dialog: dialog::Dialog::unsaved(
                    "保存更改？",
                    "“render.rs”有未保存的更改。关闭前要保存吗？",
                    dialog::UnsavedNext::CloseTab(0),
                ),
                hover: None,
                pressed: None,
            }),
            _ => None,
        },
        split: None,
    }
}

fn run_capture(params: &Params) -> Result<(), Box<dyn Error>> {
    let scale = std::env::var("NIB_SPIKE_SCALE")
        .ok()
        .and_then(|value| value.parse::<f32>().ok())
        .unwrap_or(1.0);
    let width = (1280.0 * scale).round() as u32;
    let height = (720.0 * scale).round() as u32;
    let factory = render::factory().map_err(std::io::Error::other)?;
    let mut renderer = Renderer::new().map_err(std::io::Error::other)?;
    let model = capture_model(params);
    capture_frame(
        &factory,
        &mut renderer,
        width,
        height,
        scale,
        &model,
        &params.out,
    )
}

fn main() {
    let boot_started = Instant::now();
    let mut phases = vec![("main_entry", 0.0)];
    boot_trace("main_entry", boot_started);
    let pre_main_ms = process_age_ms();
    let params = Params::parse();
    let prefetch = prefetch_startup();
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    phases.push(("dpi_ready", boot_started.elapsed().as_secs_f64() * 1000.0));
    boot_trace("dpi_ready", boot_started);
    let result = match params.probe {
        Probe::Capture => run_capture(&params),
        Probe::BaselineWin32 => baseline::run(
            baseline::Mode::Win32,
            params.seconds.unwrap_or(2.0),
            boot_started,
        ),
        Probe::BaselineD2d => baseline::run(
            baseline::Mode::D2d,
            params.seconds.unwrap_or(2.0),
            boot_started,
        ),
        Probe::BaselineDwrite => baseline::run(
            baseline::Mode::Dwrite,
            params.seconds.unwrap_or(2.0),
            boot_started,
        ),
        Probe::BaselineD2dSoftware => baseline::run(
            baseline::Mode::D2dSoftware,
            params.seconds.unwrap_or(2.0),
            boot_started,
        ),
        Probe::BaselineDwriteSoftware => baseline::run(
            baseline::Mode::DwriteSoftware,
            params.seconds.unwrap_or(2.0),
            boot_started,
        ),
        Probe::BaselineD2dDcSoftware => baseline::run(
            baseline::Mode::D2dDcSoftware,
            params.seconds.unwrap_or(2.0),
            boot_started,
        ),
        Probe::BaselineDwriteDcSoftware => baseline::run(
            baseline::Mode::DwriteDcSoftware,
            params.seconds.unwrap_or(2.0),
            boot_started,
        ),
        _ => run_app(params, boot_started, pre_main_ms, phases, prefetch),
    };
    if let Err(error) = result {
        eprintln!("Nib failed: {error}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::{
        auto_pair_is_suppressed, auto_pair_should_skip, compute_horizontal_scroll,
        compute_top_line_with_scrolloff, edit_damage, filter_completion_words, ime_commit_required,
        include_bracket_match, line_comment_token, matching_pair, moved_tab_active, paths_equal,
        remember_closed_tab, replaced_cursor_offset, save_png, tab_hit_layout,
        tab_hit_layout_scroll, tab_insert_index_at_position, welcome_recent_hit, Damage, Document,
        LanguageId, PaneState, Settings, SharedUi, TabHit, WrapIndex, ACTIVITY_WIDTH,
        SIDEBAR_WIDTH, TITLE_HEIGHT,
    };
    use crate::render;
    use std::cell::RefCell;
    use std::io::BufReader;
    use std::path::PathBuf;
    use std::rc::Rc;

    #[test]
    fn single_line_paste_removes_breaks_and_restricts_goto_to_ascii_digits() {
        assert_eq!(
            super::sanitize_single_line_paste("你\r\n好\n😀\rx", false),
            "你好😀x"
        );
        assert_eq!(
            super::sanitize_single_line_paste("第１2\r\n3行", true),
            "23"
        );
        assert_eq!(super::sanitize_single_line_paste("\r\n", false), "");
    }

    #[test]
    fn tab_hit_maps_merged_top_bar_tabs_close_and_plus() {
        let width = 1280.0;
        let y = TITLE_HEIGHT / 2.0;
        let (strip_left, strip_right) = render::tab_strip_bounds(width);
        let tab_w = render::tab_width(strip_right - strip_left, 2);

        // Tabs live in the unified top bar regardless of sidebar visibility.
        for sidebar_visible in [false, true] {
            assert_eq!(
                tab_hit_layout(
                    strip_left + 8.0,
                    y,
                    width,
                    sidebar_visible,
                    SIDEBAR_WIDTH,
                    2
                ),
                Some(TabHit::Tab(0))
            );
            assert_eq!(
                tab_hit_layout(
                    strip_left + tab_w - 10.0,
                    y,
                    width,
                    sidebar_visible,
                    SIDEBAR_WIDTH,
                    2
                ),
                Some(TabHit::Close(0))
            );
            assert_eq!(
                tab_hit_layout(
                    strip_left + tab_w + 4.0 + 8.0,
                    y,
                    width,
                    sidebar_visible,
                    SIDEBAR_WIDTH,
                    2
                ),
                Some(TabHit::Tab(1))
            );
            let plus_x = render::tab_plus_x(strip_left, strip_right, 2, tab_w, 4.0, 0.0);
            assert_eq!(
                tab_hit_layout(plus_x + 10.0, y, width, sidebar_visible, SIDEBAR_WIDTH, 2),
                Some(TabHit::Plus)
            );
            // Empty caption drag space to the right of '+' does not hit any tab.
            assert_eq!(
                tab_hit_layout(
                    plus_x + render::TAB_PLUS_WIDTH + 40.0,
                    y,
                    width,
                    sidebar_visible,
                    SIDEBAR_WIDTH,
                    2
                ),
                None
            );
        }
    }

    #[test]
    fn tab_hit_respects_horizontal_scroll() {
        let width = 640.0;
        let y = TITLE_HEIGHT / 2.0;
        let (strip_left, strip_right) = render::tab_strip_bounds(width);
        let tab_w = render::tab_width(strip_right - strip_left, 10);
        let x = strip_left + 12.0;
        assert_eq!(
            tab_hit_layout_scroll(x, y, width, false, SIDEBAR_WIDTH, 10, 0.0),
            Some(TabHit::Tab(0))
        );
        assert_eq!(
            tab_hit_layout_scroll(x, y, width, false, SIDEBAR_WIDTH, 10, tab_w + 4.0),
            Some(TabHit::Tab(1))
        );
    }

    #[test]
    fn scrolloff_protects_bottom_and_eof_lines() {
        // Short file stays pinned at top 0.
        assert_eq!(compute_top_line_with_scrolloff(0, 4, 24, 5, 3), 0);
        // Moving into bottom 3-line protection band scrolls ahead.
        assert_eq!(compute_top_line_with_scrolloff(0, 21, 24, 100, 3), 1);
        // Reaching EOF preserves 3 lines of breathing space below the last line.
        assert_eq!(compute_top_line_with_scrolloff(0, 99, 24, 100, 3), 79);
        // Moving back into top 3-line protection band scrolls up smoothly.
        assert_eq!(compute_top_line_with_scrolloff(79, 80, 24, 100, 3), 77);
    }

    #[test]
    fn tab_insert_position_uses_centers_and_end_boundary() {
        let start = ACTIVITY_WIDTH + 4.0;
        assert_eq!(
            tab_insert_index_at_position(start + 47.0, 4, 96.0, 4.0, start),
            0
        );
        assert_eq!(
            tab_insert_index_at_position(start + 48.0, 4, 96.0, 4.0, start),
            1
        );
        assert_eq!(
            tab_insert_index_at_position(start + 147.0, 4, 96.0, 4.0, start),
            1
        );
        assert_eq!(
            tab_insert_index_at_position(start + 148.0, 4, 96.0, 4.0, start),
            2
        );
        assert_eq!(
            tab_insert_index_at_position(start + 247.0, 4, 96.0, 4.0, start),
            2
        );
        assert_eq!(
            tab_insert_index_at_position(start + 248.0, 4, 96.0, 4.0, start),
            3
        );
        assert_eq!(
            tab_insert_index_at_position(start + 348.0, 4, 96.0, 4.0, start),
            4
        );
    }

    #[test]
    fn active_tab_follows_drag_reorder() {
        assert_eq!(moved_tab_active(0, 1, 0), 1);
        assert_eq!(moved_tab_active(1, 0, 1), 0);
        assert_eq!(moved_tab_active(0, 1, 2), 2);
        assert_eq!(moved_tab_active(2, 0, 0), 1);
        assert_eq!(moved_tab_active(1, 0, 2), 2);
    }

    #[test]
    fn closed_tab_stack_deduplicates_and_caps_entries() {
        let mut closed = Vec::new();
        let first = PathBuf::from(r"D:\work\first.txt");
        let second = PathBuf::from(r"D:\work\second.txt");
        remember_closed_tab(&mut closed, first.clone());
        remember_closed_tab(&mut closed, second.clone());
        remember_closed_tab(&mut closed, first.clone());
        assert_eq!(closed, vec![second.clone(), first.clone()]);

        for index in 0..25 {
            remember_closed_tab(
                &mut closed,
                PathBuf::from(format!(r"D:\work\extra-{index}.txt")),
            );
        }
        assert_eq!(closed.len(), 20);
        assert_eq!(closed.last(), Some(&PathBuf::from(r"D:\work\extra-24.txt")));
    }

    #[test]
    fn ime_commit_only_runs_with_active_composition() {
        assert!(!ime_commit_required(None));
        assert!(ime_commit_required(Some((0, 0))));
        assert!(ime_commit_required(Some((3, 5))));
    }

    #[test]
    fn tsf_focus_follows_the_topmost_input() {
        use super::tsf::TsfFocus::{Editor, None, Overlay};
        // Exercise every combination, including dialogs above a focused input.
        for mask in 0..256 {
            let [dialog, settings, command, project, tree, find, focused, goto] =
                std::array::from_fn(|bit| mask & (1 << bit) != 0);
            let expected = match (dialog || settings, find && focused, goto) {
                (true, _, _) | (_, true, true) => None,
                (_, true, _) => Overlay,
                _ if command || project || tree => Overlay,
                _ => Editor,
            };
            assert_eq!(
                super::desired_tsf_focus_for(
                    dialog, settings, command, project, tree, find, focused, goto
                ),
                expected
            );
        }
    }

    #[test]
    fn overlay_edits_replace_preedit_in_utf16_coordinates() {
        let edit = |start, old_end, text: &str| super::tsf::StateEdit {
            start,
            old_end,
            new_end: start + text.encode_utf16().count(),
            inserted: text.encode_utf16().collect(),
            selection: (0, 0),
        };
        let mut text = "A😀".to_owned();
        assert!(super::apply_tsf_edits_to_string(
            &mut text,
            &[edit(3, 3, "ni"), edit(3, 5, "你"), edit(99, 99, "\r\n好"),]
        ));
        assert_eq!(text, "A😀你好");
        assert!(!super::apply_tsf_edits_to_string(
            &mut text,
            &[edit(1, 3, "😀")]
        ));
    }

    #[test]
    fn overlay_composition_converts_utf16_extents_to_characters() {
        let range = |a, b| super::utf16_range_to_char_range("a😀中", (a, b));
        assert_eq!(range(1, 3), Some((1, 2)));
        assert_eq!(range(2, 99), Some((1, 3)));
        assert_eq!(range(-1, 1), Some((0, 1)));
        assert_eq!(range(3, 2), None);
        assert_eq!(range(4, 4), None);
    }

    #[test]
    fn tsf_keeps_the_caret_after_the_first_insert_in_an_empty_document() {
        let mut document = Document::new();
        let edit = super::tsf::StateEdit {
            start: 0,
            old_end: 0,
            new_end: 3,
            inserted: "你😀".encode_utf16().collect(),
            selection: (3, 3),
        };
        assert!(super::apply_tsf_edits(
            &mut document,
            vec![edit],
            (3, 3),
            true
        ));
        assert_eq!(document.cursor(), nib_core::Position::new(0, 2));
        assert_eq!(document.text(), "你😀");

        document.undo();
        document.redo();
        assert_eq!(document.cursor(), nib_core::Position::new(0, 2));
    }

    #[test]
    fn tsf_applies_the_final_selection_after_batched_composition_edits() {
        let mut document = Document::new();
        let edits = vec![
            super::tsf::StateEdit {
                start: 0,
                old_end: 0,
                new_end: 2,
                inserted: "ni".encode_utf16().collect(),
                selection: (2, 2),
            },
            super::tsf::StateEdit {
                start: 0,
                old_end: 2,
                new_end: 3,
                inserted: "你😀".encode_utf16().collect(),
                selection: (3, 3),
            },
        ];
        assert!(super::apply_tsf_edits(&mut document, edits, (1, 1), false));
        assert_eq!(document.text(), "你😀");
        assert_eq!(document.cursor(), nib_core::Position::new(0, 1));
        assert!(document.selection().is_none());
    }

    #[test]
    fn auto_pair_covers_brackets_and_quotes() {
        assert_eq!(matching_pair('('), Some(('(', ')')));
        assert_eq!(matching_pair('{'), Some(('{', '}')));
        assert_eq!(matching_pair('"'), Some(('"', '"')));
        assert_eq!(matching_pair('x'), None);
    }

    #[test]
    fn auto_pair_skips_existing_closers_before_quote_guard() {
        assert!(auto_pair_should_skip('"', Some('"')));
        assert!(auto_pair_should_skip('`', Some('`')));
        assert!(auto_pair_should_skip(')', Some(')')));
        assert!(!auto_pair_should_skip('(', Some(')')));
        assert!(!auto_pair_should_skip('[', Some(']')));
        assert!(!auto_pair_should_skip('{', Some('}')));
        assert!(!auto_pair_should_skip('"', Some('a')));
        assert!(auto_pair_is_suppressed('"', Some('a')));
        assert!(auto_pair_is_suppressed('\'', Some('_')));
        assert!(!auto_pair_is_suppressed('(', Some('a')));
    }

    #[test]
    fn line_comment_tokens_match_language_syntax() {
        assert_eq!(line_comment_token(LanguageId::Rust), Some("//"));
        assert_eq!(line_comment_token(LanguageId::Python), Some("#"));
        assert_eq!(line_comment_token(LanguageId::Sql), Some("--"));
    }

    #[test]
    fn replacement_cursor_accounts_for_shorter_and_longer_replacements() {
        // abc -> xy: two replacement characters, match 10..13.
        assert_eq!(replaced_cursor_offset(10, 13, 100, 99), 12);
        // abc -> longer text through capture expansion.
        assert_eq!(replaced_cursor_offset(10, 13, 100, 108), 21);
        assert_eq!(replaced_cursor_offset(0, 0, 0, 0), 0);
    }

    #[test]
    fn welcome_recent_hits_only_cover_rendered_cards() {
        let left = 100.0;
        let right = 900.0;
        let top = 100.0;
        let bottom = 600.0;
        let center_x = (left + right) / 2.0;
        let center_y = (top + bottom) / 2.0 - 58.0;
        assert_eq!(
            welcome_recent_hit(
                center_x - 120.0,
                center_y + 150.0,
                left,
                right,
                top,
                bottom,
                5
            ),
            Some(0)
        );
        assert_eq!(
            welcome_recent_hit(
                center_x - 120.0 + 118.0,
                center_y + 150.0,
                left,
                right,
                top,
                bottom,
                5
            ),
            Some(1)
        );
        assert_eq!(
            welcome_recent_hit(center_x, center_y + 100.0, left, right, top, bottom, 5),
            None
        );
        assert_eq!(
            welcome_recent_hit(
                center_x - 128.0 + 3.0 * 118.0,
                center_y + 150.0,
                left,
                right,
                top,
                bottom,
                5
            ),
            None
        );
    }

    #[test]
    fn completion_filter_is_prefix_based_and_bounded() {
        let words = ["alpha", "alphabet", "beta", "Alpha"]
            .into_iter()
            .map(str::to_string)
            .collect::<Vec<_>>();
        let items = filter_completion_words(&words, "alp");
        assert_eq!(items, vec!["Alpha", "alpha", "alphabet"]);
        assert!(filter_completion_words(&words, "zzz").is_empty());
    }

    #[test]
    fn save_png_writes_bgra_pixels_as_rgba() {
        let path = std::env::temp_dir().join(format!(
            "nib-png-{}-{}.png",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        save_png(&path, 2, 1, &[0xFFFF0000, 0xFF0000FF]).unwrap();
        let decoder = png::Decoder::new(BufReader::new(std::fs::File::open(&path).unwrap()));
        let mut reader = decoder.read_info().unwrap();
        let mut buffer = vec![0; reader.output_buffer_size().unwrap()];
        let frame = reader.next_frame(&mut buffer).unwrap();
        assert_eq!(
            &buffer[..frame.buffer_size()],
            &[255, 0, 0, 255, 0, 0, 255, 255]
        );
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn edit_damage_forces_full_frame_for_overlays_and_dirty_changes() {
        let lines = Damage::Lines {
            top: 4,
            first: 3,
            last: 5,
        };
        assert_eq!(edit_damage(4, 4, false, false, 20, 20, false, 3, 5), lines);
        assert_eq!(
            edit_damage(4, 4, false, false, 20, 20, true, 3, 5),
            Damage::Full
        );
        assert_eq!(
            edit_damage(4, 4, false, true, 20, 20, false, 3, 5),
            Damage::Full
        );
        assert_eq!(
            edit_damage(4, 4, true, true, 20, 21, false, 3, 5),
            Damage::Full
        );
        assert_eq!(
            edit_damage(4, 3, false, false, 20, 20, false, 3, 5),
            Damage::Full
        );
    }

    #[test]
    fn edit_damage_keeps_old_and_new_bracket_lines() {
        let old = Some(((2, 0), (12, 0)));
        let new = Some(((8, 0), (18, 0)));
        let (first, last) = include_bracket_match(7, 7, old);
        let (first, last) = include_bracket_match(first, last, new);
        assert_eq!((first, last), (2, 18));
    }

    #[test]
    fn horizontal_scroll_stays_fixed_across_short_lines_during_vertical_scroll() {
        // User scrolled right to 900 px on a wide log line, then scrolled down
        // into a section where visible lines are only 200 px wide and cursor is at col 0.
        let (scroll_x, max_scroll_x, sticky) =
            compute_horizontal_scroll(900.0, 2000.0, 200.0, 0.0, 800.0, 8.0, false, false);
        assert!((scroll_x - 900.0).abs() < 0.01);
        // Max scroll does not inflate beyond the current horizontal view into blank void.
        assert!((max_scroll_x - 900.0).abs() < 0.01);
        assert!((sticky - 1676.0).abs() < 0.01);

        // When user explicitly presses Left/Right/Home or edits, cursor following kicks in
        // and the horizontal scroll range shrinks cleanly back to the visible lines.
        let (followed, shrunk_max, shrunk_sticky) =
            compute_horizontal_scroll(scroll_x, sticky, 200.0, 0.0, 800.0, 8.0, true, false);
        assert!((followed - 0.0).abs() < 0.01);
        assert!((shrunk_max - 0.0).abs() < 0.01);
        assert!((shrunk_sticky - 200.0).abs() < 0.01);
    }

    #[test]
    fn horizontal_scroll_matches_visible_lines_and_freezes_only_during_drag() {
        // When scroll_x == 0 and visible lines fit in viewport, no horizontal scrollbar exists.
        let (scroll_x, max_scroll_x, _) =
            compute_horizontal_scroll(0.0, 8000.0, 650.0, 0.0, 800.0, 8.0, false, false);
        assert_eq!(scroll_x, 0.0);
        assert_eq!(max_scroll_x, 0.0);

        // When a visible line exceeds the viewport, max_scroll_x stops right after its end + pad.
        let (_, max_scroll_x, _) =
            compute_horizontal_scroll(0.0, 8000.0, 1000.0, 0.0, 800.0, 8.0, false, false);
        assert!((max_scroll_x - 224.0).abs() < 0.01);

        // While actively dragging the scrollbar thumb, sticky width stays frozen to prevent jump.
        let (_, drag_max, _) =
            compute_horizontal_scroll(400.0, 2000.0, 600.0, 0.0, 800.0, 8.0, false, true);
        assert!((drag_max - 1224.0).abs() < 0.01);
    }

    #[test]
    fn paths_equal_avoids_filesystem_canonicalization() {
        assert!(paths_equal(
            PathBuf::from(r"D:\Nib\README.md").as_path(),
            PathBuf::from(r"d:\nib\readme.md").as_path()
        ));
        assert!(paths_equal(
            PathBuf::from(r"\\?\D:\Nib\src\main.rs").as_path(),
            PathBuf::from(r"D:\Nib\src\main.rs").as_path()
        ));
        assert!(!paths_equal(
            PathBuf::from(r"D:\Nib\a.rs").as_path(),
            PathBuf::from(r"D:\Nib\b.rs").as_path()
        ));
    }

    #[test]
    fn shared_window_settings_have_one_writer_and_isolated_documents() {
        let shared = Rc::new(RefCell::new(SharedUi {
            settings: Settings::default(),
            keywords: crate::keyword_rules::KeywordRules::default(),
            recent: Vec::new(),
            epoch: 0,
        }));
        let mut first_document = Document::from_text("first window");
        let mut second_document = Document::from_text("second window");
        {
            let mut shared = shared.borrow_mut();
            shared.settings.font_size = 15.0;
            shared.settings.dark = true;
            shared.epoch += 1;
        }
        assert_eq!(shared.borrow().settings.font_size, 15.0);
        assert!(shared.borrow().settings.dark);
        first_document.insert("A");
        second_document.insert("B");
        assert_eq!(first_document.text(), "Afirst window");
        assert_eq!(second_document.text(), "Bsecond window");
    }

    #[test]
    fn split_panes_keep_independent_view_state_and_share_one_document() {
        let mut document = Document::from_text("one\ntwo\nthree\nfour");
        document.set_cursor(nib_core::Position::new(0, 2), false);
        let left = PaneState {
            top_line: 0,
            scroll_x: 0.0,
            wrap: false,
            view: document.view_snapshot(),
            ..PaneState::default()
        };
        document.select_char_offsets(6, 9);
        let right = PaneState {
            top_line: 2,
            scroll_x: 24.0,
            wrap: true,
            view: document.view_snapshot(),
            ..PaneState::default()
        };

        document.restore_view(&left.view);
        assert_eq!(document.cursor(), nib_core::Position::new(0, 2));
        assert!(document.selection().is_none());
        assert_eq!(left.top_line, 0);
        assert_eq!(right.top_line, 2);
        assert_eq!(right.scroll_x, 24.0);
        assert!(right.wrap);

        document.restore_view(&right.view);
        assert!(document.selection().is_some());

        let before = document.text();
        document.insert("X");
        assert_ne!(document.text(), before);
        document.undo();
        assert_eq!(document.text(), before);
    }

    #[test]
    fn split_wrap_index_and_fold_hidden_lines_do_not_mutate_text() {
        let mut document =
            Document::from_text("fn main() {\n  let value = 1;\n  value\n}\nfn other() {}\n");
        let text = document.text();
        let snapshot = document.wrap_snapshot().unwrap();
        let hidden = vec![false, false, true, true, false, false];
        let index =
            WrapIndex::build_with_hidden(&snapshot, document.revision(), 12, &hidden, &|| true)
                .unwrap();
        assert!(index.total_rows() <= document.line_count());
        assert_eq!(index.line_for_row(0), 0);
        assert!(index.row_for_line(4) >= 1);

        document.set_cursor(nib_core::Position::new(4, 0), false);
        let right = document.view_snapshot();
        document.restore_view(&right);
        assert_eq!(document.text(), text);
    }

    #[test]
    fn cloned_wrap_indexes_follow_the_same_edit() {
        let mut document = Document::from_text(
            "short line one\nshort line two\nshort line three\nshort line four\n",
        );
        let snapshot = document.wrap_snapshot().unwrap();
        let index =
            WrapIndex::build_with_hidden(&snapshot, document.revision(), 8, &[], &|| true).unwrap();
        let mut left = index.clone();
        let mut right = index;

        document.set_cursor(nib_core::Position::new(1, 0), false);
        document.insert("a much longer replacement line with many words\n");
        let change = document.last_change().unwrap();
        let revision = document.revision();
        let start_line = document
            .position_for_char_offset(change.start)
            .unwrap()
            .line;
        let end_line = document
            .position_for_char_offset(change.new_end)
            .unwrap()
            .line;
        let line_count = document.line_count();
        let snapshot = document.wrap_snapshot().unwrap();
        let edit = || crate::wrap::WrapEdit {
            start_line,
            new_end_line: end_line,
            new_line_count: line_count,
        };

        assert!(left.apply_change(&snapshot, revision, 8, edit(), &[]));
        assert!(right.apply_change(&snapshot, revision, 8, edit(), &[]));
        assert_eq!(left.revision, revision);
        assert_eq!(right.revision, revision);
        assert_eq!(left.total_rows(), right.total_rows());
        assert_eq!(
            left.row_for_line(line_count.saturating_sub(1)),
            right.row_for_line(line_count.saturating_sub(1))
        );
    }
}
