//! Render every pill state to PNG files: cargo run --release --example pill_preview -- out_dir
use hushtype::pillview::{self, GREEN, GREY, RED, View};

fn main() {
    let dir = std::path::PathBuf::from(std::env::args().nth(1).unwrap_or_else(|| ".".into()));
    std::fs::create_dir_all(&dir).unwrap();
    let font = pillview::load_font();
    let levels: Vec<f32> = (0..pillview::BARS)
        .map(|i| pillview::bar_level(0.02 + 0.12 * ((i as f32 * 0.7).sin() * (i as f32 * 0.31).cos()).abs()))
        .collect();
    let views = [
        ("1-listening", View::Listening { secs: 7, levels: &levels }),
        ("2-working", View::Working { phase: 1 }),
        ("3-done", View::Message { text: "Inserted 23 words", dot: GREEN }),
        ("4-nothing", View::Message { text: "Didn't catch that", dot: GREY }),
        ("5-error", View::Message { text: "Microphone is in use by another app", dot: RED }),
    ];
    for (name, v) in &views {
        let pm = pillview::render(v, 2.0, font.as_ref()).expect("render");
        let path = dir.join(format!("pill-{name}.png"));
        pm.save_png(&path).unwrap();
        println!("{}", path.display());
    }
}
