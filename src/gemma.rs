//! Subtitle translator built on Gemma 3 4B (a small instruction-following model). It writes
//! translations the way people actually talk, keeps the meaning, and keeps the English words
//! people really say in English.
//!
//! Speed: the instructions and examples (the same for every line) are read once per language and
//! the model's state after them is kept; each line then only costs its own words.
//!
//! Gemma is provided under and subject to the Gemma Terms of Use: https://ai.google.dev/gemma/terms

use crate::models::Model;
use anyhow::{Context, Result, anyhow};
use candle_core::quantized::gguf_file;
use candle_core::{Device, Tensor};
use crate::gemma3::ModelWeights;
use std::collections::HashMap;
use std::path::Path;
use tokenizers::Tokenizer;

pub const MODEL: Model = Model {
    id: "gemma3-4b-q4km",
    label: "Translator (Gemma 3 4B)",
    file: "gemma-3-4b-it-q4km.gguf",
    size_mb: 2375,
    url: Some("https://huggingface.co/unsloth/gemma-3-4b-it-GGUF/resolve/main/gemma-3-4b-it-Q4_K_M.gguf"),
};

pub const TOKENIZER: Model = Model {
    id: "gemma3-tokenizer",
    label: "Translator vocabulary",
    file: "gemma3-tokenizer.json",
    size_mb: 32,
    url: Some("https://huggingface.co/unsloth/gemma-3-4b-it/resolve/main/tokenizer.json"),
};

/// Worked examples for a language: (English, translation). They show the style better than rules.
fn examples(lang: &str, spoken: bool) -> &'static [(&'static str, &'static str)] {
    match (lang, spoken) {
        ("ta", true) => &[
            ("Where are you going right now?", "இப்போ எங்க போற?"),
            ("I don't know what he said.", "அவன் என்ன சொன்னான்னு எனக்குத் தெரியல."),
            ("Wait here, I'll be right back.", "இங்கயே இரு, நான் இப்போ வந்துடறேன்."),
            ("This laptop is really fast, but it's expensive.", "இந்த லேப்டாப் ரொம்ப ஃபாஸ்ட், ஆனா விலை ஜாஸ்தி."),
        ],
        ("hi", true) => &[
            ("Where are you going right now?", "अभी कहाँ जा रहे हो?"),
            ("I don't know what he said.", "मुझे नहीं पता उसने क्या कहा।"),
            ("This laptop is really fast, but it's expensive.", "ये लैपटॉप बहुत फ़ास्ट है, पर महँगा है।"),
        ],
        _ => &[],
    }
}

/// The instructions. Tamil's were tuned on test lines (see docs/translation-quality.md); a small
/// model copies words from long hint lists into the wrong places, so hints stay few and paired.
fn instructions(lang_name: &str, lang: &str, spoken: bool) -> String {
    if lang == "ta" && spoken {
        return "You translate English subtitles into spoken Tamil (பேச்சு தமிழ்) as people in Tamil Nadu talk to friends and family, not formal written Tamil.
Rules:
- Same meaning as the English, nothing added, nothing left out. No extra words like என்னடா or என்ன சொல்ற unless the English has them.
- Spoken forms: இருக்கு, பண்ணு, போறேன், வந்துட்டேன், தெரியல, வேணாம், நேத்து, ராத்திரி.
- Words Tamil speakers say in English stay English, written in Tamil script: phone→போன், camera→கேமரா, battery→பேட்டரி, button→பட்டன், subscribe→சப்ஸ்கிரைப், late→லேட், best friend→பெஸ்ட் ஃப்ரெண்ட்.
- Names stay as they sound, written in Tamil script.
- Output only the Tamil line, no notes, no transliteration.".to_string();
    }
    let style = if spoken {
        format!("You translate English subtitles into {lang_name} as people speak it every day with friends and family, not formal written {lang_name}.")
    } else {
        format!("You translate English subtitles into natural, standard {lang_name}.")
    };
    format!(
        "{style}
Rules:
- Same meaning as the English, nothing added, nothing left out.
- Words {lang_name} speakers normally say in English (phone, camera, battery, button, subscribe) stay English, written in {lang_name} script.
- Names stay as they sound.
- Output only the {lang_name} line, no notes, no transliteration."
    )
}

/// Gemma's chat format: the instructions as a turn of their own, then the worked examples (the
/// layout Gemma follows best; folding the instructions into the first example made it copy
/// words from them).
fn prefix_prompt(lang: &str, lang_name: &str, spoken: bool) -> String {
    let mut prompt = format!("<bos><start_of_turn>user\n{}<end_of_turn>\n", instructions(lang_name, lang, spoken));
    for (en, tr) in examples(lang, spoken) {
        prompt += &format!("<start_of_turn>user\n{en}<end_of_turn>\n<start_of_turn>model\n{tr}<end_of_turn>\n");
    }
    prompt
}

pub struct Gemma {
    base: ModelWeights,
    tokenizer: Tokenizer,
    device: Device,
    /// Model state after the instructions and examples, per (language, spoken): (state, tokens).
    primed: HashMap<(String, bool), (ModelWeights, usize)>,
    stop: Vec<u32>,
}

impl Gemma {
    pub fn load(weights: &Path, tokenizer: &Path) -> Result<Self> {
        let device = device();
        let mut file = std::fs::File::open(weights).with_context(|| format!("open {}", weights.display()))?;
        let content = gguf_file::Content::read(&mut file).map_err(|e| anyhow!("read {}: {e}", weights.display()))?;
        let base = ModelWeights::from_gguf(content, &mut file, &device)?;
        let tokenizer = Tokenizer::from_file(tokenizer).map_err(|e| anyhow!("tokenizer: {e}"))?;
        let stop = ["<end_of_turn>", "<eos>"].iter().filter_map(|t| tokenizer.token_to_id(t)).collect();
        Ok(Self { base, tokenizer, device, primed: HashMap::new(), stop })
    }

    fn tokens(&self, text: &str) -> Result<Vec<u32>> {
        Ok(self.tokenizer.encode(text, false).map_err(|e| anyhow!("{e}"))?.get_ids().to_vec())
    }

    fn prefix_tokens(&self, lang: &str, lang_name: &str, spoken: bool) -> Result<Vec<u32>> {
        self.tokens(&prefix_prompt(lang, lang_name, spoken))
    }

    /// The model after reading the instructions and examples (computed once per language).
    fn primed(&mut self, lang: &str, lang_name: &str, spoken: bool) -> Result<(ModelWeights, usize)> {
        let key = (lang.to_string(), spoken);
        if let Some((m, n)) = self.primed.get(&key) {
            return Ok((m.clone(), *n));
        }
        let prompt = prefix_prompt(lang, lang_name, spoken);
        let ids = self.tokens(&prompt)?;
        let mut m = self.base.clone();
        m.forward(&Tensor::new(ids.as_slice(), &self.device)?.unsqueeze(0)?, 0)?;
        self.primed.insert(key, (m.clone(), ids.len()));
        Ok((m, ids.len()))
    }

    /// Translate one English line into `lang` (a translate::LANGUAGES code).
    pub fn translate(&mut self, text: &str, lang: &str, lang_name: &str, spoken: bool) -> Result<String> {
        let text = text.trim();
        if text.is_empty() {
            return Ok(String::new());
        }
        let (mut m, mut pos) = self.primed(lang, lang_name, spoken)?;
        let mut ids = self.tokens(&format!("<start_of_turn>user\n{text}<end_of_turn>\n<start_of_turn>model\n"))?;
        if std::env::var("HUSHTYPE_GEMMA_NOCACHE").is_ok() {
            // Debugging: read the whole prompt again instead of continuing from the saved state.
            let prefix = self.prefix_tokens(lang, lang_name, spoken)?;
            ids = [prefix, ids].concat();
            m = self.base.clone();
            pos = 0;
        }
        let mut logits = m.forward(&Tensor::new(ids.as_slice(), &self.device)?.unsqueeze(0)?, pos)?;
        pos += ids.len();
        // A subtitle line's translation is short; this also stops a model that runs on.
        let max = 40 + text.split_whitespace().count() * 6;
        let mut out: Vec<u32> = Vec::new();
        for _ in 0..max {
            let next = logits.squeeze(0)?.argmax(0)?.to_scalar::<u32>()?;
            if self.stop.contains(&next) {
                break;
            }
            out.push(next);
            if self.tokenizer.decode(&out[out.len().saturating_sub(1)..], false).is_ok_and(|s| s.contains('\n')) {
                break;
            }
            logits = m.forward(&Tensor::new(&[next], &self.device)?.unsqueeze(0)?, pos)?;
            pos += 1;
        }
        let s = self.tokenizer.decode(&out, true).map_err(|e| anyhow!("{e}"))?;
        Ok(clean(&s))
    }
}

/// First line only, without quotes or stray characters from other writing systems (a small
/// model sometimes slips a Chinese or Japanese character in).
pub fn clean(s: &str) -> String {
    let line = s.lines().find(|l| !l.trim().is_empty()).unwrap_or("").trim();
    let line: String = line
        .chars()
        .filter(|c| !matches!(*c as u32, 0x3040..=0x30FF | 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xAC00..=0xD7AF))
        .collect();
    line.trim().trim_matches(|c| c == '"' || c == '“' || c == '”').trim().to_string()
}

fn device() -> Device {
    #[cfg(target_os = "macos")]
    if std::env::var("HUSHTYPE_TRANSLATE_CPU").is_err() {
        if let Ok(d) = Device::new_metal(0) {
            return d;
        }
    }
    Device::Cpu
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean_keeps_one_tamil_line() {
        assert_eq!(clean("முடிஞ்ச咯.\n(note)"), "முடிஞ்ச.");
        assert_eq!(clean("\"போலாம்\""), "போலாம்");
        assert_eq!(clean("\n\nசரி"), "சரி");
    }
}
