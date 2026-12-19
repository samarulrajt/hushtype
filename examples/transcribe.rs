//! Transcribe a WAV file with the same pipeline the app uses.
//! cargo run --release --example transcribe -- file.wav [model-id]
use hushtype::{audio, config, engine::Engine, models, text};

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let wav = args.get(1).expect("usage: transcribe file.wav [model-id]");
    let model_id = args.get(2).map(String::as_str).unwrap_or("base.en");
    let m = models::find(model_id).expect("unknown model id");
    let path = models::ensure(&config::models_dir()?, m, |d, t| {
        if t > 0 && d % (8 << 20) < 65536 { eprintln!("downloading {} / {} MB", d >> 20, t >> 20); }
    })?;

    let mut r = hound::WavReader::open(wav)?;
    let spec = r.spec();
    let raw: Vec<f32> = match spec.sample_format {
        hound::SampleFormat::Float => r.samples::<f32>().map(|s| s.unwrap()).collect(),
        hound::SampleFormat::Int => {
            let scale = (1i64 << (spec.bits_per_sample - 1)) as f32;
            r.samples::<i32>().map(|s| s.unwrap() as f32 / scale).collect()
        }
    };
    let ch = spec.channels as usize;
    let mono: Vec<f32> = raw.chunks(ch).map(|f| f.iter().sum::<f32>() / ch as f32).collect();
    let pcm = audio::resample(&mono, spec.sample_rate, audio::TARGET_RATE);

    let t0 = std::time::Instant::now();
    let engine = Engine::load(&path)?;
    let t1 = std::time::Instant::now();
    let vocab: Vec<String> = std::env::var("VOCAB").ok().map(|v| v.split(',').map(|s| s.trim().to_string()).collect()).unwrap_or_default();
    let lang = std::env::var("LANG_CODE").ok();
    let lang = lang.as_deref().or(Some("en").filter(|_| model_id.ends_with(".en")));
    let raw_text = if std::env::var_os("TRANSLATE").is_some() { engine.translate(&pcm, lang)? } else { engine.transcribe(&pcm, lang, &vocab)? };
    let t2 = std::time::Instant::now();
    println!("raw:   {raw_text}");
    println!("final: {}", text::finish(&raw_text, &[]));
    eprintln!("audio {:.1}s | load {:.2}s | transcribe {:.2}s | rms {:.3}",
        pcm.len() as f32 / 16000.0, (t1 - t0).as_secs_f32(), (t2 - t1).as_secs_f32(), audio::rms(&pcm));
    Ok(())
}
