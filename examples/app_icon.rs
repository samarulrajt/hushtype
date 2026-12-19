//! Draw the app icon (1024×1024 PNG): cargo run --example app_icon -- out.png
use tiny_skia::{Color, FillRule, Paint, PathBuilder, Pixmap, Rect, Stroke, Transform};

fn main() {
    let out = std::env::args().nth(1).unwrap_or_else(|| "icon.png".into());
    let n = 1024.0f32;
    let mut pm = Pixmap::new(1024, 1024).unwrap();
    let mut p = Paint::default();
    p.anti_alias = true;
    // Rounded-square tile, macOS-style margin.
    let (m, r) = (100.0, 185.0);
    let tile = rounded(m, m, n - 2.0 * m, n - 2.0 * m, r);
    p.set_color(Color::from_rgba8(22, 25, 32, 255));
    pm.fill_path(&tile, &p, FillRule::Winding, Transform::identity(), None);
    // Microphone in white.
    p.set_color(Color::from_rgba8(245, 246, 248, 255));
    let body = rounded(412.0, 250.0, 200.0, 330.0, 100.0);
    pm.fill_path(&body, &p, FillRule::Winding, Transform::identity(), None);
    let mut pb = PathBuilder::new();
    pb.move_to(332.0, 470.0);
    pb.cubic_to(332.0, 720.0, 692.0, 720.0, 692.0, 470.0);
    let arc = pb.finish().unwrap();
    let stroke = Stroke { width: 44.0, line_cap: tiny_skia::LineCap::Round, ..Default::default() };
    pm.stroke_path(&arc, &p, &stroke, Transform::identity(), None);
    pm.fill_rect(Rect::from_xywh(490.0, 640.0, 44.0, 110.0).unwrap(), &p, Transform::identity(), None);
    // Green "ready" dot.
    p.set_color(Color::from_rgba8(60, 170, 90, 255));
    let dot = PathBuilder::from_circle(720.0, 300.0, 62.0).unwrap();
    pm.fill_path(&dot, &p, FillRule::Winding, Transform::identity(), None);
    pm.save_png(&out).unwrap();
    println!("{out}");
}

fn rounded(x: f32, y: f32, w: f32, h: f32, r: f32) -> tiny_skia::Path {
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
    pb.finish().unwrap()
}
