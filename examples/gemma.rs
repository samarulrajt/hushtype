//! Try the Gemma subtitle translator: `cargo run --release --example gemma -- <weights.gguf> <tokenizer.json> <lang> <lines.txt> [formal]`
use hushtype::gemma::Gemma;
use std::time::Instant;

fn main() -> anyhow::Result<()> {
    let a: Vec<String> = std::env::args().skip(1).collect();
    // Optional: load a Whisper model first (as the app does), to check the two share the GPU.
    let _whisper = std::env::var("WHISPER_FIRST").ok().map(|p| hushtype::engine::Engine::load(p.as_ref()).expect("whisper"));
    let t = Instant::now();
    let mut g = Gemma::load(a[0].as_ref(), a[1].as_ref())?;
    println!("loaded in {:.1}s", t.elapsed().as_secs_f32());
    let name = hushtype::translate::language_name(&a[2]).unwrap_or("Tamil");
    let spoken = a.get(4).map(|s| s != "formal").unwrap_or(true);
    for line in std::fs::read_to_string(&a[3])?.lines().filter(|l| !l.trim().is_empty()) {
        let t = Instant::now();
        let out = g.translate(line, &a[2], name, spoken)?;
        println!("{:.2}s  {line}\n       → {out}", t.elapsed().as_secs_f32());
    }
    Ok(())
}
