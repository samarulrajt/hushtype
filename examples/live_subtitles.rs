//! Capture what the computer plays for N seconds and print English subtitles as they come.
//! cargo run --release --example live_subtitles -- 20 medium-q5
#[path = "../src/sysaudio.rs"]
mod sysaudio;
use hushtype::{config, engine::Engine, models, segmenter::Segmenter, text};
use std::sync::{Arc, atomic::AtomicU32};

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let secs: u64 = args.get(1).and_then(|s| s.parse().ok()).unwrap_or(20);
    let m = models::find(args.get(2).map(String::as_str).unwrap_or("medium-q5")).expect("model");
    let engine = Engine::load(&models::ensure(&config::models_dir()?, m, |_, _| {})?)?;
    let cap = sysaudio::SystemAudio::start(Arc::new(AtomicU32::new(0)))?;
    eprintln!("listening for {secs}s…");
    let mut seg = Segmenter::new();
    let t0 = std::time::Instant::now();
    while t0.elapsed().as_secs() < secs {
        std::thread::sleep(std::time::Duration::from_millis(250));
        for chunk in seg.push(&cap.take()) {
            let t = std::time::Instant::now();
            let out = text::finish(&engine.translate(&chunk.audio, None)?, &[]);
            println!("[{:5.1}s] ({:.1}s audio, {:.2}s) {out}", t0.elapsed().as_secs_f32(), chunk.audio.len() as f32 / 16000.0, t.elapsed().as_secs_f32());
        }
    }
    Ok(())
}
