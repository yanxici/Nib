use std::f32::consts::TAU;

pub struct Canvas<'a> {
    width: i32,
    height: i32,
    pixels: &'a mut [u32],
    clip: (i32, i32, i32, i32),
}

impl<'a> Canvas<'a> {
    pub fn new(pixels: &'a mut [u32], width: u32, height: u32) -> Self {
        Self {
            width: width as i32,
            height: height as i32,
            pixels,
            clip: (0, 0, width as i32, height as i32),
        }
    }

    pub fn reset_clip(&mut self) {
        self.clip = (0, 0, self.width, self.height);
    }

    pub fn set_clip(&mut self, x: i32, y: i32, width: i32, height: i32) {
        let x0 = x.max(0).min(self.width);
        let y0 = y.max(0).min(self.height);
        let x1 = (x + width).max(0).min(self.width);
        let y1 = (y + height).max(0).min(self.height);
        self.clip = (x0, y0, x1.max(x0), y1.max(y0));
    }

    pub fn clear(&mut self, color: u32) {
        self.pixels.fill(color);
    }

    pub fn fill_rect(&mut self, x: i32, y: i32, width: i32, height: i32, color: u32) {
        let (cx0, cy0, cx1, cy1) = self.clip;
        let x0 = x.max(cx0);
        let y0 = y.max(cy0);
        let x1 = (x + width).min(cx1);
        let y1 = (y + height).min(cy1);
        if x0 >= x1 || y0 >= y1 {
            return;
        }
        for yy in y0..y1 {
            let start = yy as usize * self.width as usize + x0 as usize;
            let end = yy as usize * self.width as usize + x1 as usize;
            self.pixels[start..end].fill(color);
        }
    }

    pub fn fill_rounded_rect(
        &mut self,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        radius: i32,
        color: u32,
    ) {
        if width <= 0 || height <= 0 {
            return;
        }
        let radius = radius.max(0).min(width / 2).min(height / 2);
        if radius == 0 {
            self.fill_rect(x, y, width, height, color);
            return;
        }
        let r2 = (radius * radius) as f32;
        for yy in 0..height {
            let top = yy < radius;
            let bottom = yy >= height - radius;
            if !top && !bottom {
                self.fill_rect(x, y + yy, width, 1, color);
                continue;
            }
            let dy = if top {
                radius - yy - 1
            } else {
                yy - (height - radius)
            } as f32;
            let dx = (r2 - dy * dy).sqrt().round() as i32;
            let inset = radius - dx;
            self.fill_rect(x + inset, y + yy, width - inset * 2, 1, color);
        }
    }

    pub fn stroke_rect(&mut self, x: i32, y: i32, width: i32, height: i32, color: u32) {
        if width <= 0 || height <= 0 {
            return;
        }
        self.fill_rect(x, y, width, 1, color);
        self.fill_rect(x, y + height - 1, width, 1, color);
        self.fill_rect(x, y, 1, height, color);
        self.fill_rect(x + width - 1, y, 1, height, color);
    }

    pub fn hline(&mut self, x: i32, y: i32, width: i32, color: u32) {
        self.fill_rect(x, y, width, 1, color);
    }

    pub fn vline(&mut self, x: i32, y: i32, height: i32, color: u32) {
        self.fill_rect(x, y, 1, height, color);
    }

    pub fn blend_pixel(&mut self, x: i32, y: i32, color: u32, alpha: f32) {
        let (cx0, cy0, cx1, cy1) = self.clip;
        if x < cx0 || x >= cx1 || y < cy0 || y >= cy1 {
            return;
        }
        let alpha = alpha.clamp(0.0, 1.0);
        if alpha <= 0.002 {
            return;
        }
        let index = y as usize * self.width as usize + x as usize;
        let dst = self.pixels[index];
        let inv = 1.0 - alpha;
        let r = (((color >> 16) & 0xFF) as f32 * alpha + ((dst >> 16) & 0xFF) as f32 * inv).round()
            as u32;
        let g = (((color >> 8) & 0xFF) as f32 * alpha + ((dst >> 8) & 0xFF) as f32 * inv).round()
            as u32;
        let b = ((color & 0xFF) as f32 * alpha + (dst & 0xFF) as f32 * inv).round() as u32;
        self.pixels[index] = (r << 16) | (g << 8) | b;
    }

    pub fn line(&mut self, mut x0: i32, mut y0: i32, x1: i32, y1: i32, color: u32) {
        let dx = (x1 - x0).abs();
        let sx = if x0 < x1 { 1 } else { -1 };
        let dy = -(y1 - y0).abs();
        let sy = if y0 < y1 { 1 } else { -1 };
        let mut error = dx + dy;
        loop {
            self.blend_pixel(x0, y0, color, 1.0);
            if x0 == x1 && y0 == y1 {
                break;
            }
            let twice = error * 2;
            if twice >= dy {
                error += dy;
                x0 += sx;
            }
            if twice <= dx {
                error += dx;
                y0 += sy;
            }
        }
    }

    pub fn circle(&mut self, cx: i32, cy: i32, radius: i32, color: u32) {
        let steps = (radius * 8).max(24);
        let mut previous = None;
        for step in 0..=steps {
            let angle = TAU * step as f32 / steps as f32;
            let x = cx + (angle.cos() * radius as f32).round() as i32;
            let y = cy + (angle.sin() * radius as f32).round() as i32;
            if let Some((px, py)) = previous {
                self.line(px, py, x, y, color);
            }
            previous = Some((x, y));
        }
    }
}
