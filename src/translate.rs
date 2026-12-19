//! Offline translation of subtitle lines from English into the viewer's language, with
//! Google's MADLAD-400 3B model (Apache-2.0, 400+ languages), run by candle on the CPU.

use crate::models::Model;
use anyhow::{Result, anyhow};
use crate::t5;
use candle_core::{D, Device, Tensor};
use std::path::Path;
use tokenizers::Tokenizer;

/// Translation model weights (4-bit).
pub const MODEL: Model = Model {
    id: "madlad400-3b-q4k",
    label: "Translator (400 languages)",
    file: "madlad400-3b-mt-q4k.gguf",
    size_mb: 1655,
    url: Some("https://huggingface.co/jbochi/madlad400-3b-mt/resolve/main/model-q4k.gguf"),
};

pub const TOKENIZER: Model = Model {
    id: "madlad400-tokenizer",
    label: "Translator vocabulary",
    file: "madlad400-tokenizer.json",
    size_mb: 17,
    url: Some("https://huggingface.co/jbochi/madlad400-3b-mt/resolve/main/tokenizer.json"),
};

/// The model's config.json (small and fixed, so it ships inside the app).
const CONFIG: &str = r#"{
  "d_ff": 8192, "d_kv": 128, "d_model": 1024, "dropout_rate": 0.1,
  "decoder_start_token_id": 0, "pad_token_id": 1, "eos_token_id": 2,
  "feed_forward_proj": "gated-gelu", "initializer_factor": 1.0, "is_encoder_decoder": true,
  "layer_norm_epsilon": 1e-06, "num_decoder_layers": 32, "num_heads": 16, "num_layers": 32,
  "relative_attention_max_distance": 128, "relative_attention_num_buckets": 32,
  "tie_word_embeddings": false, "use_cache": true, "vocab_size": 256000
}"#;

/// Subtitle languages offered besides English and "as spoken": (code, name).
pub const LANGUAGES: &[(&str, &str)] = &[
    ("ta", "Tamil"),
    ("hi", "Hindi"),
    ("te", "Telugu"),
    ("ml", "Malayalam"),
    ("kn", "Kannada"),
    ("bn", "Bengali"),
    ("mr", "Marathi"),
    ("gu", "Gujarati"),
    ("pa", "Punjabi"),
    ("ur", "Urdu"),
    ("si", "Sinhala"),
    ("es", "Spanish"),
    ("fr", "French"),
    ("de", "German"),
    ("it", "Italian"),
    ("pt", "Portuguese"),
    ("nl", "Dutch"),
    ("pl", "Polish"),
    ("ru", "Russian"),
    ("uk", "Ukrainian"),
    ("tr", "Turkish"),
    ("ar", "Arabic"),
    ("fa", "Persian"),
    ("zh", "Chinese"),
    ("ja", "Japanese"),
    ("ko", "Korean"),
    ("id", "Indonesian"),
    ("ms", "Malay"),
    ("vi", "Vietnamese"),
    ("th", "Thai"),
];

pub fn language_name(code: &str) -> Option<&'static str> {
    LANGUAGES.iter().find(|(c, _)| *c == code).map(|(_, n)| *n)
}

pub struct Translator {
    model: t5::T5ForConditionalGeneration,
    tokenizer: Tokenizer,
    config: t5::Config,
    device: Device,
}

impl Translator {
    pub fn load(weights: &Path, tokenizer: &Path) -> Result<Self> {
        // CPU: measured faster than candle's Metal path for this model, and it leaves the GPU to Whisper.
        let device = Device::Cpu;
        let config: t5::Config = serde_json::from_str(CONFIG)?;
        let vb = t5::VarBuilder::from_gguf(weights, &device)?;
        let model = t5::T5ForConditionalGeneration::load(vb, &config)?;
        let tokenizer = Tokenizer::from_file(tokenizer).map_err(|e| anyhow!("translator vocabulary: {e}"))?;
        Ok(Self { model, tokenizer, config, device })
    }

    /// Translate `text` into the language with code `to` (e.g. "ta"). About 0.4–0.6 s a line on
    /// an M-series Mac. (Several lines in one batch measured slower on the CPU with this 4-bit
    /// model, so lines go one at a time.)
    pub fn translate(&mut self, text: &str, to: &str) -> Result<String> {
        let text = text.trim();
        if text.is_empty() {
            return Ok(String::new());
        }
        let ids = self
            .tokenizer
            .encode(format!("<2{to}> {text}"), true)
            .map_err(|e| anyhow!("{e}"))?
            .get_ids()
            .to_vec();
        let input = Tensor::new(ids.as_slice(), &self.device)?.unsqueeze(0)?;
        let start = self.config.decoder_start_token_id.unwrap_or(self.config.pad_token_id) as u32;
        let mut out = vec![start];
        // Indian scripts take more tokens than English; stop runaway repetition well before.
        let max = ids.len() * 4 + 16;
        let result = (|| -> Result<()> {
            let encoded = self.model.encode(&input, None)?;
            for _ in 0..max {
                let dec = Tensor::new(&[*out.last().unwrap()], &self.device)?.unsqueeze(0)?;
                let logits = self.model.decode(&dec, &encoded, None)?.squeeze(0)?;
                let next = logits.argmax(D::Minus1)?.to_scalar::<u32>()?;
                if next as usize == self.config.eos_token_id || looping(&out) {
                    break;
                }
                out.push(next);
            }
            Ok(())
        })();
        self.model.clear_kv_cache();
        result?;
        let text = self.tokenizer.decode(&out[1..], true).map_err(|e| anyhow!("{e}"))?;
        Ok(text.trim().to_string())
    }
}

/// True if the output ends in the same few tokens repeated three times (greedy decoding stuck).
fn looping(out: &[u32]) -> bool {
    (1..=6).any(|n| {
        out.len() >= n * 3 && {
            let t = &out[out.len() - n..];
            t == &out[out.len() - 2 * n..out.len() - n] && t == &out[out.len() - 3 * n..out.len() - 2 * n]
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_loops() {
        assert!(looping(&[0, 5, 7, 5, 7, 5, 7]));
        assert!(looping(&[0, 9, 9, 9]));
        assert!(!looping(&[0, 1, 2, 3, 4, 5]));
    }

    #[test]
    fn config_parses() {
        let c: t5::Config = serde_json::from_str(CONFIG).unwrap();
        assert_eq!(c.eos_token_id, 2);
    }
}
