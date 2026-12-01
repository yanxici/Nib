use std::rc::Rc;

use slint::{Model, ModelRc, SharedString, VecModel};

/// Supplies one line of text on demand.
///
/// The viewport asks for at most one screenful of rows, so a million-line
/// document never becomes a million-string model.
pub trait LineSource {
    fn line(&self, index: usize) -> String;
}

pub struct VecSource {
    lines: Vec<String>,
}

impl VecSource {
    pub fn new(lines: Vec<String>) -> Self {
        Self { lines }
    }
}

impl LineSource for VecSource {
    fn line(&self, index: usize) -> String {
        self.lines.get(index).cloned().unwrap_or_default()
    }
}

/// Deterministic large-file source for the M0 virtual-scroll probe.
pub struct SyntheticSource {
    total_lines: usize,
}

impl SyntheticSource {
    pub fn new(total_lines: usize) -> Self {
        Self { total_lines }
    }
}

impl LineSource for SyntheticSource {
    fn line(&self, index: usize) -> String {
        let n = index + 1;
        if index >= self.total_lines {
            return String::new();
        }
        match n % 7 {
            0 => format!("// line {n:07} — Nib virtual viewport probe"),
            1 => format!("let row_{n:07} = compute_line({n});"),
            2 => format!("    let delta = row_{n:07}.len() as i64;"),
            3 => "    if delta > 0 { total += delta; }".to_string(),
            4 => "// keep the viewport honest: only visible rows exist".to_string(),
            5 => format!("    assert_eq!(row_{n:07}, source.line({index}));"),
            _ => format!("fn generated_{n:07}() -> usize {{ {n} }}"),
        }
    }
}

/// Fixed-size window over a document.
pub struct Viewport {
    source: Box<dyn LineSource>,
    total_lines: usize,
    rows: usize,
    top_line: usize,
    model: Rc<VecModel<SharedString>>,
    line_fetches: usize,
}

impl Viewport {
    pub fn new(source: Box<dyn LineSource>, total_lines: usize, visible_rows: usize) -> Self {
        let total_lines = total_lines.max(1);
        let rows = visible_rows.max(1).min(total_lines);
        let model = Rc::new(VecModel::from(vec![SharedString::default(); rows]));
        let mut viewport = Self {
            source,
            total_lines,
            rows,
            top_line: 0,
            model,
            line_fetches: 0,
        };
        viewport.sync();
        viewport
    }

    pub fn model(&self) -> ModelRc<SharedString> {
        ModelRc::new(self.model.clone())
    }

    pub fn rows(&self) -> usize {
        self.rows
    }

    pub fn total_lines(&self) -> usize {
        self.total_lines
    }

    pub fn top_line(&self) -> usize {
        self.top_line
    }

    pub fn first_line_1based(&self) -> i32 {
        (self.top_line + 1) as i32
    }

    pub fn line_fetches(&self) -> usize {
        self.line_fetches
    }

    pub fn max_top_line(&self) -> usize {
        self.total_lines.saturating_sub(self.rows)
    }

    pub fn scroll_by(&mut self, delta_lines: i32) {
        let next = self.top_line as i64 + delta_lines as i64;
        let clamped = next.clamp(0, self.max_top_line() as i64) as usize;
        if clamped != self.top_line {
            self.top_line = clamped;
            self.sync();
        }
    }

    pub fn scroll_to_line(&mut self, line: usize) {
        let clamped = line.min(self.max_top_line());
        if clamped != self.top_line {
            self.top_line = clamped;
            self.sync();
        }
    }

    pub fn ensure_visible(&mut self, line: usize) {
        if line < self.top_line {
            self.scroll_to_line(line);
        } else if line >= self.top_line + self.rows {
            self.scroll_to_line(line + 1 - self.rows);
        }
    }

    pub fn update_line(&mut self, line: usize, text: &str) {
        if line >= self.top_line && line < self.top_line + self.rows {
            let row = line - self.top_line;
            self.model.set_row_data(row, text.into());
        }
    }

    pub fn line_text(&self, line: usize) -> String {
        self.source.line(line)
    }

    pub fn sync(&mut self) {
        for row in 0..self.rows {
            let text = self.source.line(self.top_line + row);
            self.model.set_row_data(row, text.into());
            self.line_fetches += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn million_line_viewport_only_materializes_visible_rows() {
        let viewport = Viewport::new(Box::new(SyntheticSource::new(1_000_000)), 1_000_000, 64);
        assert_eq!(viewport.rows(), 64);
        assert_eq!(viewport.line_fetches(), 64);
        assert_eq!(viewport.top_line(), 0);
    }

    #[test]
    fn scrolling_clamps_and_fetches_one_screenful() {
        let mut viewport = Viewport::new(Box::new(SyntheticSource::new(1_000_000)), 1_000_000, 64);
        viewport.scroll_by(1);
        assert_eq!(viewport.top_line(), 1);
        assert_eq!(viewport.line_fetches(), 128);
        viewport.scroll_by(i32::MAX);
        assert_eq!(viewport.top_line(), 999_936);
        viewport.scroll_by(i32::MIN);
        assert_eq!(viewport.top_line(), 0);
    }

    #[test]
    fn ensure_visible_moves_to_last_page() {
        let mut viewport = Viewport::new(Box::new(SyntheticSource::new(1_000_000)), 1_000_000, 64);
        viewport.ensure_visible(999_999);
        assert_eq!(viewport.top_line(), 999_936);
        assert_eq!(viewport.first_line_1based(), 999_937);
    }
}
