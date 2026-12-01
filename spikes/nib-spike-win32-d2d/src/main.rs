#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod baseline;
mod render;
mod tokens;
mod tsf;

use std::cell::RefCell;
use std::error::Error;
use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use render::{Mode, Model, Renderer};
use tsf::{TextState, Tsf, NIB_IME_DIRTY};
use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Foundation::{FILETIME, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::{
    ID2D1DCRenderTarget, ID2D1Factory, ID2D1HwndRenderTarget,
};
use windows::Win32::Graphics::Dwm::{
    DwmFlush, DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE,
    DWMWCP_ROUND,
};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, ClientToScreen, CreateCompatibleDC, CreateDIBSection, DeleteDC,
    DeleteObject, EndPaint, GetDC, InvalidateRect, ReleaseDC, SelectObject, UpdateWindow,
    BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HBITMAP, HDC, HGDIOBJ, PAINTSTRUCT,
    SRCCOPY,
};
use windows::Win32::Media::{timeBeginPeriod, timeEndPeriod};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX};
use windows::Win32::System::SystemInformation::GetSystemTimeAsFileTime;
use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
use windows::Win32::UI::HiDpi::{
    GetDpiForSystem, GetDpiForWindow, SetProcessDpiAwarenessContext,
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    ActivateKeyboardLayout, LoadKeyboardLayoutW, SetFocus, KLF_ACTIVATE, KLF_SETFORPROCESS,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClientRect, GetMessageW,
    GetSystemMetrics, GetWindowRect, KillTimer, LoadCursorW, PeekMessageW, PostQuitMessage,
    RegisterClassW, SetForegroundWindow, SetTimer, SetWindowLongPtrW, ShowWindow, TranslateMessage,
    CS_HREDRAW, CS_VREDRAW, GWLP_USERDATA, HTBOTTOM, HTBOTTOMLEFT, HTBOTTOMRIGHT, HTCAPTION,
    HTCLIENT, HTLEFT, HTRIGHT, HTTOP, HTTOPLEFT, HTTOPRIGHT, IDC_ARROW, MSG, PM_REMOVE,
    SM_CXSCREEN, SM_CYSCREEN, SW_MAXIMIZE, SW_MINIMIZE, SW_SHOWNOACTIVATE, WM_ACTIVATE, WM_CHAR,
    WM_CLOSE, WM_DESTROY, WM_DPICHANGED, WM_ERASEBKGND, WM_KEYDOWN, WM_KEYUP, WM_KILLFOCUS,
    WM_LBUTTONUP, WM_NCHITTEST, WM_PAINT, WM_QUIT, WM_SETFOCUS, WM_SIZE, WM_SYSKEYDOWN,
    WM_SYSKEYUP, WM_TIMER, WNDCLASSW, WS_MAXIMIZEBOX, WS_MINIMIZEBOX, WS_POPUP, WS_SYSMENU,
    WS_THICKFRAME,
};

const VIRTUAL_TOTAL: usize = 1_000_000;
const VIRTUAL_ROWS: usize = 64;
const TITLE_HEIGHT: f32 = 36.0;
const ACTIVITY_WIDTH: f32 = 44.0;
const SIDEBAR_WIDTH: f32 = 248.0;
const GUTTER_WIDTH: f32 = 48.0;
const TABBAR_HEIGHT: f32 = 36.0;
const STATUS_HEIGHT: f32 = 28.0;
const LINE_HEIGHT: f32 = 22.0;
const MONO_ADVANCE: f32 = 7.8;
const TIMER_SCROLL: usize = 1;
const TIMER_DEADLINE: usize = 2;
const TIMER_IME: usize = 3;
const TIMER_SNAPSHOT: usize = 4;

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
    out: PathBuf,
    seconds: Option<f32>,
    auto_scroll: bool,
    english: bool,
    render_software: bool,
    render_dc: bool,
}

impl Params {
    fn parse() -> Self {
        let mut params = Self {
            probe: Probe::Shell,
            dark: false,
            out: PathBuf::from("docs/spikes/win32-d2d/nib-light.png"),
            seconds: None,
            auto_scroll: false,
            english: false,
            render_software: true,
            render_dc: true,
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
    flush_ms: Vec<f64>,
    blit_ms: Vec<f64>,
    pending_key: Option<Instant>,
    key_ms: Vec<f64>,
    line_fetches: usize,
    auto_scroll: bool,
    scale: f32,
}

impl App {
    fn new(
        params: Params,
        hwnd: HWND,
        boot_started: Instant,
        pre_main_ms: f64,
        mut phases: Vec<(&'static str, f64)>,
    ) -> Result<Self, Box<dyn Error>> {
        let mut mark = |name: &'static str| {
            phases.push((name, boot_started.elapsed().as_secs_f64() * 1000.0));
        };
        mark("app_new");
        let factory = render::factory().map_err(std::io::Error::other)?;
        mark("factory_ready");
        let renderer = Renderer::new().map_err(std::io::Error::other)?;
        mark("d2d_dwrite_ready");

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
                Some(if params.probe == Probe::Ime { 3 } else { 0 })
            },
            active_text: initial_text.to_string(),
            composition: None,
            preedit: String::new(),
            find_open: params.probe == Probe::Shell,
        };

        let state = if params.probe == Probe::Ime {
            Some(TextState::new(hwnd, initial_text))
        } else {
            None
        };
        let tsf = None;
        let tsf_error = None;
        if let Some(state) = &state {
            model.active_text = state.borrow().display();
        }
        mark("tsf_deferred");

        let snapshot_path = std::env::var_os("NIB_SPIKE_SNAPSHOT")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("docs/spikes/win32-d2d/win32-ime-preedit.png"));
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
            flush_ms: Vec::new(),
            blit_ms: Vec::new(),
            pending_key: None,
            key_ms: Vec::new(),
            line_fetches: 0,
            auto_scroll,
            scale,
        })
    }

    fn mark_input(&mut self) {
        self.pending_key = Some(Instant::now());
    }

    fn mark_phase(&mut self, name: &'static str) {
        self.phases
            .push((name, self.boot_started.elapsed().as_secs_f64() * 1000.0));
    }

    fn start_tsf(&mut self) {
        if self.params.probe != Probe::Ime || self.tsf.is_some() {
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

    fn cancel_input(&mut self) {
        self.pending_key = None;
    }

    fn sync_model(&mut self) {
        if self.params.probe == Probe::Ime {
            if let Some(state) = &self.state {
                let state = state.borrow();
                self.model.active_text = state.display();
                self.model.composition = state
                    .composition
                    .map(|(start, end)| (start.max(0) as usize, end.max(0) as usize));
            }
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
            .model
            .active_line
            .map(|line| line.saturating_sub(self.model.top_line))
            .unwrap_or(0);
        let logical_x = ACTIVITY_WIDTH + SIDEBAR_WIDTH + GUTTER_WIDTH + 8.0;
        let logical_y = TITLE_HEIGHT + TABBAR_HEIGHT + row as f32 * LINE_HEIGHT;
        let mut origin = POINT {
            x: (logical_x * scale).round() as i32,
            y: (logical_y * scale).round() as i32,
        };
        unsafe {
            let _ = ClientToScreen(self.hwnd, &mut origin);
        }
        let mut editor_left = POINT {
            x: ((ACTIVITY_WIDTH + SIDEBAR_WIDTH) * scale).round() as i32,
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
        state.line_height = (LINE_HEIGHT * scale).round() as i32;
        state.advance = MONO_ADVANCE * scale;
        state.screen_ext = RECT {
            left: editor_left.x,
            top: editor_left.y,
            right: editor_right.x,
            bottom: editor_right.y,
        };
    }

    fn render(&mut self) {
        let started = Instant::now();
        self.render_inner();
        let elapsed = started.elapsed().as_secs_f64() * 1000.0;
        if elapsed < 1000.0 {
            self.render_ms.push(elapsed);
        }
    }

    fn render_inner(&mut self) {
        if self.params.probe == Probe::Virtual {
            self.line_fetches += VIRTUAL_ROWS;
        }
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
        if self.params.render_dc {
            let Some(surface) = &self.dc_surface else {
                return;
            };
            surface.begin();
            self.renderer.draw(
                &surface.target,
                width as f32 / self.scale,
                height as f32 / self.scale,
                &self.model,
            );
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
            self.renderer.draw(
                &target,
                width as f32 / self.scale,
                height as f32 / self.scale,
                &self.model,
            );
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

    fn insert_text(&mut self, text: &str) {
        if let Some(state) = &self.state {
            tsf::log(state, "app_insert_text", &format!("{text:?}"));
        }
        if let Some(state) = &self.state {
            let mut state = state.borrow_mut();
            let len = state.text.len();
            let start = state.selection.0.clamp(0, len as i32);
            let end = state.selection.1.clamp(start, len as i32);
            let incoming: Vec<u16> = text.encode_utf16().collect();
            state
                .text
                .splice(start as usize..end as usize, incoming.iter().copied());
            let caret = start as usize + incoming.len();
            state.selection = (caret as i32, caret as i32);
            state.revision += 1;
        } else if self.model.active_line.is_some() {
            self.model.active_text.push_str(text);
        }
        self.render();
    }

    fn backspace(&mut self) {
        let mut change = None;
        if let Some(state) = &self.state {
            let mut state = state.borrow_mut();
            let (start, end) = state.selection;
            if start != end {
                let start = start.clamp(0, state.text.len() as i32) as usize;
                let end = end.clamp(start as i32, state.text.len() as i32) as usize;
                state.text.drain(start..end);
                state.selection = (start as i32, start as i32);
                change = Some((start as i32, end as i32, start as i32));
            } else if start > 0 {
                let index = (start as usize).min(state.text.len());
                if index > 0 {
                    state.text.remove(index - 1);
                    state.selection = (index as i32 - 1, index as i32 - 1);
                    change = Some((index as i32 - 1, index as i32, index as i32 - 1));
                }
            }
            if change.is_some() {
                state.revision += 1;
            }
        } else if self.model.active_line.is_some() {
            self.model.active_text.pop();
        }
        if let (Some(state), Some((start, old_end, new_end))) = (&self.state, change) {
            tsf::log(
                state,
                "app_backspace",
                &format!("range={start}..{old_end} new_end={new_end}"),
            );
            if let Some(tsf) = &self.tsf {
                tsf.notify_text_change(start, old_end, new_end);
            }
        }
        self.render();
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
        self.insert_text(&character.to_string());
    }

    fn on_key(&mut self, key: u32) {
        match key {
            0x1B => unsafe {
                let _ = DestroyWindow(self.hwnd);
            },
            0x7B => self.save_snapshot(),
            0x08 => self.backspace(),
            _ => {}
        }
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
        }
    }

    fn on_title_click(&mut self, x: i32, y: i32) {
        let width = self.target_size.0 as i32;
        if y > (TITLE_HEIGHT * self.scale) as i32 {
            if self.model.mode != Mode::Virtual && self.params.probe != Probe::Ime {
                let row =
                    ((y as f32 / self.scale - TITLE_HEIGHT - TABBAR_HEIGHT) / LINE_HEIGHT) as i32;
                if row >= 0 {
                    let line = self.model.top_line as i32 + row;
                    self.model.active_line = Some(line as usize);
                    self.model.active_text = render::line_text_for(self.model.mode, line as usize);
                }
            }
            return;
        }
        if x >= width - 48 {
            unsafe {
                let _ = DestroyWindow(self.hwnd);
            }
        } else if x >= width - 84 {
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_MINIMIZE);
            }
        } else if x >= width - 120 {
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_MAXIMIZE);
            }
        }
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
        let (set_text_calls, composition_starts, composition_updates, tsf_calls) =
            if let Some(state) = &self.state {
                let state = state.borrow();
                (
                    state.set_text_calls,
                    state.composition_starts,
                    state.composition_updates,
                    state.calls,
                )
            } else {
                (0, 0, 0, 0)
            };
        let total = if self.model.mode == Mode::Virtual {
            VIRTUAL_TOTAL
        } else {
            10
        };
        let extra = format!(
            "mode={mode};total={total};rows={VIRTUAL_ROWS};line_fetches={};scale={:.2};renderer=Direct2D-{};tsf={};set_text_calls={set_text_calls};composition_starts={composition_starts};composition_updates={composition_updates};tsf_calls={tsf_calls};tsf_error={}",
            self.line_fetches,
            self.scale,
            if self.params.render_dc { "dc" } else if self.params.render_software { "software" } else { "hardware" },
            if self.tsf.is_some() { "ready" } else { "off" },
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
            "{{\"first_frame_unix_ms\":{first},\"pre_main_ms\":{:.3},\"startup_ms\":{startup_ms:.3},\"frames\":{},\"p50_ms\":{:.3},\"p95_ms\":{:.3},\"p99_ms\":{:.3},\"max_ms\":{:.3},\"render_p50_ms\":{:.3},\"render_p95_ms\":{:.3},\"flush_p50_ms\":{:.3},\"flush_p95_ms\":{:.3},\"blit_p50_ms\":{:.3},\"blit_p95_ms\":{:.3},\"inputs\":{},\"key_p50_ms\":{:.3},\"key_p95_ms\":{:.3},\"key_max_ms\":{:.3},\"private_mb\":{private_mb:.2},\"ws_mb\":{ws_mb:.2},\"memory\":[{memory}],\"extra\":\"{}\"}}\n",
            self.pre_main_ms,
            frames.len(),
            percentile(&frames, 0.50),
            percentile(&frames, 0.95),
            percentile(&frames, 0.99),
            frames.last().copied().unwrap_or(0.0),
            percentile(&renders, 0.50),
            percentile(&renders, 0.95),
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
        WM_LBUTTONUP => {
            let x = (lparam.0 & 0xFFFF) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            unsafe {
                let _ = SetFocus(Some(hwnd));
            }
            app.on_title_click(x, y);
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
                let _ = tsf.blur();
            }
            app.clear_composition();
            LRESULT(0)
        }
        NIB_IME_DIRTY => {
            app.render();
            LRESULT(0)
        }
        WM_CLOSE => {
            let _ = unsafe { DestroyWindow(hwnd) };
            LRESULT(0)
        }
        WM_DESTROY => {
            unsafe {
                let _ = KillTimer(Some(hwnd), TIMER_SCROLL);
                let _ = KillTimer(Some(hwnd), TIMER_DEADLINE);
                let _ = KillTimer(Some(hwnd), TIMER_IME);
                PostQuitMessage(0);
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
    }
}

fn register_window_class() -> Result<(HSTRING, HINSTANCE), Box<dyn Error>> {
    let instance: HINSTANCE = unsafe { GetModuleHandleW(None)?.into() };
    let class = HSTRING::from("NibWin32D2DSpike");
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
    let class = HSTRING::from("NibWin32D2DSpike");
    let title = HSTRING::from("Nib Spike — Win32 + Direct2D + TSF");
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
    params: Params,
    boot_started: Instant,
    pre_main_ms: f64,
    mut phases: Vec<(&'static str, f64)>,
) -> Result<(), Box<dyn Error>> {
    unsafe { timeBeginPeriod(1) };
    phases.push((
        "run_app_entry",
        boot_started.elapsed().as_secs_f64() * 1000.0,
    ));
    if params.english {
        unsafe {
            if let Ok(layout) = LoadKeyboardLayoutW(windows::core::w!("00000409"), KLF_ACTIVATE) {
                let _ = ActivateKeyboardLayout(layout, KLF_SETFORPROCESS);
            }
        }
    }
    let (_class, instance) = register_window_class()?;
    phases.push(("class_ready", boot_started.elapsed().as_secs_f64() * 1000.0));
    let hwnd = create_window(instance)?;
    phases.push((
        "window_created",
        boot_started.elapsed().as_secs_f64() * 1000.0,
    ));
    configure_window(hwnd, params.dark);
    phases.push((
        "window_configured",
        boot_started.elapsed().as_secs_f64() * 1000.0,
    ));
    let app = Box::new(App::new(params, hwnd, boot_started, pre_main_ms, phases)?);
    let pointer = Box::into_raw(app);
    unsafe {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, pointer as isize);
        (*pointer).mark_phase("before_show");
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
    }
    unsafe { (*pointer).mark_phase("after_show") };
    let _ = unsafe { InvalidateRect(Some(hwnd), None, true) };
    unsafe { (*pointer).mark_phase("after_invalidate") };
    let _ = unsafe { UpdateWindow(hwnd) };
    unsafe { (*pointer).mark_phase("after_update") };
    let _ = unsafe { SetForegroundWindow(hwnd) };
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
            if let Some(tsf) = &app.tsf {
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
        _ => run_app(params, boot_started, pre_main_ms, phases),
    };
    if let Err(error) = result {
        eprintln!("Nib spike failed: {error}");
        std::process::exit(1);
    }
}
