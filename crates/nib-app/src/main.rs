#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod baseline;
mod document;
mod render;
mod session;
mod settings;
mod tokens;
mod tsf;

use std::cell::RefCell;
use std::collections::HashMap;
use std::error::Error;
use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use document::{Document, FileStamp, MoveDirection, TextChange};
use nib_core::search::{self, SearchMatch, SearchOptions};
use nib_syntax::{LanguageId, StyleSpan, SyntaxRequest, SyntaxService};
use render::{
    CommandItemView, CommandPaletteView, DocumentView, Mode, Model, Renderer, SettingsRowView,
    SettingsView, TabView,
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
    DeleteObject, EndPaint, GetDC, InvalidateRect, ReleaseDC, ScreenToClient, SelectObject,
    UpdateWindow, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HBITMAP, HDC, HGDIOBJ,
    PAINTSTRUCT, SRCCOPY,
};
use windows::Win32::Media::{timeBeginPeriod, timeEndPeriod};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, SetClipboardData,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows::Win32::System::Ole::CF_UNICODETEXT;
use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX};
use windows::Win32::System::SystemInformation::GetSystemTimeAsFileTime;
use windows::Win32::System::SystemServices::MK_LBUTTON;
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
    ActivateKeyboardLayout, GetKeyState, LoadKeyboardLayoutW, ReleaseCapture, SetCapture, SetFocus,
    KLF_ACTIVATE, KLF_SETFORPROCESS, VK_CONTROL, VK_MENU, VK_SHIFT,
};
use windows::Win32::UI::Shell::{DragAcceptFiles, DragFinish, DragQueryFileW, HDROP};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClientRect, GetCursorPos,
    GetMessageW, GetSystemMetrics, GetWindowRect, KillTimer, LoadCursorW, MessageBoxW,
    PeekMessageW, PostQuitMessage, RegisterClassW, SetCursor, SetForegroundWindow, SetTimer,
    SetWindowLongPtrW, ShowWindow, TranslateMessage, CS_HREDRAW, CS_VREDRAW, GWLP_USERDATA,
    HTBOTTOM, HTBOTTOMLEFT, HTBOTTOMRIGHT, HTCAPTION, HTCLIENT, HTLEFT, HTRIGHT, HTTOP, HTTOPLEFT,
    HTTOPRIGHT, IDC_ARROW, IDC_SIZEWE, IDNO, IDYES, MB_ICONWARNING, MB_OK, MB_YESNO,
    MB_YESNOCANCEL, MESSAGEBOX_STYLE, MSG, PM_REMOVE, SM_CXSCREEN, SM_CYSCREEN, SW_MAXIMIZE,
    SW_MINIMIZE, SW_SHOWNOACTIVATE, WM_ACTIVATE, WM_CHAR, WM_CLOSE, WM_DESTROY, WM_DPICHANGED,
    WM_DROPFILES, WM_ERASEBKGND, WM_KEYDOWN, WM_KEYUP, WM_KILLFOCUS, WM_LBUTTONDOWN, WM_LBUTTONUP,
    WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCHITTEST, WM_PAINT, WM_QUIT, WM_SETCURSOR, WM_SETFOCUS,
    WM_SIZE, WM_SYSKEYDOWN, WM_SYSKEYUP, WM_TIMER, WNDCLASSW, WS_MAXIMIZEBOX, WS_MINIMIZEBOX,
    WS_POPUP, WS_SYSMENU, WS_THICKFRAME,
};

const VIRTUAL_TOTAL: usize = 1_000_000;
const VIRTUAL_ROWS: usize = 64;
const TITLE_HEIGHT: f32 = 36.0;
const ACTIVITY_WIDTH: f32 = 44.0;
const SIDEBAR_WIDTH: f32 = 248.0;
const SIDEBAR_MIN_WIDTH: f32 = 160.0;
const SIDEBAR_MAX_WIDTH: f32 = 420.0;
const SIDEBAR_DRAG_EDGE: f32 = 4.0;
const GUTTER_WIDTH: f32 = 48.0;
const TABBAR_HEIGHT: f32 = 36.0;
const STATUS_HEIGHT: f32 = 28.0;
const FINDBAR_WIDTH: f32 = 480.0;
const FINDBAR_ROW_HEIGHT: f32 = 44.0;
const FINDBAR_REPLACE_HEIGHT: f32 = 84.0;
const TIMER_SCROLL: usize = 1;
const TIMER_DEADLINE: usize = 2;
const TIMER_IME: usize = 3;
const TIMER_SNAPSHOT: usize = 4;
const TIMER_DISK: usize = 5;
const TIMER_SYNTAX: usize = 6;
const TSF_WINDOW_CONTEXT: usize = 2048;
const TSF_WINDOW_SAFE: usize = 512;
const SEARCH_TEXT_LIMIT_BYTES: usize = 32 * 1024 * 1024;
const SEARCH_MATCH_LIMIT: usize = 10_000;
const SYNTAX_TEXT_LIMIT_BYTES: usize = 16 * 1024 * 1024;
const SYNTAX_IDLE_MS: u64 = 350;
const SYNTAX_WINDOW_LINES: usize = 8192;
const SYNTAX_WINDOW_MARGIN: usize = 2048;
const SYNTAX_WINDOW_BUCKET: usize = 1024;
const FONT_PRESETS: [f32; 5] = [10.0, 11.0, 12.0, 13.0, 15.0];
const LINE_WIDTH_PRESETS: [usize; 5] = [60, 80, 100, 120, 160];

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

struct Params {
    probe: Probe,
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

struct TabSlot {
    document: Option<Document>,
    top_line: usize,
    external_ack: Option<FileStamp>,
    external_missing_ack: bool,
}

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

enum FindHit {
    Query,
    Replace,
    Previous,
    Next,
    Close,
    ToggleCase,
    ToggleWord,
    ToggleRegex,
    ReplaceOne,
    ReplaceAll,
}

struct SyntaxTextCache {
    revision: u64,
    base_line: usize,
    end_line: usize,
    text: Arc<str>,
}

struct Prefetched {
    settings: Settings,
    factory: ID2D1Factory,
    renderer: Renderer,
}

fn prefetch_startup() -> JoinHandle<Result<Prefetched, String>> {
    std::thread::Builder::new()
        .name("nib-startup".to_string())
        .spawn(|| {
            let settings = Settings::load();
            let factory = render::factory().map_err(|error| error.to_string())?;
            let renderer = Renderer::new().map_err(|error| error.to_string())?;
            Ok(Prefetched {
                settings,
                factory,
                renderer,
            })
        })
        .expect("spawn startup prefetch")
}

#[derive(Clone, Copy, Debug)]
enum Damage {
    Full,
    Lines {
        top: usize,
        first: usize,
        last: usize,
    },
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
}

fn tsf_selection_utf16(document: &Document) -> (i32, i32) {
    let cursor = document.utf16_offset_for_char(document.cursor_char_offset());
    let anchor = document.utf16_offset_for_char(document.anchor_char_offset());
    (anchor as i32, cursor as i32)
}

fn build_tsf_window(document: &Document) -> TsfWindow {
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
    TsfWindow {
        start_utf16,
        units,
        selection: (anchor_utf16.max(0) as usize, cursor_utf16.max(0) as usize),
        line_first: start_line,
        line_starts,
        line_ends,
        line_prefix_width,
    }
}

fn fill_tsf_window(document: &Document, state: &mut TextState, force: bool) -> Option<usize> {
    let window = build_tsf_window(document);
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
        },
    );
    state.revision += 1;
    Some(old_len)
}

fn ime_commit_required(composition: Option<(i32, i32)>) -> bool {
    composition.is_some()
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
    model: Model,
    document: Document,
    tabs: Vec<TabSlot>,
    active_tab: usize,
    hover_tab: Option<usize>,
    recent: Vec<PathBuf>,
    session_enabled: bool,
    state: Option<Rc<RefCell<TextState>>>,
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
    last_input: Instant,
    settings: Settings,
    command_open: bool,
    command_query: String,
    command_selected: usize,
    settings_open: bool,
    settings_selected: usize,
    shortcut_capture: Option<Action>,
    font_size: f32,
    line_height: f32,
    mono_advance: f32,
    line_width: usize,
    sidebar_width: f32,
    sidebar_dragging: bool,
    damage: Damage,
}

impl App {
    fn new(
        params: Params,
        hwnd: HWND,
        boot_started: Instant,
        pre_main_ms: f64,
        mut phases: Vec<(&'static str, f64)>,
        prefetched: Prefetched,
    ) -> Result<Self, Box<dyn Error>> {
        let mut mark = |name: &'static str| {
            phases.push((name, boot_started.elapsed().as_secs_f64() * 1000.0));
        };
        mark("app_new");
        let Prefetched {
            settings,
            factory,
            renderer,
        } = prefetched;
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
            && std::env::var_os("NIB_NO_SESSION").is_none();
        let restore_session = session_enabled
            && params.files.is_empty()
            && std::env::var_os("NIB_OPEN_PATH").is_none();
        let session = if restore_session {
            Session::load()
        } else {
            Session::default()
        };
        let mut recent = session.recent.clone();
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
        if documents.is_empty() {
            documents.push(Document::new());
            active_index = 0;
        }
        let mut tabs = Vec::with_capacity(documents.len());
        let mut active_document = None;
        for (index, document) in documents.into_iter().enumerate() {
            let external_ack = document.disk_stamp();
            let slot = if index == active_index {
                active_document = Some(document);
                TabSlot {
                    document: None,
                    top_line: 0,
                    external_ack,
                    external_missing_ack: false,
                }
            } else {
                TabSlot {
                    document: Some(document),
                    top_line: 0,
                    external_ack,
                    external_missing_ack: false,
                }
            };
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
            active_line: if params.probe == Probe::Virtual {
                None
            } else {
                Some(cursor_line)
            },
            active_text: document.cursor_line_text(),
            composition: None,
            preedit: String::new(),
            find_open: false,
            document: None,
            tabs: Vec::new(),
            hover_tab: None,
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
            command_palette: None,
            settings_page: None,
        };

        let state = if params.probe == Probe::Virtual || document.is_read_only() {
            None
        } else {
            let state = TextState::new(hwnd, "");
            fill_tsf_window(&document, &mut state.borrow_mut(), false);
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

        Ok(Self {
            params,
            hwnd,
            factory,
            renderer,
            target,
            dc_surface,
            target_size: (width, height),
            target_scale: scale,
            model,
            document,
            tabs,
            active_tab: active_index,
            hover_tab: None,
            recent,
            session_enabled,
            state,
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
            last_input: Instant::now() - Duration::from_secs(1),
            settings,
            command_open: false,
            command_query: String::new(),
            command_selected: 0,
            settings_open: false,
            settings_selected: 0,
            shortcut_capture: None,
            font_size,
            line_height,
            mono_advance,
            line_width,
            sidebar_width,
            sidebar_dragging: false,
            damage: Damage::Full,
        })
    }

    fn mark_input(&mut self) {
        self.last_input = Instant::now();
        self.pending_key = Some(Instant::now());
    }

    fn mark_phase(&mut self, name: &'static str) {
        self.phases
            .push((name, self.boot_started.elapsed().as_secs_f64() * 1000.0));
    }

    fn focus_editor(&self) {
        if let Some(tsf) = &self.tsf {
            let _ = tsf.focus();
        }
    }

    fn blur_editor(&self) {
        if let Some(tsf) = &self.tsf {
            let _ = tsf.blur();
        }
    }

    fn commit_ime_before_blur(&self) {
        let Some(tsf) = &self.tsf else {
            return;
        };
        let active = self
            .state
            .as_ref()
            .is_some_and(|state| ime_commit_required(state.borrow().composition));
        if active {
            let _ = tsf.key_down(true, WPARAM(0x20), LPARAM(0x0039_0001));
            let _ = tsf.key_down(false, WPARAM(0x20), LPARAM(0xC039_0001u32 as i32 as isize));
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

    fn open_command_palette(&mut self) {
        self.model.find_open = false;
        self.find_focus = false;
        self.goto_mode = false;
        self.settings_open = false;
        self.shortcut_capture = None;
        self.command_open = true;
        self.command_query.clear();
        self.command_selected = 0;
        self.blur_editor();
        self.render();
    }

    fn close_command_palette(&mut self) {
        self.command_open = false;
        self.command_query.clear();
        self.command_selected = 0;
        self.focus_editor();
        self.render();
    }

    fn open_settings(&mut self) {
        self.model.find_open = false;
        self.find_focus = false;
        self.goto_mode = false;
        self.command_open = false;
        self.command_query.clear();
        self.settings_open = true;
        self.settings_selected = 0;
        self.shortcut_capture = None;
        self.blur_editor();
        self.render();
    }

    fn close_settings(&mut self) {
        self.settings_open = false;
        self.shortcut_capture = None;
        let _ = self.settings.save();
        self.focus_editor();
        self.render();
    }

    fn toggle_theme(&mut self) {
        self.settings.dark = !self.settings.dark;
        self.params.dark = self.settings.dark;
        self.model.dark = self.settings.dark;
        configure_window(self.hwnd, self.settings.dark);
        let _ = self.settings.save();
        self.render();
    }

    fn settings_row_action(&self, index: usize) -> Option<Action> {
        index
            .checked_sub(3)
            .and_then(|slot| Action::ALL.get(slot).copied())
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
                let _ = self.settings.save();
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
                let _ = self.settings.save();
                self.render();
            }
            _ => {}
        }
    }

    fn execute_action(&mut self, action: Action) {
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
            Action::Save => {
                self.settings_open = false;
                self.save_document(false);
            }
            Action::SaveAs => {
                self.settings_open = false;
                self.save_document(true);
            }
            Action::Find => {
                self.settings_open = false;
                self.open_find(false);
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
            Action::ToggleTheme => {
                self.settings_open = false;
                self.toggle_theme();
            }
            Action::Settings => self.open_settings(),
        }
        if !self.settings_open && !self.command_open {
            self.focus_editor();
        }
    }

    fn open_goto(&mut self) {
        self.model.find_open = true;
        self.find_focus = true;
        self.goto_mode = true;
        self.goto_text.clear();
        self.find_count.clear();
        self.find_matches.clear();
        self.find_index = 0;
        self.blur_editor();
        self.render();
    }

    fn start_tsf(&mut self) {
        if self.params.probe == Probe::Virtual || self.tsf.is_some() {
            return;
        }
        if self.document.is_read_only() {
            self.mark_phase("tsf_skipped_read_only");
            return;
        }
        let Some(state) = self.state.clone() else {
            return;
        };
        let com = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        self.com_initialized = com.is_ok();
        match Tsf::initialize(self.hwnd, state) {
            Ok(tsf) => {
                let _ = tsf.focus();
                self.tsf = Some(tsf);
                self.tsf_error = None;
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
        self.tsf = None;
        self.state = None;
        self.last_tsf_revision = 0;
        self.composition_before = None;
        if self.document.is_read_only() {
            self.model.active_text = self.document.cursor_line_text();
            return;
        }
        let state = TextState::new(self.hwnd, "");
        fill_tsf_window(&self.document, &mut state.borrow_mut(), false);
        self.last_tsf_revision = state.borrow().revision;
        self.model.active_text = self.document.cursor_line_text();
        self.state = Some(state);
        self.start_tsf();
    }

    fn cancel_input(&mut self) {
        self.pending_key = None;
    }

    fn wants_global_key(&self, key: u32) -> bool {
        if self.command_open || self.settings_open {
            return false;
        }
        let control = unsafe { GetKeyState(VK_CONTROL.0 as i32) < 0 };
        let shift = unsafe { GetKeyState(VK_SHIFT.0 as i32) < 0 };
        let alt = unsafe { GetKeyState(VK_MENU.0 as i32) < 0 };
        self.settings.action_for(key, control, shift, alt).is_some()
    }

    fn visible_rows(&self) -> usize {
        let editor_top = TITLE_HEIGHT + TABBAR_HEIGHT;
        let status_top = self.target_size.1 as f32 / self.scale - STATUS_HEIGHT;
        (((status_top - editor_top) / self.line_height).ceil() as usize + 1).max(1)
    }

    fn tab_document(&self, index: usize) -> Option<&Document> {
        if index == self.active_tab {
            Some(&self.document)
        } else {
            self.tabs.get(index)?.document.as_ref()
        }
    }

    fn tab_title(&self, index: usize) -> String {
        self.tab_document(index)
            .map(Document::display_name)
            .unwrap_or_else(|| "未命名".to_string())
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
        self.tabs[self.active_tab].top_line = self.model.top_line;
        let Some(target) = self.tabs[index].document.take() else {
            return;
        };
        let previous = std::mem::replace(&mut self.document, target);
        self.tabs[self.active_tab].document = Some(previous);
        self.active_tab = index;
        self.reset_syntax();
        self.model.top_line = self.tabs[index].top_line;
        self.model.find_open = false;
        self.find_focus = false;
        self.goto_mode = false;
        self.reset_find_state();
        self.composition_before = None;
        self.rebind_tsf_for_document();
        self.check_external_change();
        self.save_session();
        self.render();
    }

    fn add_document_tab(&mut self, document: Document) {
        self.tabs[self.active_tab].top_line = self.model.top_line;
        let external_ack = document.disk_stamp();
        self.tabs.push(TabSlot {
            document: Some(document),
            top_line: 0,
            external_ack,
            external_missing_ack: false,
        });
        self.activate_tab(self.tabs.len() - 1);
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
                self.record_recent(&path);
                self.add_document_tab(document);
            }
            Err(error) => show_message(self.hwnd, "打开失败", &error),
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
        if !self.session_enabled {
            return;
        }
        let (files, active) = self.session_files();
        let session = Session {
            files,
            recent: self.recent.clone(),
            active,
        };
        if let Err(error) = session.save() {
            eprintln!("save session: {error}");
        }
    }

    fn confirm_tab_discard(&mut self, index: usize) -> bool {
        if !self.tab_dirty(index) {
            return true;
        }
        let title = self.tab_title(index);
        let result = message_box(
            self.hwnd,
            &format!("“{title}”有未保存的更改。"),
            "Nib",
            MESSAGEBOX_STYLE(MB_YESNOCANCEL.0 | MB_ICONWARNING.0),
        );
        if result == IDYES {
            if index != self.active_tab {
                self.activate_tab(index);
            }
            self.save_document(false)
        } else {
            result == IDNO
        }
    }

    fn confirm_all_discard(&mut self) -> bool {
        for index in 0..self.tabs.len() {
            if !self.confirm_tab_discard(index) {
                return false;
            }
        }
        true
    }

    fn close_tab(&mut self, index: usize) {
        if index >= self.tabs.len() || !self.confirm_tab_discard(index) {
            return;
        }
        if self.tabs.len() == 1 {
            self.document = Document::new();
            self.tabs[0] = TabSlot {
                document: None,
                top_line: 0,
                external_ack: None,
                external_missing_ack: false,
            };
            self.active_tab = 0;
            self.reset_syntax();
            self.model.top_line = 0;
            self.model.find_open = false;
            self.find_focus = false;
            self.goto_mode = false;
            self.reset_find_state();
            self.composition_before = None;
            self.rebind_tsf_for_document();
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
            self.reset_syntax();
            self.model.top_line = self.tabs[next].top_line;
            self.model.find_open = false;
            self.find_focus = false;
            self.goto_mode = false;
            self.reset_find_state();
            self.composition_before = None;
            self.rebind_tsf_for_document();
        } else {
            self.tabs.remove(index);
            if index < self.active_tab {
                self.active_tab -= 1;
            }
        }
        self.save_session();
        self.render();
    }

    fn check_external_change(&mut self) {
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
            show_message(
                self.hwnd,
                "磁盘上的文件已被外部修改",
                &format!("“{name}”在 Nib 外被修改或删除。继续编辑并在之后保存会覆盖磁盘内容。"),
            );
        } else if current.is_none() {
            show_message(
                self.hwnd,
                "文件已被删除",
                &format!("“{name}”已不在磁盘上。当前缓冲区仍保留。"),
            );
        } else {
            let result = message_box(
                self.hwnd,
                &format!("“{name}”已在磁盘上被修改，是否重新加载？"),
                "Nib",
                MESSAGEBOX_STYLE(MB_YESNO.0 | MB_ICONWARNING.0),
            );
            if result == IDYES {
                match self.document.reload_from_disk() {
                    Ok(()) => {
                        self.model.top_line = 0;
                        self.model.find_open = false;
                        self.find_focus = false;
                        self.goto_mode = false;
                        self.rebind_tsf_for_document();
                    }
                    Err(error) => show_message(self.hwnd, "重新加载失败", &error),
                }
            }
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
        let tsf_snapshot = self.state.as_ref().and_then(|state| {
            let mut state = state.borrow_mut();
            if state.revision == self.last_tsf_revision {
                return None;
            }
            Some((
                state.revision,
                std::mem::take(&mut state.pending_edits),
                state.pending_selection.take(),
                state.composition,
                state.selection,
            ))
        });
        if let Some((revision, edits, pending_selection, composition, selection)) = tsf_snapshot {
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
            let mut changed = false;
            for edit in edits {
                let start = self.document.char_offset_for_utf16(edit.start);
                let end = self.document.char_offset_for_utf16(edit.old_end);
                let inserted = String::from_utf16_lossy(&edit.inserted);
                let cursor = self
                    .document
                    .char_offset_for_utf16(edit.selection.1.max(0) as usize);
                let anchor = self
                    .document
                    .char_offset_for_utf16(edit.selection.0.max(0) as usize);
                if self
                    .document
                    .replace_range_from_external(
                        start,
                        end,
                        &inserted,
                        cursor,
                        anchor,
                        !composition_active,
                    )
                    .is_some()
                {
                    changed = true;
                }
            }
            if !changed {
                let target = pending_selection.unwrap_or(selection);
                let cursor = self
                    .document
                    .char_offset_for_utf16(target.1.max(0) as usize);
                let anchor = self
                    .document
                    .char_offset_for_utf16(target.0.max(0) as usize);
                self.document.set_selection_from_external(cursor, anchor);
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
        self.recenter_tsf_window(false);

        let cursor = self.document.cursor();
        let visible_rows = self.visible_rows();
        if cursor.line < self.model.top_line {
            self.model.top_line = cursor.line;
        } else if cursor.line >= self.model.top_line + visible_rows {
            self.model.top_line = cursor.line + 1 - visible_rows;
        }
        let lines = (0..visible_rows)
            .map(|row| self.document.line_text(self.model.top_line + row))
            .collect();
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
        let syntax = (0..visible_rows)
            .map(|row| {
                self.syntax_lines
                    .get(&(self.model.top_line + row))
                    .cloned()
                    .unwrap_or_default()
            })
            .collect();
        self.model.document = Some(DocumentView {
            title: self.document.display_name(),
            lines,
            cursor: (cursor.line, cursor.column),
            selection,
            composition,
            selection_len: self.document.selection_text().chars().count(),
            status_right: format!(
                "{}    {}    {}    {}{}",
                self.syntax_language
                    .map(LanguageId::label)
                    .unwrap_or("Plain Text"),
                self.document.encoding().label(),
                self.document.line_ending().label(),
                format_file_size(self.document.byte_len()),
                if self.document.is_read_only() {
                    "    只读"
                } else {
                    ""
                }
            ),
            find_query: if self.goto_mode {
                format!("转到行 {}", self.goto_text)
            } else {
                self.find_query.clone()
            },
            find_count: self.find_count.clone(),
            replace_text: self.replace_text.clone(),
            find_replace: self.find_replace_mode,
            find_case: self.find_options.case_sensitive,
            find_word: self.find_options.whole_word,
            find_regex: self.find_options.regex,
            find_replace_focus: self.find_field == FindField::Replace,
            extra_cursors: self
                .document
                .extra_cursors()
                .iter()
                .map(|cursor| (cursor.cursor.line, cursor.cursor.column))
                .collect(),
            syntax,
        });
        self.model.font_size = self.font_size;
        self.model.line_width = self.line_width;
        self.model.sidebar_width = self.sidebar_width;
        if self.command_open {
            let actions = self.filtered_actions();
            if !actions.is_empty() {
                self.command_selected = self.command_selected.min(actions.len() - 1);
            } else {
                self.command_selected = 0;
            }
            self.model.command_palette = Some(CommandPaletteView {
                query: self.command_query.clone(),
                items: actions
                    .iter()
                    .map(|action| CommandItemView {
                        label: action.label().to_string(),
                        shortcut: self.settings.chord(*action).to_string(),
                    })
                    .collect(),
                selected: self.command_selected,
            });
        } else {
            self.model.command_palette = None;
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
            self.model.settings_page = Some(SettingsView { rows });
        } else {
            self.model.settings_page = None;
        }
        if self.model.mode == Mode::Shell || self.model.mode == Mode::Ime {
            self.line_fetches += visible_rows.min(self.document.line_count());
        }
    }

    fn clear_composition(&mut self) {
        if let Some(state) = &self.state {
            let mut state = state.borrow_mut();
            if state.composition.take().is_some() {
                state.revision += 1;
                drop(state);
                self.render();
            }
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

    fn update_text_geometry(&mut self) {
        let Some(state) = &self.state else {
            return;
        };
        let scale = self.scale;
        let row = self
            .document
            .cursor()
            .line
            .saturating_sub(self.model.top_line);
        let logical_x = ACTIVITY_WIDTH + self.sidebar_width + GUTTER_WIDTH + 8.0;
        let logical_y = TITLE_HEIGHT + TABBAR_HEIGHT + row as f32 * self.line_height;
        let mut origin = POINT {
            x: (logical_x * scale).round() as i32,
            y: (logical_y * scale).round() as i32,
        };
        unsafe {
            let _ = ClientToScreen(self.hwnd, &mut origin);
        }
        let mut editor_left = POINT {
            x: ((ACTIVITY_WIDTH + self.sidebar_width) * scale).round() as i32,
            y: ((TITLE_HEIGHT + TABBAR_HEIGHT) * scale).round() as i32,
        };
        let mut editor_right = POINT {
            x: self.target_size.0 as i32,
            y: ((720.0 - STATUS_HEIGHT) * scale).round() as i32,
        };
        unsafe {
            let _ = ClientToScreen(self.hwnd, &mut editor_left);
            let _ = ClientToScreen(self.hwnd, &mut editor_right);
        }
        let mut state = state.borrow_mut();
        state.screen_origin = (origin.x, origin.y);
        state.line_height = (self.line_height * scale).round() as i32;
        state.advance = self.mono_advance * scale;
        state.caret_line = self.document.cursor().line;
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

    fn current_language(&self) -> Option<LanguageId> {
        if self.document.byte_len() > SYNTAX_TEXT_LIMIT_BYTES {
            return None;
        }
        self.document.path().and_then(nib_syntax::detect)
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
        let start = self.model.top_line.min(line_count - 1);
        let end = (start + self.visible_rows() + 2).min(line_count);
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
            self.render_ms.push(elapsed);
            if input_render {
                self.input_render_ms.push(elapsed);
            }
        }
    }

    fn render_edit(&mut self, before_lines: usize, before_top: usize, line: usize) {
        let mut first = line.saturating_sub(1);
        let mut last = line + 1;
        if let Some((start, end)) = self.document.selection() {
            first = first.min(start.line).min(end.line);
            last = last.max(start.line).max(end.line);
        }
        if let Some((start, end)) = self.model.bracket_match {
            first = first.min(start.0).min(end.0);
            last = last.max(start.0).max(end.0);
        }
        if self.document.line_count() == before_lines && self.model.top_line == before_top {
            self.damage = Damage::Lines {
                top: before_top,
                first,
                last,
            };
        } else {
            self.damage = Damage::Full;
        }
        self.render();
    }

    fn render_inner(&mut self) {
        let damage = self.damage;
        self.damage = Damage::Full;
        if self.params.probe == Probe::Virtual {
            self.line_fetches += VIRTUAL_ROWS;
        }
        let syntax_changed = self.poll_syntax();
        self.maybe_request_syntax();
        self.sync_model();
        if let Err(error) = self.ensure_target() {
            eprintln!("render target: {error}");
            return;
        }
        self.update_text_geometry();
        let (width, height) = self.target_size;
        if width == 0 || height == 0 {
            return;
        }
        let damage_rows = match damage {
            Damage::Lines { top, first, last } if top == self.model.top_line => {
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
            TITLE_HEIGHT + TABBAR_HEIGHT + row as f32 * self.line_height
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
                return;
            }
            self.flush_ms
                .push(flush_started.elapsed().as_secs_f64() * 1000.0);
            let blit_started = Instant::now();
            if let Err(error) = surface.blit(self.hwnd) {
                eprintln!("DC blit: {error}");
                self.dc_surface = None;
                return;
            }
            self.blit_ms
                .push(blit_started.elapsed().as_secs_f64() * 1000.0);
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
                return;
            }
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
        }
        let warmed_up = self
            .first_frame_instant
            .map(|started| started.elapsed() >= Duration::from_secs(1))
            .unwrap_or(false);
        if warmed_up {
            if let Some(previous) = self.last_frame {
                self.frame_ms
                    .push(now.duration_since(previous).as_secs_f64() * 1000.0);
            }
        }
        self.last_frame = Some(now);
        if let Some(pending) = self.pending_key.take() {
            let elapsed = now.duration_since(pending).as_secs_f64() * 1000.0;
            if elapsed <= 250.0 {
                self.key_ms.push(elapsed);
            }
        }

        if self.model.mode == Mode::Virtual && self.auto_scroll {
            self.model.top_line = (self.model.top_line + 1).min(VIRTUAL_TOTAL - VIRTUAL_ROWS);
        }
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
        let changed = fill_tsf_window(&self.document, &mut guard, true).is_some();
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
        {
            let mut guard = state.borrow_mut();
            let selection = (anchor_utf16, cursor_utf16);
            if guard.selection != selection {
                guard.selection = selection;
                guard.revision += 1;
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
        let changed = fill_tsf_window(&self.document, &mut guard, true).is_some();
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
        let before_lines = self.document.line_count();
        let before_top = self.model.top_line;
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
        self.render_edit(before_lines, before_top, self.document.cursor().line);
    }

    fn insert_newline_auto(&mut self) {
        let before_lines = self.document.line_count();
        let before_top = self.model.top_line;
        if self.document.has_extra_cursors() {
            self.insert_text("\n");
            return;
        }
        if let Some(change) = self.document.insert_newline_auto() {
            self.sync_tsf_edit(change);
            self.notify_tsf_change(change);
        }
        self.render_edit(before_lines, before_top, self.document.cursor().line);
    }

    fn dedent_line(&mut self) {
        let before_lines = self.document.line_count();
        let before_top = self.model.top_line;
        if let Some(change) = self.document.dedent_line() {
            self.sync_tsf_edit(change);
            self.notify_tsf_change(change);
        }
        self.render_edit(before_lines, before_top, self.document.cursor().line);
    }

    fn backspace(&mut self) {
        let before_lines = self.document.line_count();
        let before_top = self.model.top_line;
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
        self.render_edit(before_lines, before_top, self.document.cursor().line);
    }

    fn on_char(&mut self, code: u32) {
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
            self.command_query.push(character);
            self.command_selected = 0;
            self.render();
            return;
        }
        if self.settings_open {
            return;
        }
        if self.model.find_open && self.find_focus {
            if self.goto_mode {
                if character.is_ascii_digit() {
                    self.goto_text.push(character);
                    self.render();
                }
            } else if self.find_replace_mode && self.find_field == FindField::Replace {
                self.replace_text.push(character);
                self.render();
            } else {
                self.find_query.push(character);
                self.refresh_find_matches();
                self.render();
            }
            return;
        }
        self.insert_text(&character.to_string());
    }

    fn on_key(&mut self, key: u32) {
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
                    let count = self.filtered_actions().len();
                    if count > 0 && self.command_selected + 1 < count {
                        self.command_selected += 1;
                        self.render();
                    }
                }
                0x0D => {
                    if let Some(action) =
                        self.filtered_actions().get(self.command_selected).copied()
                    {
                        self.execute_action(action);
                    }
                }
                0x08 => {
                    self.command_query.pop();
                    self.command_selected = 0;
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
                        let _ = self.settings.save();
                    }
                    self.render();
                }
                return;
            }
            match key {
                0x1B => self.close_settings(),
                0x26 => {
                    self.settings_selected = self.settings_selected.saturating_sub(1);
                    self.render();
                }
                0x28 => {
                    let last = 3 + settings::ACTION_COUNT - 1;
                    self.settings_selected = (self.settings_selected + 1).min(last);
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
                    if self.goto_mode {
                        self.goto_text.pop();
                    } else if self.find_replace_mode && self.find_field == FindField::Replace {
                        self.replace_text.pop();
                    } else {
                        self.find_query.pop();
                        self.refresh_find_matches();
                    }
                    self.render();
                }
                0x09 if self.find_replace_mode => {
                    self.find_field = if self.find_field == FindField::Query {
                        FindField::Replace
                    } else {
                        FindField::Query
                    };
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
                    self.model.find_open = false;
                    self.render();
                } else {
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
                    self.insert_text("    ");
                }
            }
            0x0D => self.insert_newline_auto(),
            0x25 => {
                self.document.move_all(MoveDirection::Left, shift);
                self.render();
            }
            0x26 => {
                self.document.move_all(MoveDirection::Up, shift);
                self.render();
            }
            0x27 => {
                self.document.move_all(MoveDirection::Right, shift);
                self.render();
            }
            0x28 => {
                self.document.move_all(MoveDirection::Down, shift);
                self.render();
            }
            0x21 => {
                for _ in 0..self.visible_rows() {
                    self.document.move_all(MoveDirection::Up, shift);
                }
                self.render();
            }
            0x22 => {
                for _ in 0..self.visible_rows() {
                    self.document.move_all(MoveDirection::Down, shift);
                }
                self.render();
            }
            0x24 => {
                if control {
                    self.document.move_all(MoveDirection::DocumentStart, shift);
                } else {
                    self.document.move_all(MoveDirection::Home, shift);
                }
                self.render();
            }
            0x23 => {
                if control {
                    self.document.move_all(MoveDirection::DocumentEnd, shift);
                } else {
                    self.document.move_all(MoveDirection::End, shift);
                }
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
                self.sync_tsf_from_document();
                self.render();
            }
            0x59 if control => {
                self.document.redo();
                self.sync_tsf_from_document();
                self.render();
            }
            0x53 if control => {
                self.save_document(shift);
            }
            0x54 if control => self.new_document(),
            0x57 if control => self.close_tab(self.active_tab),
            0x4F if control => self.open_document(),
            0x4E if control => self.new_document(),
            0x46 if control => self.open_find(false),
            0x48 if control => self.open_find(true),
            0x47 if control => {
                self.model.find_open = true;
                self.find_focus = true;
                self.goto_mode = true;
                self.goto_text.clear();
                self.find_count.clear();
                self.find_matches.clear();
                self.find_index = 0;
                if let Some(tsf) = &self.tsf {
                    let _ = tsf.blur();
                }
                self.render();
            }
            _ => {}
        }
    }

    fn close_find(&mut self) {
        self.model.find_open = false;
        self.find_focus = false;
        self.goto_mode = false;
        self.find_matches.clear();
        self.find_index = 0;
        self.find_count = "0/0".to_string();
        if let Some(tsf) = &self.tsf {
            let _ = tsf.focus();
        }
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

    fn open_find(&mut self, replace: bool) {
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
        if let Some(tsf) = &self.tsf {
            let _ = tsf.blur();
        }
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
            show_message(self.hwnd, "无法替换", "该文档以只读模式打开。");
            return;
        }
        if self.document.byte_len() > SEARCH_TEXT_LIMIT_BYTES {
            show_message(
                self.hwnd,
                "无法替换",
                "文件超过 32 MB，当前版本暂不支持替换。",
            );
            return;
        }
        self.refresh_find_matches();
        if self.find_matches.is_empty() {
            self.find_count = "无结果".to_string();
            self.render();
            return;
        }
        let index = self.find_index.min(self.find_matches.len() - 1);
        let found = self.find_matches[index];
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
                let inserted = new_chars
                    .saturating_sub(old_chars)
                    .saturating_add(found.end - found.start);
                if self.document.replace_whole_text(&replaced).is_some() {
                    self.sync_tsf_from_document();
                    self.document
                        .select_char_offsets(found.start + inserted, found.start + inserted);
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
                show_message(self.hwnd, "替换失败", &error);
                self.render();
            }
        }
    }

    fn replace_all(&mut self) {
        if self.document.is_read_only() {
            show_message(self.hwnd, "无法替换", "该文档以只读模式打开。");
            return;
        }
        if self.document.byte_len() > SEARCH_TEXT_LIMIT_BYTES {
            show_message(
                self.hwnd,
                "无法替换",
                "文件超过 32 MB，当前版本暂不支持替换。",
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
                show_message(self.hwnd, "替换失败", &error);
            }
        }
        self.render();
    }

    fn apply_goto(&mut self) {
        match self.goto_text.trim().parse::<usize>() {
            Ok(line) if line > 0 => {
                self.document.goto_line(line - 1);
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
            show_message(self.hwnd, "复制失败", &error);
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
            Err(error) => show_message(self.hwnd, "粘贴失败", &error),
        }
    }

    fn request_close(&mut self) {
        if !self.confirm_all_discard() {
            return;
        }
        self.save_session();
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }

    fn save_document(&mut self, save_as: bool) -> bool {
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
                let stamp = self.document.disk_stamp();
                self.tabs[self.active_tab].external_ack = stamp;
                self.tabs[self.active_tab].external_missing_ack = false;
                self.save_session();
                self.render();
                true
            }
            Err(error) => {
                show_message(self.hwnd, "保存失败", &error);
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
        self.add_document_tab(Document::new());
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
            if let Some(state) = &self.state {
                if tsf::refresh_composition(state) {
                    self.render();
                }
            }
        } else if id == TIMER_SNAPSHOT {
            self.save_snapshot();
            unsafe {
                let _ = KillTimer(Some(self.hwnd), TIMER_SNAPSHOT);
            }
        } else if id == TIMER_DISK {
            self.check_external_change();
        } else if id == TIMER_SYNTAX {
            let changed = self.poll_syntax();
            self.maybe_request_syntax();
            if let Some((first, last)) = changed {
                let top = self.model.top_line;
                self.damage = Damage::Lines { top, first, last };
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
        }
    }

    fn on_click(&mut self, x: i32, y: i32) {
        let logical_x = x as f32 / self.scale;
        let logical_y = y as f32 / self.scale;
        let logical_width = self.target_size.0 as f32 / self.scale;
        let logical_height = self.target_size.1 as f32 / self.scale;
        if self.command_open {
            if !self.command_contains(logical_x, logical_y, logical_width, logical_height) {
                self.close_command_palette();
            } else if let Some(index) =
                self.command_hit_at(logical_x, logical_y, logical_width, logical_height)
            {
                if let Some(action) = self.filtered_actions().get(index).copied() {
                    self.execute_action(action);
                }
            }
            return;
        }
        if self.settings_open {
            let layout = self.renderer.settings_layout(logical_width, logical_height);
            let inside = logical_x >= layout.x
                && logical_x < layout.x + layout.width
                && logical_y >= layout.y
                && logical_y < layout.y + layout.height;
            if !inside {
                self.close_settings();
            } else if let Some(index) =
                self.settings_hit_at(logical_x, logical_y, logical_width, logical_height)
            {
                self.settings_selected = index;
                if index >= 3 && logical_x >= layout.x + layout.width - 300.0 {
                    if let Some(action) = self.settings_row_action(index) {
                        self.shortcut_capture = Some(action);
                    }
                }
                self.render();
            }
            return;
        }
        if let Some(hit) = self.tab_hit_at(logical_x, logical_y) {
            match hit {
                TabHit::Tab(index) => self.activate_tab(index),
                TabHit::Close(index) => self.close_tab(index),
                TabHit::Plus => self.new_document(),
            }
            return;
        }
        let status_top = logical_height - STATUS_HEIGHT;
        if logical_y >= TITLE_HEIGHT
            && logical_y < status_top
            && (logical_x - (ACTIVITY_WIDTH + self.sidebar_width)).abs() <= SIDEBAR_DRAG_EDGE
        {
            self.sidebar_dragging = true;
            unsafe {
                SetCapture(self.hwnd);
            }
            return;
        }
        if let Some(index) = self.recent_hit_at(logical_x, logical_y) {
            if let Some(path) = self.recent.get(index).cloned() {
                self.open_path_in_tab(path);
            }
            return;
        }
        if let Some(hit) = self.find_hit_at(logical_x, logical_y) {
            self.apply_find_hit(hit);
            return;
        }
        if let Some(position) = self.editor_position_at(x, y) {
            let alt = unsafe { GetKeyState(VK_MENU.0 as i32) < 0 };
            if self.model.find_open {
                self.model.find_open = false;
                self.find_focus = false;
                self.goto_mode = false;
                if let Some(tsf) = &self.tsf {
                    let _ = tsf.focus();
                }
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
        if logical_x < ACTIVITY_WIDTH
            && logical_y > TITLE_HEIGHT
            && logical_y >= self.target_size.1 as f32 / self.scale - STATUS_HEIGHT - 48.0
            && logical_y < self.target_size.1 as f32 / self.scale - STATUS_HEIGHT
        {
            self.open_settings();
            return;
        }
        if logical_y > TITLE_HEIGHT {
            return;
        }
        if logical_x >= logical_width - 160.0 && logical_x < logical_width - 132.0 {
            self.open_find(false);
            return;
        }
        if logical_x >= logical_width - 36.0 {
            self.request_close();
        } else if logical_x >= logical_width - 60.0 {
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_MAXIMIZE);
            }
        } else if logical_x >= logical_width - 88.0 {
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_MINIMIZE);
            }
        } else if (logical_width - 132.0..logical_width - 104.0).contains(&logical_x) {
            self.open_settings();
        }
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
        logical_y >= TITLE_HEIGHT
            && logical_y < status_top
            && (logical_x - (ACTIVITY_WIDTH + self.sidebar_width)).abs() <= SIDEBAR_DRAG_EDGE
    }

    fn on_mouse_move(&mut self, x: i32, y: i32) {
        if self.sidebar_dragging {
            let logical_x = x as f32 / self.scale;
            self.sidebar_width =
                (logical_x - ACTIVITY_WIDTH).clamp(SIDEBAR_MIN_WIDTH, SIDEBAR_MAX_WIDTH);
            self.render();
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
        let hovered = self
            .tab_hit_at(x as f32 / self.scale, y as f32 / self.scale)
            .and_then(|hit| match hit {
                TabHit::Tab(index) | TabHit::Close(index) => Some(index),
                TabHit::Plus => None,
            });
        if hovered != self.hover_tab {
            self.hover_tab = hovered;
            self.render();
        }
    }

    fn finish_mouse_selection(&mut self) {
        self.mouse_selecting = false;
        if self.sidebar_dragging {
            self.sidebar_dragging = false;
            unsafe {
                let _ = ReleaseCapture();
            }
            self.settings.sidebar_width = self.sidebar_width.round() as u32;
            let _ = self.settings.save();
            self.render();
            return;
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
        if self.tabs.is_empty() {
            return None;
        }
        let editor_x = ACTIVITY_WIDTH + self.sidebar_width;
        let logical_width = self.target_size.0 as f32 / self.scale;
        let tab_y = TITLE_HEIGHT + 4.0;
        let tab_h = 28.0;
        if y < tab_y || y >= tab_y + tab_h || x < editor_x + 4.0 {
            return None;
        }
        let tab_w = render::tab_width(logical_width - editor_x - 44.0, self.tabs.len());
        let gap = 4.0;
        let mut tab_x = editor_x + 4.0;
        for index in 0..self.tabs.len() {
            if tab_x + tab_w > logical_width - 28.0 {
                return None;
            }
            if x >= tab_x && x < tab_x + tab_w {
                if x >= tab_x + tab_w - 20.0 {
                    return Some(TabHit::Close(index));
                }
                return Some(TabHit::Tab(index));
            }
            tab_x += tab_w + gap;
        }
        if x >= tab_x && x < tab_x + 24.0 {
            return Some(TabHit::Plus);
        }
        None
    }

    fn recent_hit_at(&self, x: f32, y: f32) -> Option<usize> {
        let sidebar_x = ACTIVITY_WIDTH;
        if x < sidebar_x || x >= sidebar_x + self.sidebar_width {
            return None;
        }
        let list_y = TITLE_HEIGHT + 40.0 + 28.0 + 10.0 + 10.0 * 24.0 + 8.0 + 24.0;
        let count = self.recent.len().min(8);
        if count == 0 || y < list_y || y >= list_y + count as f32 * 24.0 {
            return None;
        }
        Some(((y - list_y) / 24.0) as usize)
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

    fn find_hit_at(&self, x: f32, y: f32) -> Option<FindHit> {
        if !self.model.find_open {
            return None;
        }
        let width = self.target_size.0 as f32 / self.scale;
        let left = width - FINDBAR_WIDTH - 12.0;
        let top = TITLE_HEIGHT + TABBAR_HEIGHT + 12.0;
        let height = if self.find_replace_mode {
            FINDBAR_REPLACE_HEIGHT
        } else {
            FINDBAR_ROW_HEIGHT
        };
        if x < left || x >= left + FINDBAR_WIDTH || y < top || y >= top + height {
            return None;
        }
        let local_x = x - left;
        let local_y = y - top;
        if local_y < FINDBAR_ROW_HEIGHT {
            if (FINDBAR_WIDTH - 168.0..FINDBAR_WIDTH - 144.0).contains(&local_x) {
                return Some(FindHit::ToggleCase);
            }
            if (FINDBAR_WIDTH - 140.0..FINDBAR_WIDTH - 116.0).contains(&local_x) {
                return Some(FindHit::ToggleWord);
            }
            if (FINDBAR_WIDTH - 112.0..FINDBAR_WIDTH - 88.0).contains(&local_x) {
                return Some(FindHit::ToggleRegex);
            }
            if (FINDBAR_WIDTH - 76.0..FINDBAR_WIDTH - 52.0).contains(&local_x) {
                return Some(FindHit::Previous);
            }
            if (FINDBAR_WIDTH - 52.0..FINDBAR_WIDTH - 30.0).contains(&local_x) {
                return Some(FindHit::Next);
            }
            if local_x >= FINDBAR_WIDTH - 30.0 {
                return Some(FindHit::Close);
            }
            if local_x < 232.0 {
                return Some(FindHit::Query);
            }
            return None;
        }
        if !self.find_replace_mode {
            return None;
        }
        if (FINDBAR_WIDTH - 172.0..FINDBAR_WIDTH - 122.0).contains(&local_x) {
            return Some(FindHit::ReplaceOne);
        }
        if (FINDBAR_WIDTH - 116.0..FINDBAR_WIDTH - 66.0).contains(&local_x) {
            return Some(FindHit::ReplaceAll);
        }
        if local_x < 250.0 {
            return Some(FindHit::Replace);
        }
        None
    }

    fn command_layout(&self, width: f32, height: f32) -> render::CommandLayout {
        let count = self.filtered_actions().len();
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
        let layout = self.renderer.settings_layout(width, height);
        if x < layout.x
            || x >= layout.x + layout.width
            || y < layout.y + layout.header_height
            || y >= layout.y + layout.height
        {
            return None;
        }
        let row = ((y - layout.y - layout.header_height) / layout.row_height) as usize;
        (row < 3 + settings::ACTION_COUNT).then_some(row)
    }

    fn apply_find_hit(&mut self, hit: FindHit) {
        match hit {
            FindHit::Query => {
                self.find_focus = true;
                self.find_field = FindField::Query;
                self.render();
            }
            FindHit::Replace => {
                self.find_focus = true;
                self.find_field = FindField::Replace;
                self.render();
            }
            FindHit::Previous => self.find_previous(),
            FindHit::Next => self.find_next(),
            FindHit::Close => self.close_find(),
            FindHit::ToggleCase => {
                self.find_options.case_sensitive = !self.find_options.case_sensitive;
                self.refresh_find_matches();
                self.render();
            }
            FindHit::ToggleWord => {
                self.find_options.whole_word = !self.find_options.whole_word;
                self.refresh_find_matches();
                self.render();
            }
            FindHit::ToggleRegex => {
                self.find_options.regex = !self.find_options.regex;
                self.refresh_find_matches();
                self.render();
            }
            FindHit::ReplaceOne => self.replace_current(),
            FindHit::ReplaceAll => self.replace_all(),
        }
    }

    fn on_mouse_wheel(&mut self, delta: i16) {
        let steps = (delta as i32 / 120) * 3;
        if steps == 0 {
            return;
        }
        for _ in 0..steps.unsigned_abs() {
            if steps > 0 {
                self.document.move_up(false);
            } else {
                self.document.move_down(false);
            }
        }
        self.render();
    }

    fn editor_position_at(&self, x: i32, y: i32) -> Option<nib_core::Position> {
        if self.model.mode == Mode::Virtual {
            return None;
        }
        let logical_x = x as f32 / self.scale;
        let logical_y = y as f32 / self.scale;
        let editor_top = TITLE_HEIGHT + TABBAR_HEIGHT;
        let status_top = self.target_size.1 as f32 / self.scale - STATUS_HEIGHT;
        let code_x = ACTIVITY_WIDTH + self.sidebar_width + GUTTER_WIDTH + 8.0;
        if logical_y < editor_top || logical_y >= status_top || logical_x < code_x {
            return None;
        }
        let row = ((logical_y - editor_top) / self.line_height).floor() as usize;
        let line = (self.model.top_line + row).min(self.document.line_count().saturating_sub(1));
        let column = ((logical_x - code_x) / self.mono_advance).round() as usize;
        Some(nib_core::Position::new(line, column))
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
            let title = (TITLE_HEIGHT * self.scale).round() as i32;
            if y < rect.top + title && x < rect.right - (200.0 * self.scale) as i32 {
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
            "{{\"first_frame_unix_ms\":{first},\"pre_main_ms\":{:.3},\"startup_ms\":{startup_ms:.3},\"frames\":{},\"p50_ms\":{:.3},\"p95_ms\":{:.3},\"p99_ms\":{:.3},\"max_ms\":{:.3},\"render_p50_ms\":{:.3},\"render_p95_ms\":{:.3},\"input_render_p50_ms\":{:.3},\"input_render_p95_ms\":{:.3},\"flush_p50_ms\":{:.3},\"flush_p95_ms\":{:.3},\"blit_p50_ms\":{:.3},\"blit_p95_ms\":{:.3},\"inputs\":{},\"key_p50_ms\":{:.3},\"key_p95_ms\":{:.3},\"key_max_ms\":{:.3},\"private_mb\":{private_mb:.2},\"ws_mb\":{ws_mb:.2},\"memory\":[{memory}],\"extra\":\"{}\"}}\n",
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

fn message_box(
    hwnd: HWND,
    text: &str,
    title: &str,
    style: MESSAGEBOX_STYLE,
) -> windows::Win32::UI::WindowsAndMessaging::MESSAGEBOX_RESULT {
    let text: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let title: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        MessageBoxW(
            Some(hwnd),
            PCWSTR(text.as_ptr()),
            PCWSTR(title.as_ptr()),
            style,
        )
    }
}

fn show_message(hwnd: HWND, title: &str, text: &str) {
    let _ = message_box(
        hwnd,
        text,
        title,
        MESSAGEBOX_STYLE(MB_OK.0 | MB_ICONWARNING.0),
    );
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
    match (std::fs::canonicalize(left), std::fs::canonicalize(right)) {
        (Ok(left), Ok(right)) => left == right,
        _ => left
            .to_string_lossy()
            .eq_ignore_ascii_case(&right.to_string_lossy()),
    }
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

unsafe extern "system" fn wndproc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let pointer = unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) };
    if pointer == 0 {
        return unsafe { DefWindowProcW(hwnd, message, wparam, lparam) };
    }
    unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, pointer) };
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
        WM_SIZE => {
            app.target = None;
            app.render();
            LRESULT(0)
        }
        WM_DPICHANGED => {
            app.target = None;
            app.dc_surface = None;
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
            app.on_click(x, y);
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            if (wparam.0 as u32 & MK_LBUTTON.0) != 0 {
                let x = (lparam.0 & 0xFFFF) as i16 as i32;
                let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
                app.on_mouse_move(x, y);
            }
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let delta = ((wparam.0 >> 16) & 0xFFFF) as u16 as i16;
            app.on_mouse_wheel(delta);
            LRESULT(0)
        }
        WM_SETCURSOR => {
            if (lparam.0 as u32 & 0xFFFF) == HTCLIENT && app.sidebar_edge_screen() {
                if let Ok(cursor) = unsafe { LoadCursorW(None, IDC_SIZEWE) } {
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
            if message != WM_ACTIVATE || (wparam.0 & 0xFFFF) != 0 {
                if let Some(tsf) = &app.tsf {
                    let _ = tsf.focus();
                }
            } else if let Some(tsf) = &app.tsf {
                app.commit_ime_before_blur();
                let _ = tsf.blur();
                app.clear_composition();
            }
            unsafe {
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
            LRESULT(0)
        }
        WM_KILLFOCUS => {
            if let Some(tsf) = &app.tsf {
                app.commit_ime_before_blur();
                let _ = tsf.blur();
            }
            app.clear_composition();
            LRESULT(0)
        }
        NIB_IME_DIRTY => {
            app.render();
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
            unsafe {
                let _ = KillTimer(Some(hwnd), TIMER_SCROLL);
                let _ = KillTimer(Some(hwnd), TIMER_DEADLINE);
                let _ = KillTimer(Some(hwnd), TIMER_IME);
                let _ = KillTimer(Some(hwnd), TIMER_DISK);
                let _ = KillTimer(Some(hwnd), TIMER_SYNTAX);
                PostQuitMessage(0);
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
    }
}

fn register_window_class() -> Result<(HSTRING, HINSTANCE), Box<dyn Error>> {
    let instance: HINSTANCE = unsafe { GetModuleHandleW(None)?.into() };
    let class = HSTRING::from("NibEditorWindow");
    let cursor = unsafe { LoadCursorW(None, IDC_ARROW)? };
    let window_class = WNDCLASSW {
        style: CS_HREDRAW | CS_VREDRAW,
        lpfnWndProc: Some(wndproc),
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: instance,
        hIcon: Default::default(),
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
    let app = Box::new(App::new(
        params,
        hwnd,
        boot_started,
        pre_main_ms,
        phases,
        prefetched,
    )?);
    let pointer = Box::into_raw(app);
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

    let mut message = MSG::default();
    'main: loop {
        let app = unsafe { &mut *pointer };
        if app.auto_scroll {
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
            app.render();
            if app.params.render_dc {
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
            } else if let Some(tsf) = &app.tsf {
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
            if let Some(tsf) = &app.tsf {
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

    let app = unsafe { Box::from_raw(pointer) };
    app.write_summary();
    let com_initialized = app.com_initialized;
    unsafe {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
    }
    drop(app);
    if com_initialized {
        unsafe { CoUninitialize() };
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
        rgba.push((pixel & 0xFF) as u8);
        rgba.push(((pixel >> 8) & 0xFF) as u8);
        rgba.push(((pixel >> 16) & 0xFF) as u8);
        rgba.push(0xFF);
    }
    writer.write_image_data(&rgba)?;
    Ok(())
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
    let model = Model {
        mode: Mode::Shell,
        dark: params.dark,
        top_line: 0,
        active_line: Some(7),
        active_text: "    let mut app = App::new();".to_string(),
        composition: None,
        preedit: String::new(),
        find_open: true,
        document: None,
        tabs: Vec::new(),
        hover_tab: None,
        recent_files: Vec::new(),
        bracket_match: None,
        column_selection: None,
        font_size: 13.0,
        line_width: 100,
        sidebar_width: SIDEBAR_WIDTH,
        command_palette: None,
        settings_page: None,
    };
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
    use super::ime_commit_required;

    #[test]
    fn ime_commit_only_runs_with_active_composition() {
        assert!(!ime_commit_required(None));
        assert!(ime_commit_required(Some((0, 0))));
        assert!(ime_commit_required(Some((3, 5))));
    }
}
