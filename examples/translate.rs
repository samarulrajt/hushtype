//! Try the subtitle translator: `cargo run --release --example translate -- <weights.gguf> <tokenizer.json> <lang> "text"...`
use hushtype::translate::Translator;
use std::time::Instant;

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let t = Instant::now();
    let mut tr = Translator::load(args[0].as_ref(), args[1].as_ref())?;
    println!("loaded in {:.1}s", t.elapsed().as_secs_f32());
    for text in &args[3..] {
        let t = Instant::now();
        let out = tr.translate(text, &args[2])?;
        println!("{:.2}s  {text}\n       → {out}", t.elapsed().as_secs_f32());
    }
    Ok(())
}
