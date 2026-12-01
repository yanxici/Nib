use std::collections::HashMap;
use std::fs;
use std::path::Path;

use ab_glyph::{point, Font, FontArc, FontVec, GlyphId, PxScale, ScaleFont};

use crate::canvas::Canvas;

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
struct GlyphKey {
    face: u8,
    glyph: u16,
    size_q: u32,
}

struct CachedGlyph {
    width: u32,
    height: u32,
    left: f32,
    top: f32,
    advance: f32,
    coverage: Vec<u8>,
}

pub struct TextRenderer {
    ui: FontArc,
    ui_cjk: FontArc,
    mono: FontArc,
    mono_cjk: FontArc,
    cache: HashMap<GlyphKey, CachedGlyph>,
}

impl TextRenderer {
    pub fn new() -> Result<Self, String> {
        let segui = fs::read(r"C:\Windows\Fonts\segoeui.ttf")
            .map_err(|error| format!("read Segoe UI: {error}"))?;
        let consola = fs::read(r"C:\Windows\Fonts\consola.ttf")
            .map_err(|error| format!("read Consolas: {error}"))?;
        let cjk_path = if Path::new(r"C:\Windows\Fonts\simhei.ttf").exists() {
            r"C:\Windows\Fonts\simhei.ttf"
        } else {
            r"C:\Windows\Fonts\msyh.ttc"
        };
        let cjk = fs::read(cjk_path).map_err(|error| format!("read CJK font: {error}"))?;
        let ui =
            FontArc::try_from_vec(segui).map_err(|error| format!("parse Segoe UI: {error}"))?;
        let mono =
            FontArc::try_from_vec(consola).map_err(|error| format!("parse Consolas: {error}"))?;
        let cjk = if cjk_path.ends_with(".ttc") {
            let font = FontVec::try_from_vec_and_index(cjk, 0)
                .map_err(|error| format!("parse CJK collection: {error}"))?;
            FontArc::new(font)
        } else {
            FontArc::try_from_vec(cjk).map_err(|error| format!("parse CJK font: {error}"))?
        };

        Ok(Self {
            ui,
            ui_cjk: cjk.clone(),
            mono,
            mono_cjk: cjk,
            cache: HashMap::new(),
        })
    }

    fn glyph_for(&self, ch: char, mono: bool) -> (u8, GlyphId) {
        let base = if mono { &self.mono } else { &self.ui };
        let base_face = if mono { 2 } else { 0 };
        let cjk = if mono { &self.mono_cjk } else { &self.ui_cjk };
        let cjk_face = if mono { 3 } else { 1 };
        let id = base.glyph_id(ch);
        if id.0 != 0 {
            (base_face, id)
        } else {
            (cjk_face, cjk.glyph_id(ch))
        }
    }

    pub fn measure(&self, text: &str, size: f32, mono: bool) -> f32 {
        let scale = PxScale::from(size);
        let mono_scaled = self.mono.as_scaled(scale);
        let mono_cjk_scaled = self.mono_cjk.as_scaled(scale);
        let ui_scaled = self.ui.as_scaled(scale);
        let ui_cjk_scaled = self.ui_cjk.as_scaled(scale);
        let mut width = 0.0;
        for ch in text.chars() {
            let (face, id) = self.glyph_for(ch, mono);
            width += match face {
                0 => ui_scaled.h_advance(id),
                1 => ui_cjk_scaled.h_advance(id),
                2 => mono_scaled.h_advance(id),
                _ => mono_cjk_scaled.h_advance(id),
            };
        }
        width
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &mut self,
        canvas: &mut Canvas<'_>,
        text: &str,
        mut pen_x: f32,
        baseline_y: f32,
        size: f32,
        color: u32,
        mono: bool,
    ) -> f32 {
        let start_x = pen_x;
        let size_q = (size * 64.0).round() as u32;
        for ch in text.chars() {
            let (face, glyph) = self.glyph_for(ch, mono);
            let key = GlyphKey {
                face,
                glyph: glyph.0,
                size_q,
            };
            if !self.cache.contains_key(&key) {
                let font = match face {
                    0 => &self.ui,
                    1 => &self.ui_cjk,
                    2 => &self.mono,
                    _ => &self.mono_cjk,
                };
                let cached = rasterize(font, size, glyph);
                self.cache.insert(key, cached);
            }
            let cached = self.cache.get(&key).expect("glyph inserted");
            let draw_x = pen_x + cached.left;
            let draw_y = baseline_y + cached.top;
            let base_x = draw_x.round() as i32;
            let base_y = draw_y.round() as i32;
            for row in 0..cached.height {
                for column in 0..cached.width {
                    let coverage = cached.coverage[(row * cached.width + column) as usize];
                    if coverage != 0 {
                        canvas.blend_pixel(
                            base_x + column as i32,
                            base_y + row as i32,
                            color,
                            coverage as f32 / 255.0,
                        );
                    }
                }
            }
            pen_x += cached.advance;
        }
        pen_x - start_x
    }

    pub fn baseline_for_box(&self, box_top: f32, box_height: f32, size: f32, mono: bool) -> f32 {
        let scale = PxScale::from(size);
        let font: &FontArc = if mono { &self.mono } else { &self.ui };
        let scaled = font.as_scaled(scale);
        let ascent = scaled.ascent();
        let descent = scaled.descent();
        box_top + (box_height - (ascent - descent)) * 0.5 + ascent
    }
}

fn rasterize(font: &FontArc, size: f32, glyph: GlyphId) -> CachedGlyph {
    let scale = PxScale::from(size);
    let scaled = font.as_scaled(scale);
    let advance = scaled.h_advance(glyph);
    let glyph = glyph.with_scale_and_position(size, point(0.0, 0.0));
    let Some(outline) = scaled.outline_glyph(glyph) else {
        return CachedGlyph {
            width: 1,
            height: 1,
            left: 0.0,
            top: 0.0,
            advance,
            coverage: vec![0],
        };
    };
    let bounds = outline.px_bounds();
    let width = bounds.width().max(1.0).ceil() as u32;
    let height = bounds.height().max(1.0).ceil() as u32;
    let mut coverage = vec![0u8; (width * height) as usize];
    outline.draw(|x, y, value| {
        if x < width && y < height {
            coverage[(y * width + x) as usize] = (value.clamp(0.0, 1.0) * 255.0).round() as u8;
        }
    });
    CachedGlyph {
        width,
        height,
        left: bounds.min.x,
        top: bounds.min.y,
        advance,
        coverage,
    }
}
