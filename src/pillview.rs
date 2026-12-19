//! Drawing of the on-screen recording pill, kept separate from the window so it can be
//! rendered to an image for tests and previews.

use tiny_skia::{Color, FillRule, Paint, PathBuilder, Pixmap, Rect, Transform};

/// Logical size of the pill.
pub const W: f32 = 300.0;
pub const H: f32 = 48.0;
pub const BARS: usize = 18;

pub const RED: [u8; 3] = [220, 50, 50];
pub const ORANGE: [u8; 3] = [230, 160, 20];
pub const GREEN: [u8; 3] = [60, 170, 90];
pub const GREY: [u8; 3] = [120, 124, 134];

/// What the pill shows in one frame.
pub enum View<'a> {
    /// Recording: elapsed seconds and recent input levels (0..1, oldest first).
    Listening { secs: u64, levels: &'a [f32] },
    /// Transcribing; `phase` (0..3) picks which dot is lit.
    Working { phase: usize },
    Message { text: &'a str, dot: [u8; 3] },
}

/// Map a microphone RMS level to 0..1 for the bars. Speech is roughly 0.01–0.3 RMS.
pub fn bar_level(rms: f32) -> f32 {
    ((rms.max(1e-4).log10() + 2.6) / 2.0).clamp(0.0, 1.0)
}

/// Render one frame at `scale` (device pixels per logical pixel).
pub fn render(view: &View, scale: f32, font: Option<&fontdue::Font>) -> Option<Pixmap> {
    let s = scale;
    let mut pm = Pixmap::new((W * s).round() as u32, (H * s).round() as u32)?;
    pm.fill(Color::from_rgba8(20, 22, 27, 255));
    let cy = H / 2.0 * s;
    let (dot, label) = match view {
        View::Listening { secs, .. } => (RED, format!("Listening · {}:{:02}", secs / 60, secs % 60)),
        View::Working { .. } => (ORANGE, "Transcribing…".to_string()),
        View::Message { text, dot } => (*dot, text.to_string()),
    };
    fill_circle(&mut pm, 26.0 * s, cy, 14.0 * s, dot);
    let mut text_x = 52.0 * s;
    match view {
        View::Listening { levels, .. } => {
            // Microphone glyph in the red dot.
            fill_round_rect(&mut pm, 23.0 * s, cy - 8.0 * s, 6.0 * s, 10.0 * s, 3.0 * s, [255, 255, 255]);
            fill_round_rect(&mut pm, 25.2 * s, cy + 3.0 * s, 1.6 * s, 5.0 * s, 0.8 * s, [255, 255, 255]);
            for (i, l) in levels.iter().take(BARS).enumerate() {
                let h = (4.0 + l.clamp(0.0, 1.0) * 22.0) * s;
                fill_round_rect(&mut pm, (52.0 + i as f32 * 5.0) * s, cy - h / 2.0, 3.0 * s, h, 1.5 * s, [235, 238, 244]);
            }
            text_x = (52.0 + BARS as f32 * 5.0 + 10.0) * s;
        }
        View::Working { phase } => {
            for i in 0..3 {
                let c = if i == phase % 3 { [235, 238, 244] } else { [90, 95, 106] };
                fill_circle(&mut pm, (56.0 + i as f32 * 10.0) * s, cy, 3.0 * s, c);
            }
            text_x = 92.0 * s;
        }
        View::Message { .. } => {}
    }
    if let Some(font) = font {
        let max = W * s - text_x - 14.0 * s;
        draw_text(&mut pm, font, &label, text_x, cy, 15.0 * s, max, [245, 246, 248]);
    }
    Some(pm)
}

fn paint(rgb: [u8; 3]) -> Paint<'static> {
    let mut p = Paint::default();
    p.anti_alias = true;
    p.set_color_rgba8(rgb[0], rgb[1], rgb[2], 255);
    p
}

fn fill_circle(pm: &mut Pixmap, x: f32, y: f32, r: f32, rgb: [u8; 3]) {
    if let Some(path) = PathBuilder::from_circle(x, y, r) {
        pm.fill_path(&path, &paint(rgb), FillRule::Winding, Transform::identity(), None);
    }
}

fn fill_round_rect(pm: &mut Pixmap, x: f32, y: f32, w: f32, h: f32, r: f32, rgb: [u8; 3]) {
    let r = r.min(w / 2.0).min(h / 2.0);
    let mut pb = PathBuilder::new();
    pb.move_to(x + r, y);
    pb.line_to(x + w - r, y);
    pb.quad_to(x + w, y, x + w, y + r);
    pb.line_to(x + w, y + h - r);
    pb.quad_to(x + w, y + h, x + w - r, y + h);
    pb.line_to(x + r, y + h);
    pb.quad_to(x, y + h, x, y + h - r);
    pb.line_to(x, y + r);
    pb.quad_to(x, y, x + r, y);
    pb.close();
    match pb.finish() {
        Some(path) => pm.fill_path(&path, &paint(rgb), FillRule::Winding, Transform::identity(), None),
        None => {
            if let Some(rect) = Rect::from_xywh(x, y, w, h) {
                pm.fill_rect(rect, &paint(rgb), Transform::identity(), None);
            }
        }
    }
}

/// Draw one line of text vertically centred on `cy`, cut with "…" if wider than `max`.
fn draw_text(pm: &mut Pixmap, font: &fontdue::Font, text: &str, x: f32, cy: f32, px: f32, max: f32, rgb: [u8; 3]) {
    let width = |t: &str| t.chars().map(|c| font.metrics(c, px).advance_width).sum::<f32>();
    let mut t = text.to_string();
    if width(&t) > max {
        while !t.is_empty() && width(&format!("{t}…")) > max {
            t.pop();
        }
        t = format!("{}…", t.trim_end());
    }
    let lm = font.horizontal_line_metrics(px);
    let (ascent, descent) = lm.map(|m| (m.ascent, m.descent)).unwrap_or((px * 0.8, -px * 0.2));
    let baseline = cy + (ascent + descent) / 2.0;
    let (pw, ph) = (pm.width() as i32, pm.height() as i32);
    let data = pm.data_mut();
    let mut pen = x;
    for c in t.chars() {
        let (m, bitmap) = font.rasterize(c, px);
        let gx = (pen + m.xmin as f32).round() as i32;
        let gy = (baseline - m.height as f32 - m.ymin as f32).round() as i32;
        for row in 0..m.height as i32 {
            for col in 0..m.width as i32 {
                let a = bitmap[(row * m.width as i32 + col) as usize] as u32;
                let (dx, dy) = (gx + col, gy + row);
                if a == 0 || dx < 0 || dy < 0 || dx >= pw || dy >= ph {
                    continue;
                }
                let i = ((dy * pw + dx) * 4) as usize;
                for k in 0..3 {
                    let d = data[i + k] as u32;
                    data[i + k] = ((rgb[k] as u32 * a + d * (255 - a)) / 255) as u8;
                }
            }
        }
        pen += m.advance_width;
    }
}

/// The system UI font: Segoe UI on Windows, Arial/Helvetica on macOS. No text if none is found.
pub fn load_font() -> Option<fontdue::Font> {
    let candidates: &[&str] = if cfg!(windows) {
        &[r"C:\Windows\Fonts\segoeui.ttf", r"C:\Windows\Fonts\arial.ttf"]
    } else if cfg!(target_os = "macos") {
        &["/System/Library/Fonts/Supplemental/Arial.ttf", "/Library/Fonts/Arial.ttf"]
    } else {
        &["/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf", "/usr/share/fonts/TTF/DejaVuSans.ttf"]
    };
    candidates.iter().find_map(|p| {
        let bytes = std::fs::read(p).ok()?;
        fontdue::Font::from_bytes(bytes, fontdue::FontSettings::default()).ok()
    })
}

