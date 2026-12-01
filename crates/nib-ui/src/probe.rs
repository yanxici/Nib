use std::cell::{Cell, RefCell};
use std::fs;
use std::path::Path;
use std::rc::Rc;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use slint::{RenderingState, Window};

#[derive(Clone)]
pub struct FrameProbe {
    first_frame: Rc<Cell<Option<SystemTime>>>,
    last_frame: Rc<RefCell<Option<Instant>>>,
    frame_ms: Rc<RefCell<Vec<f64>>>,
    pending_input: Rc<Cell<Option<Instant>>>,
    key_ms: Rc<RefCell<Vec<f64>>>,
}

impl FrameProbe {
    pub fn new() -> Self {
        Self {
            first_frame: Rc::new(Cell::new(None)),
            last_frame: Rc::new(RefCell::new(None)),
            frame_ms: Rc::new(RefCell::new(Vec::new())),
            pending_input: Rc::new(Cell::new(None)),
            key_ms: Rc::new(RefCell::new(Vec::new())),
        }
    }

    pub fn attach(&self, window: &Window, startup: Instant) {
        let first = self.first_frame.clone();
        let last = self.last_frame.clone();
        let frames = self.frame_ms.clone();
        let pending_input = self.pending_input.clone();
        let keys = self.key_ms.clone();
        let trace = std::env::var_os("NIB_STARTUP_TRACE").is_some();
        let _ = window.set_rendering_notifier(move |state, _api| {
            if !matches!(state, RenderingState::AfterRendering) {
                return;
            }
            if first.get().is_none() {
                first.set(Some(SystemTime::now()));
                if trace {
                    eprintln!(
                        "startup trace: first frame at {} ms",
                        startup.elapsed().as_millis()
                    );
                }
            }
            let now = Instant::now();
            let mut last_slot = last.borrow_mut();
            if let Some(previous) = *last_slot {
                frames
                    .borrow_mut()
                    .push(now.duration_since(previous).as_secs_f64() * 1000.0);
            }
            *last_slot = Some(now);
            if let Some(started) = pending_input.take() {
                keys.borrow_mut()
                    .push(now.duration_since(started).as_secs_f64() * 1000.0);
            }
        });
    }

    pub fn mark_input(&self) {
        self.pending_input.set(Some(Instant::now()));
    }

    pub fn first_frame_unix_ms(&self) -> Option<u128> {
        self.first_frame
            .get()
            .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
            .map(|duration| duration.as_millis())
    }

    pub fn frame_ms(&self) -> Vec<f64> {
        self.frame_ms.borrow().clone()
    }

    pub fn key_ms(&self) -> Vec<f64> {
        self.key_ms.borrow().clone()
    }

    pub fn write_summary(&self, path: &Path, extra: &str) {
        let mut frames = self.frame_ms();
        frames.sort_by(|a, b| a.total_cmp(b));
        let mut keys = self.key_ms();
        keys.sort_by(|a, b| a.total_cmp(b));
        let p = |q: f64| -> f64 {
            if frames.is_empty() {
                return 0.0;
            }
            let index = ((frames.len() - 1) as f64 * q).round() as usize;
            frames[index]
        };
        let key_p = |q: f64| -> f64 {
            if keys.is_empty() {
                return 0.0;
            }
            let index = ((keys.len() - 1) as f64 * q).round() as usize;
            keys[index]
        };
        let first = self
            .first_frame_unix_ms()
            .map(|v| v.to_string())
            .unwrap_or_else(|| "null".to_string());
        let json = format!(
            "{{\"first_frame_unix_ms\":{first},\"frames\":{},\"p50_ms\":{:.3},\"p95_ms\":{:.3},\"p99_ms\":{:.3},\"max_ms\":{:.3},\"inputs\":{},\"key_p50_ms\":{:.3},\"key_p95_ms\":{:.3},\"key_max_ms\":{:.3},\"extra\":\"{}\"}}\n",
            frames.len(),
            p(0.50),
            p(0.95),
            p(0.99),
            frames.last().copied().unwrap_or(0.0),
            keys.len(),
            key_p(0.50),
            key_p(0.95),
            keys.last().copied().unwrap_or(0.0),
            extra.replace('"', "'")
        );
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let _ = fs::write(path, json);
    }
}

pub fn trace_startup(startup: Instant, stage: &str) {
    if std::env::var_os("NIB_STARTUP_TRACE").is_some() {
        let epoch = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|time| time.as_millis())
            .unwrap_or_default();
        eprintln!(
            "startup trace: {stage} at {} ms, unix {epoch} ms",
            startup.elapsed().as_millis(),
        );
    }
}

impl Default for FrameProbe {
    fn default() -> Self {
        Self::new()
    }
}

pub fn save_snapshot(window: &Window, path: &Path) -> Result<(), String> {
    let snapshot = window
        .take_snapshot()
        .map_err(|error| format!("take_snapshot: {error}"))?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let file = fs::File::create(path).map_err(|error| error.to_string())?;
    let mut encoder = png::Encoder::new(file, snapshot.width(), snapshot.height());
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().map_err(|error| error.to_string())?;
    writer
        .write_image_data(snapshot.as_bytes())
        .map_err(|error| error.to_string())
}
