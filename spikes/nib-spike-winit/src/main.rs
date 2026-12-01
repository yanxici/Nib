#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod canvas;
mod render;
mod text;
mod tokens;

use std::error::Error;
use std::fs::File;
use std::io::Write;
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalPosition, PhysicalSize};
use winit::event::{ElementState, Ime, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, OwnedDisplayHandle};
use winit::keyboard::{Key, NamedKey};
use winit::window::{Window, WindowId};

use crate::render::{Mode, Model, Renderer};

const VIRTUAL_TOTAL: usize = 1_000_000;
const VIRTUAL_ROWS: usize = 64;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Probe {
    Shell,
    Virtual,
    Ime,
    Capture,
}

struct Params {
    probe: Probe,
    dark: bool,
    out: PathBuf,
    seconds: Option<f32>,
    auto_scroll: bool,
}

impl Params {
    fn parse() -> Self {
        let mut params = Self {
            probe: Probe::Shell,
            dark: false,
            out: PathBuf::from("docs/spikes/winit-softbuffer/nib-light.png"),
            seconds: None,
            auto_scroll: false,
        };
        for arg in std::env::args().skip(1) {
            if let Some(value) = arg.strip_prefix("--probe=") {
                params.probe = match value {
                    "virtual" => Probe::Virtual,
                    "ime" => Probe::Ime,
                    "capture" => Probe::Capture,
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
            }
        }
        params
    }
}

type DisplayHandle = OwnedDisplayHandle;
type SoftContext = softbuffer::Context<DisplayHandle>;
type SoftSurface = softbuffer::Surface<DisplayHandle, Rc<Window>>;

struct WindowState {
    window: Rc<Window>,
    _context: SoftContext,
    surface: SoftSurface,
    renderer: Renderer,
    model: Model,
    boot_started: Instant,
    phases: Vec<(&'static str, f64)>,
    cursor: PhysicalPosition<f64>,
    first_frame_unix_ms: Option<u128>,
    last_frame: Option<Instant>,
    frame_ms: Vec<f64>,
    pending_key: Option<Instant>,
    key_ms: Vec<f64>,
    line_fetches: usize,
    deadline: Option<Instant>,
    auto_scroll: bool,
    snapshot_path: PathBuf,
}

impl WindowState {
    fn new(
        event_loop: &ActiveEventLoop,
        params: &Params,
        started: Instant,
        boot_started: Instant,
    ) -> Result<Self, Box<dyn Error>> {
        let mut phases = Vec::new();
        let mut mark = |label: &'static str| {
            phases.push((label, boot_started.elapsed().as_secs_f64() * 1000.0));
        };
        let attrs = Window::default_attributes()
            .with_title("Nib Spike — winit + softbuffer")
            .with_inner_size(LogicalSize::new(1280.0, 720.0))
            .with_min_inner_size(LogicalSize::new(900.0, 560.0))
            .with_decorations(false);
        let window = Rc::new(event_loop.create_window(attrs)?);
        mark("window_created");
        window.set_ime_allowed(true);

        let context = softbuffer::Context::new(event_loop.owned_display_handle())?;
        mark("softbuffer_context");
        let surface = softbuffer::Surface::new(&context, window.clone())?;
        mark("softbuffer_surface");
        let renderer = Renderer::new().map_err(std::io::Error::other)?;
        mark("fonts_ready");
        let scale = window.scale_factor() as f32;
        let model = initial_model(params, scale);
        let snapshot_path = std::env::var_os("NIB_SPIKE_SNAPSHOT")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("docs/spikes/winit-softbuffer/winit-ime-preedit.png"));

        Ok(Self {
            window,
            _context: context,
            surface,
            renderer,
            model,
            boot_started,
            phases,
            cursor: PhysicalPosition::new(0.0, 0.0),
            first_frame_unix_ms: None,
            last_frame: None,
            frame_ms: Vec::new(),
            pending_key: None,
            key_ms: Vec::new(),
            line_fetches: 0,
            deadline: params
                .seconds
                .map(|seconds| started + Duration::from_secs_f32(seconds)),
            auto_scroll: params.auto_scroll || params.probe == Probe::Virtual,
            snapshot_path,
        })
    }

    fn mark_input(&mut self) {
        self.pending_key = Some(Instant::now());
    }

    fn render(&mut self) {
        let size = self.window.inner_size();
        let Some(width) = NonZeroU32::new(size.width) else {
            return;
        };
        let Some(height) = NonZeroU32::new(size.height) else {
            return;
        };
        self.model.scale = self.window.scale_factor() as f32;
        if let Err(error) = self.surface.resize(width, height) {
            eprintln!("surface resize: {error}");
            return;
        }
        let Ok(mut buffer) = self.surface.buffer_mut() else {
            return;
        };
        if self.first_frame_unix_ms.is_none() {
            self.phases.push((
                "buffer_acquired",
                self.boot_started.elapsed().as_secs_f64() * 1000.0,
            ));
        }
        self.renderer
            .render(&mut buffer, size.width, size.height, &self.model);
        if self.first_frame_unix_ms.is_none() {
            self.phases.push((
                "rasterized",
                self.boot_started.elapsed().as_secs_f64() * 1000.0,
            ));
        }
        if buffer.present().is_err() {
            return;
        }
        if self.first_frame_unix_ms.is_none() {
            self.phases.push((
                "presented",
                self.boot_started.elapsed().as_secs_f64() * 1000.0,
            ));
        }

        let now = Instant::now();
        if self.first_frame_unix_ms.is_none() {
            self.first_frame_unix_ms = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .ok()
                .map(|duration| duration.as_millis());
        }
        if let Some(previous) = self.last_frame {
            self.frame_ms
                .push(now.duration_since(previous).as_secs_f64() * 1000.0);
        }
        self.last_frame = Some(now);
        if let Some(started) = self.pending_key.take() {
            self.key_ms
                .push(now.duration_since(started).as_secs_f64() * 1000.0);
        }

        if self.model.mode == Mode::Virtual {
            self.line_fetches += VIRTUAL_ROWS;
            self.model.top_line = (self.model.top_line + 1).min(VIRTUAL_TOTAL - VIRTUAL_ROWS);
        }

        if let Some((x, y, width, height)) =
            self.renderer
                .caret_rect(&self.model, size.width, size.height)
        {
            self.window.set_ime_cursor_area(
                PhysicalPosition::new(x, y),
                PhysicalSize::new(width, height),
            );
        }
    }

    fn save_snapshot(&mut self) {
        let size = self.window.inner_size();
        if size.width == 0 || size.height == 0 {
            return;
        }
        let mut pixels = vec![0u32; size.width as usize * size.height as usize];
        self.renderer
            .render(&mut pixels, size.width, size.height, &self.model);
        if let Err(error) = save_png(&self.snapshot_path, size.width, size.height, &pixels) {
            eprintln!("snapshot failed: {error}");
        }
    }

    fn write_summary(&self) {
        let Ok(path) = std::env::var("NIB_PROBE_SUMMARY") else {
            return;
        };
        let mut frames = self.frame_ms.clone();
        frames.sort_by(|a, b| a.total_cmp(b));
        let mut keys = self.key_ms.clone();
        keys.sort_by(|a, b| a.total_cmp(b));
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
        let extra = format!(
            "mode={mode};total={};rows={VIRTUAL_ROWS};line_fetches={};scale={:.2}",
            if self.model.mode == Mode::Virtual {
                VIRTUAL_TOTAL
            } else {
                10
            },
            self.line_fetches,
            self.window.scale_factor()
        );
        let json = format!(
            "{{\"first_frame_unix_ms\":{first},\"frames\":{},\"p50_ms\":{:.3},\"p95_ms\":{:.3},\"p99_ms\":{:.3},\"max_ms\":{:.3},\"inputs\":{},\"key_p50_ms\":{:.3},\"key_p95_ms\":{:.3},\"key_max_ms\":{:.3},\"extra\":\"{}\"}}\n",
            frames.len(),
            percentile(&frames, 0.50),
            percentile(&frames, 0.95),
            percentile(&frames, 0.99),
            frames.last().copied().unwrap_or(0.0),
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
            let phases = self
                .phases
                .iter()
                .map(|(label, ms)| format!("{{\"name\":\"{label}\",\"ms\":{ms:.3}}}"))
                .collect::<Vec<_>>()
                .join(",");
            let _ = std::fs::write(path, format!("[{phases}]\n"));
        }
    }

    fn handle_ime(&mut self, event: Ime) {
        if let Ok(path) = std::env::var("NIB_IME_LOG") {
            let description = match &event {
                Ime::Preedit(text, cursor) => format!("Preedit text={text:?} cursor={cursor:?}"),
                Ime::Commit(text) => format!("Commit text={text:?}"),
                Ime::Enabled => "Enabled".to_string(),
                Ime::Disabled => "Disabled".to_string(),
            };
            if let Ok(mut log) = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)
            {
                let _ = writeln!(
                    log,
                    "{:.3} {description}",
                    self.boot_started.elapsed().as_secs_f64() * 1000.0
                );
            }
        }
        match event {
            Ime::Preedit(text, _) => {
                self.model.preedit = text.to_string();
                self.mark_input();
                self.render();
            }
            Ime::Commit(text) => {
                if let Some(_line) = self.model.active_line {
                    self.model.active_text.push_str(&text);
                }
                self.model.preedit.clear();
                self.mark_input();
                self.render();
            }
            Ime::Enabled | Ime::Disabled => {}
        }
    }

    fn handle_keyboard(&mut self, event: winit::event::KeyEvent, event_loop: &ActiveEventLoop) {
        if event.state != ElementState::Pressed {
            return;
        }
        self.mark_input();
        match event.logical_key.as_ref() {
            Key::Named(NamedKey::Escape) => {
                event_loop.exit();
                return;
            }
            Key::Named(NamedKey::F12) => {
                self.save_snapshot();
                return;
            }
            Key::Named(NamedKey::Backspace) => {
                if self.model.preedit.is_empty() {
                    self.model.active_text.pop();
                }
            }
            _ => {
                if self.model.preedit.is_empty() {
                    if let Some(text) = event.text.as_ref() {
                        if !text.chars().any(|ch| ch.is_control()) {
                            self.model.active_text.push_str(text);
                        }
                    }
                }
            }
        }
        self.render();
    }

    fn handle_click(&mut self) {
        let size = self.window.inner_size();
        let scale = self.window.scale_factor();
        let title_h = (36.0 * scale).round();
        if self.cursor.y < title_h {
            let _ = self.window.drag_window();
            return;
        }
        if self.model.mode == Mode::Virtual {
            return;
        }
        let editor_top = (72.0 * scale).round();
        let line_h = (22.0 * scale).round().max(1.0);
        if self.cursor.y >= editor_top && self.cursor.y < size.height as f64 {
            let row = ((self.cursor.y - editor_top) / line_h) as usize;
            let line = self.model.top_line + row;
            self.model.active_line = Some(line);
            self.model.active_text = line_text(self.model.mode, line);
            self.model.preedit.clear();
            self.mark_input();
            self.render();
        }
    }
}

struct App {
    params: Params,
    started: Instant,
    boot_started: Instant,
    state: Option<WindowState>,
}

impl App {
    fn new(params: Params, boot_started: Instant) -> Self {
        Self {
            params,
            started: Instant::now(),
            boot_started,
            state: None,
        }
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.state.is_some() {
            return;
        }
        match WindowState::new(event_loop, &self.params, self.started, self.boot_started) {
            Ok(state) => {
                state.window.request_redraw();
                self.state = Some(state);
            }
            Err(error) => {
                eprintln!("create window: {error}");
                event_loop.exit();
            }
        }
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        _window_id: WindowId,
        event: WindowEvent,
    ) {
        let Some(state) = self.state.as_mut() else {
            return;
        };
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } => {
                state.window.request_redraw();
            }
            WindowEvent::RedrawRequested => state.render(),
            WindowEvent::Focused(true) => {
                state.window.set_ime_allowed(true);
                state.window.request_redraw();
            }
            WindowEvent::CursorMoved { position, .. } => state.cursor = position,
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } => state.handle_click(),
            WindowEvent::MouseWheel { delta, .. } => {
                let lines = match delta {
                    MouseScrollDelta::LineDelta(_, y) => y.round() as i32,
                    MouseScrollDelta::PixelDelta(position) => {
                        (position.y / (22.0 * state.window.scale_factor())).round() as i32
                    }
                };
                scroll_by(&mut state.model, -lines * 3);
                state.window.request_redraw();
            }
            WindowEvent::KeyboardInput { event, .. } => state.handle_keyboard(event, event_loop),
            WindowEvent::Ime(event) => state.handle_ime(event),
            _ => {}
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        let Some(state) = self.state.as_ref() else {
            return;
        };
        let now = Instant::now();
        let mut next_wake = state.deadline;
        if let Some(deadline) = state.deadline {
            if now >= deadline {
                event_loop.exit();
                return;
            }
        }
        if state.auto_scroll {
            let next_frame = now + Duration::from_millis(16);
            next_wake = Some(next_wake.map_or(next_frame, |deadline| deadline.min(next_frame)));
            state.window.request_redraw();
        }
        if let Some(next_wake) = next_wake {
            event_loop.set_control_flow(ControlFlow::WaitUntil(next_wake));
        } else {
            event_loop.set_control_flow(ControlFlow::Wait);
        }
    }

    fn exiting(&mut self, _event_loop: &ActiveEventLoop) {
        if let Some(state) = self.state.as_ref() {
            state.write_summary();
        }
    }
}

fn initial_model(params: &Params, scale: f32) -> Model {
    match params.probe {
        Probe::Virtual => Model {
            mode: Mode::Virtual,
            dark: params.dark,
            scale,
            top_line: 0,
            active_line: None,
            active_text: String::new(),
            preedit: String::new(),
            find_open: false,
        },
        Probe::Ime => Model {
            mode: Mode::Ime,
            dark: params.dark,
            scale,
            top_line: 0,
            active_line: Some(3),
            active_text: "Nib winit IME 探针：".to_string(),
            preedit: String::new(),
            find_open: false,
        },
        _ => Model {
            mode: Mode::Shell,
            dark: params.dark,
            scale,
            top_line: 0,
            active_line: Some(0),
            active_text: "type here:".to_string(),
            preedit: String::new(),
            find_open: false,
        },
    }
}

fn line_text(mode: Mode, index: usize) -> String {
    match mode {
        Mode::Shell => {
            const LINES: &[&str] = &[
                "type here:",
                "",
                "Nib winit + softbuffer key-latency probe.",
                "F12 saves the current frame; Esc closes the window.",
            ];
            LINES.get(index).copied().unwrap_or("").to_string()
        }
        Mode::Ime => {
            const LINES: &[&str] = &[
                "Nib M0.1 — winit + softbuffer IME spike",
                "",
                "请用微软拼音在这一行输入；预编辑应直接出现在行内。",
                "",
                "F12 保存当前画面；Esc 关闭窗口。",
            ];
            LINES.get(index).copied().unwrap_or("").to_string()
        }
        Mode::Virtual => String::new(),
    }
}

fn scroll_by(model: &mut Model, delta: i32) {
    let total = if model.mode == Mode::Virtual {
        VIRTUAL_TOTAL
    } else {
        10
    };
    let max_top = total.saturating_sub(VIRTUAL_ROWS) as i64;
    let next = model.top_line as i64 + delta as i64;
    model.top_line = next.clamp(0, max_top) as usize;
}

fn run_capture(params: &Params) -> Result<(), Box<dyn Error>> {
    let scale = std::env::var("NIB_SPIKE_SCALE")
        .ok()
        .and_then(|value| value.parse::<f32>().ok())
        .unwrap_or(1.0);
    let width = (1280.0 * scale).round() as u32;
    let height = (720.0 * scale).round() as u32;
    let mut pixels = vec![0u32; width as usize * height as usize];
    let mut renderer = Renderer::new().map_err(std::io::Error::other)?;
    let model = Model {
        mode: Mode::Shell,
        dark: params.dark,
        scale,
        top_line: 0,
        active_line: Some(13),
        active_text: "pub fn window(source: Box<dyn LineSource>) -> Self {".to_string(),
        preedit: String::new(),
        find_open: true,
    };
    renderer.render(&mut pixels, width, height, &model);
    save_png(&params.out, width, height, &pixels)?;
    Ok(())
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

fn main() {
    let boot_started = Instant::now();
    let params = Params::parse();
    if params.probe == Probe::Capture {
        if let Err(error) = run_capture(&params) {
            eprintln!("capture failed: {error}");
            std::process::exit(1);
        }
        return;
    }

    let event_loop = match EventLoop::new() {
        Ok(event_loop) => event_loop,
        Err(error) => {
            eprintln!("event loop: {error}");
            std::process::exit(1);
        }
    };
    event_loop.set_control_flow(ControlFlow::Wait);
    let mut app = App::new(params, boot_started);
    if let Err(error) = event_loop.run_app(&mut app) {
        eprintln!("run: {error}");
        std::process::exit(1);
    }
}
