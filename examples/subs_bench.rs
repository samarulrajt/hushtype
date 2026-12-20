//! Live-subtitle benchmark: streams a WAV through the same pipeline as the app, in simulated
//! real time (audio arrives at 1x; translation time delays what comes after), and scores the
//! lines against a reference .srt.
//!
//! cargo run --release --example subs_bench -- film16k.wav reference.srt [model] [lang]
//! Prints: lines caught, word recall, delay after the line starts/ends, and false lines.

use hushtype::{audio::TARGET_RATE, config, engine::Engine, live::{Kind, Live}, models};

struct Cue {
    start: f32,
    end: f32,
    words: Vec<String>,
}

struct Shown {
    from: f32,
    to: f32,
    at: f32,
    words: Vec<String>,
    text: String,
}

fn words(s: &str) -> Vec<String> {
    s.to_lowercase()
        .split(|c: char| !c.is_alphanumeric() && c != '\'')
        .filter(|w| !w.is_empty())
        .map(|w| w.trim_matches('\'').to_string())
        .collect()
}

fn ts(s: &str) -> f32 {
    let p: Vec<f32> = s.trim().replace(',', ":").split(':').map(|x| x.parse().unwrap_or(0.0)).collect();
    p[0] * 3600.0 + p[1] * 60.0 + p[2] + p[3] / 1000.0
}

fn srt(path: &str) -> Vec<Cue> {
    let t = std::fs::read_to_string(path).expect("srt");
    t.replace('\r', "")
        .split("\n\n")
        .filter_map(|b| {
            let mut l = b.lines().skip_while(|l| !l.contains("-->"));
            let times = l.next()?;
            let (a, z) = times.split_once("-->")?;
            let body: Vec<&str> = l.collect();
            Some(Cue { start: ts(a), end: ts(z), words: words(&body.join(" ")) })
        })
        .filter(|c| !c.words.is_empty())
        .collect()
}

fn main() -> anyhow::Result<()> {
    let a: Vec<String> = std::env::args().collect();
    let (wav, srt_path) = (&a[1], &a[2]);
    let model = a.get(3).map(String::as_str).unwrap_or("medium-q5");
    let lang = a.get(4).map(String::as_str).filter(|l| *l != "auto");
    let cues = srt(srt_path);

    let mut r = hound::WavReader::open(wav)?;
    assert_eq!(r.spec().sample_rate, TARGET_RATE);
    let pcm: Vec<f32> = r.samples::<i16>().map(|s| s.unwrap() as f32 / 32768.0).collect();
    let m = models::find(model).expect("model");
    let engine = Engine::load(&models::ensure(&config::models_dir()?, m, |_, _| {})?)?;
    // GEMMA_FIRST=1: load the Gemma translator and translate a line first, as the app does, to
    // check the two models share the graphics chip without harm.
    let _gemma = if std::env::var("GEMMA_FIRST").is_ok() {
        let d = config::models_dir()?;
        let mut g = hushtype::gemma::Gemma::load(&d.join(hushtype::gemma::MODEL.file), &d.join(hushtype::gemma::TOKENIZER.file))?;
        eprintln!("gemma: {}", g.translate("Where were you last night?", "ta", "Tamil", true)?);
        Some(g)
    } else {
        None
    };

    let fast = match std::env::var("DRAFT").ok() {
        Some(id) => Some(Engine::load(&models::ensure(&config::models_dir()?, models::find(&id).expect("draft model"), |_, _| {})?)?),
        None => None,
    };
    let speech = if std::env::var_os("NO_VAD").is_some() {
        None
    } else {
        Some(hushtype::engine::speech_scorer(&models::ensure(&config::models_dir()?, &models::SPEECH_DETECTOR, |_, _| {})?)?)
    };
    let mut live = Live::new(engine, fast, speech, lang.map(str::to_string));
    let step = TARGET_RATE as usize / 5; // the app polls every 200 ms
    let mut clock = 0f32; // when the pipeline is free again (seconds of stream time)
    let mut shown = Vec::new();
    let mut drafts: Vec<(f32, f32, f32, Vec<String>)> = Vec::new();
    let mut busy = 0f32;
    for (i, piece) in pcm.chunks(step).enumerate() {
        let now = ((i + 1) * step) as f32 / TARGET_RATE as f32;
        for o in live.feed(piece, clock <= now + 0.2) {
            busy += o.took;
            clock = clock.max(now) + o.took;
            if o.text.is_empty() {
                continue;
            }
            match o.kind {
                Kind::Final => {
                    eprintln!("[{:6.1}-{:6.1} shown {:6.1}] {}", o.from, o.to, clock, o.text);
                    shown.push(Shown { from: o.from, to: o.to, at: clock, words: words(&o.text), text: o.text });
                }
                Kind::Draft => {
                    eprintln!("    draft {:6.1}-{:6.1} shown {:6.1}: {}", o.from, o.to, clock, o.text);
                    drafts.push((o.from, o.to, clock, words(&o.text)));
                }
            }
        }
    }

    // Score.
    let (mut caught, mut said, mut heard) = (0, 0usize, 0usize);
    let (mut d_start, mut d_end, mut n_delay) = (0f32, 0f32, 0);
    for c in &cues {
        let near: Vec<&Shown> = shown.iter().filter(|s| s.from < c.end + 0.5 && s.to > c.start - 0.5).collect();
        let pool: Vec<&String> = near.iter().flat_map(|s| s.words.iter()).collect();
        let hit = c.words.iter().filter(|w| pool.contains(w)).count();
        said += c.words.len();
        heard += hit;
        if hit * 2 >= c.words.len() {
            caught += 1;
            // First text the viewer sees for this line: a draft or the final, whichever came first.
            let draft_first = drafts
                .iter()
                .filter(|d| d.0 < c.end + 0.5 && d.1 > c.start - 0.5 && d.3.iter().any(|w| c.words.contains(w)))
                .map(|d| d.2)
                .fold(f32::MAX, f32::min);
            let first = near.iter().map(|s| s.at).fold(f32::MAX, f32::min).min(draft_first);
            d_start += first - c.start;
            d_end += first - c.end;
            n_delay += 1;
        }
    }
    let false_lines: Vec<&Shown> =
        shown.iter().filter(|s| !cues.iter().any(|c| s.from < c.end + 1.0 && s.to > c.start - 1.0)).collect();
    let dur = pcm.len() as f32 / TARGET_RATE as f32;
    println!("model {model}  lang {:?}", lang.unwrap_or("auto"));
    println!("lines caught      {caught}/{} ({:.0}%)", cues.len(), 100.0 * caught as f32 / cues.len() as f32);
    println!("word recall       {:.0}%", 100.0 * heard as f32 / said.max(1) as f32);
    println!("drafts            {}", drafts.len());
    println!("delay after start {:.1} s   after end {:.1} s (avg over caught lines)", d_start / n_delay.max(1) as f32, d_end / n_delay.max(1) as f32);
    println!("false lines       {} {:?}", false_lines.len(), false_lines.iter().map(|s| s.text.as_str()).take(6).collect::<Vec<_>>());
    println!("compute           {:.0}% of real time", 100.0 * busy / dur);
    Ok(())
}
