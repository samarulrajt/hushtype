//! Turn formal, written-style translations into the everyday spoken language people use with
//! friends and neighbours. The translator writes formal Tamil ("நீங்கள் எங்கே இருந்தீர்கள்?");
//! people say "நீங்க எங்க இருந்தீங்க?". Spoken Tamil differs mostly in regular word endings and
//! a set of common words, so rules get most of the way.

/// `text` in language `lang`, rewritten in spoken style (unchanged for languages without rules).
pub fn spoken(lang: &str, text: &str) -> String {
    match lang {
        "ta" => tamil(text),
        _ => text.to_string(),
    }
}

/// Whole words: formal → spoken.
const TA_WORDS: &[(&str, &str)] = &[
    ("நீங்கள்", "நீங்க"),
    ("நாங்கள்", "நாங்க"),
    ("அவர்கள்", "அவங்க"),
    ("இவர்கள்", "இவங்க"),
    ("எங்கே", "எங்க"),
    ("இங்கே", "இங்க"),
    ("அங்கே", "அங்க"),
    ("இல்லை", "இல்ல"),
    ("உள்ளது", "இருக்கு"),
    ("உள்ளன", "இருக்கு"),
    ("மிகவும்", "ரொம்ப"),
    ("மிக", "ரொம்ப"),
    ("இப்போது", "இப்போ"),
    ("அப்போது", "அப்போ"),
    ("எப்போது", "எப்போ"),
    ("இன்று", "இன்னைக்கு"),
    ("நாளை", "நாளைக்கு"),
    ("நேற்று", "நேத்து"),
    ("இரவு", "ராத்திரி"),
    ("அதை", "அத"),
    ("இதை", "இத"),
    ("எதை", "எத"),
    ("உன்னை", "உன்ன"),
    ("அவனை", "அவன"),
    ("அவளை", "அவள"),
    ("அவரை", "அவர"),
    ("நம்மை", "நம்மள"),
    ("என்னை", "என்ன"),
    ("பற்றி", "பத்தி"),
    ("ஆம்", "ஆமா"),
    ("ஆனால்", "ஆனா"),
    ("அதனால்", "அதனால"),
    ("ஏனெனில்", "ஏன்னா"),
    ("உண்மையில்", "உண்மையா"),
    ("தெரிகிறது", "தெரியுது"),
    ("வேண்டாம்", "வேணாம்"),
    ("எல்லாவற்றையும்", "எல்லாத்தையும்"),
    ("என்னுடன்", "என்கூட"),
    ("உன்னுடன்", "உன்கூட"),
    ("செல்", "போ"),
    ("செல்ல", "போக"),
    ("சென்று", "போய்"),
];

/// Pieces inside a word, applied in order.
const TA_PARTS: &[(&str, &str)] = &[
    ("செய்கிற", "பண்ற"),       // செய்கிறேன் → பண்றேன்
    ("செய்ய", "பண்ண"),
    ("செய்து", "பண்ணி"),
    ("செய்த", "பண்ண"),         // செய்தேன் → பண்ணேன்
    ("செல்கிற", "போகிற"),     // செல்கிறேன் → போறேன்
    ("சென்ற", "போன"),         // சென்றேன் → போனேன்
    ("வதற்கு", "றதுக்கு"),     // போவதற்கு → போறதுக்கு
    ("தற்கு", "துக்கு"),       // அதற்கு → அதுக்கு
    ("ிற்கு", "ுக்கு"),        // வீட்டிற்கு → வீட்டுக்கு
    ("கொண்டிரு", "கிட்டிரு"), // செய்துகொண்டிருக்கிறேன் → செய்துகிட்டிருக்கேன்
    ("ருக்கிறது", "ருக்கு"),   // இருக்கிறது → இருக்கு
    ("ருக்கிறாய்", "ருக்க"),
    ("ருக்கிற", "ருக்க"),      // இருக்கிறேன் → இருக்கேன்
    ("ுகிறது", "ுது"),         // வருகிறது → வருது
    ("க்கிறது", "க்குது"),     // நடக்கிறது → நடக்குது
    ("ருகிற", "ர்ற"),          // வருகிறேன் → வர்றேன்
    ("வில்லை", "ல"),           // தெரியவில்லை → தெரியல
    ("ுடைய", "ோட"),           // உன்னுடைய → உன்னோட
    ("வேண்டும", "வேணும"),      // வேண்டும் → வேணும்
];

/// Word endings: formal → spoken.
const TA_ENDINGS: &[(&str, &str)] = &[
    ("ீர்கள்", "ீங்க"),  // இருந்தீர்கள் → இருந்தீங்க
    ("ார்கள்", "ாங்க"),  // வந்தார்கள் → வந்தாங்க
    ("ங்கள்", "ங்க"),    // சொல்லுங்கள் → சொல்லுங்க
    ("றாய்", "ற"),
    ("றாயா", "றியா"),    // வர்றாயா → வர்றியா       // போகிறாய் → போற
    ("க்கிறாய்", "க்கிற"),
    ("னாள்", "னா"),      // போனாள் → போனா
    ("ந்தாள்", "ந்தா"),
    ("ட்டாள்", "ட்டா"),
    ("றாள்", "றா"),
    ("ந்தால்", "ந்தா"),  // வந்தால் → வந்தா
    ("னால்", "னா"),
    ("ட்டால்", "ட்டா"),
    ("த்தால்", "த்தா"),
    ("ுடன்", "்கூட"),    // அவனுடன் → அவன்கூட
];

/// Sentence-final "it happened" forms: வந்தது → வந்துச்சு.
const TA_FINAL: &[(&str, &str)] = &[("ந்தது", "ந்துச்சு"), ("த்தது", "த்துச்சு"), ("ட்டது", "ட்டுச்சு")];

const PULLI: char = '\u{0BCD}'; // ் : consonant without vowel

fn is_ta_consonant(c: char) -> bool {
    ('\u{0B95}'..='\u{0BB9}').contains(&c)
}

/// Present tense "கிற" becomes "ற" (போகிறேன் → போறேன், சொல்கிறேன் → சொல்றேன்); doubled
/// "க்கிற" stays (நினைக்கிறேன்).
fn present_tense(w: &str) -> String {
    let mut out = String::new();
    let mut rest = w;
    while let Some(i) = rest.find("கிற") {
        let before = &rest[..i];
        out.push_str(before);
        if !out.is_empty() && !out.ends_with("க்") {
            out.push('ற');
        } else {
            out.push_str("கிற");
        }
        rest = &rest[i + "கிற".len()..];
    }
    out.push_str(rest);
    out
}

fn tamil_word(w: &str, sentence_end: bool) -> String {
    if let Some((_, s)) = TA_WORDS.iter().find(|(f, _)| *f == w) {
        return s.to_string();
    }
    let mut w = w.to_string();
    for (f, t) in TA_PARTS {
        w = w.replace(f, t);
    }
    w = present_tense(&w);
    for (f, t) in TA_ENDINGS {
        if let Some(stem) = w.strip_suffix(f) {
            w = format!("{stem}{t}");
            break;
        }
    }
    if sentence_end {
        for (f, t) in TA_FINAL {
            if let Some(stem) = w.strip_suffix(f) {
                w = format!("{stem}{t}");
                break;
            }
        }
    }
    w
}

/// Split "“வந்தது?”" into ("“", "வந்தது", "?”").
fn split_punct(w: &str) -> (&str, &str, &str) {
    let is_word = |c: char| c.is_alphanumeric() || ('\u{0B80}'..='\u{0BFF}').contains(&c);
    let start = w.find(is_word).unwrap_or(w.len());
    let end = w.rfind(is_word).map(|i| i + w[i..].chars().next().unwrap().len_utf8()).unwrap_or(start);
    (&w[..start], &w[start..end.max(start)], &w[end.max(start)..])
}

/// Some vowel signs can be written as one character or two (ொ = ெ + ா); use the single form
/// so the word lists match.
fn compose(text: &str) -> String {
    text.replace("\u{0BC6}\u{0BBE}", "\u{0BCA}").replace("\u{0BC7}\u{0BBE}", "\u{0BCB}").replace("\u{0BC6}\u{0BD7}", "\u{0BCC}")
}

fn tamil(text: &str) -> String {
    let text = compose(text);
    let words: Vec<&str> = text.split_whitespace().collect();
    // (leading punctuation, word, trailing punctuation)
    let mut out: Vec<(String, String, String)> = Vec::new();
    for (i, w) in words.iter().enumerate() {
        let (lead, core, trail) = split_punct(w);
        let end = i + 1 == words.len() || trail.contains(['.', '!', '?']);
        let core = tamil_word(core, end);
        if let Some(prev) = out.last_mut().filter(|p| p.2.is_empty() && !p.1.is_empty() && lead.is_empty()) {
            // "போக வேணும்" → "போகணும்": after an infinitive, "must" joins the verb.
            if let Some(rest) = core.strip_prefix("வே").filter(|r| r.starts_with("ணும")) {
                if prev.1.chars().last().is_some_and(is_ta_consonant) {
                    prev.1.push_str(rest);
                    prev.2 = trail.to_string();
                    continue;
                }
            }
            // "வேணும் என்று" → "வேணும்னு": "that/saying" joins the word before it.
            if core == "என்று" {
                prev.1.push_str(if prev.1.ends_with(PULLI) { "னு" } else { "ன்னு" });
                prev.2 = trail.to_string();
                continue;
            }
        }
        out.push((lead.to_string(), core, trail.to_string()));
    }
    out.into_iter().map(|(a, b, c)| format!("{a}{b}{c}")).collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::spoken;

    #[test]
    fn tamil_everyday_speech() {
        let cases = [
            ("நீங்கள் நேற்று இரவு எங்கே இருந்தீர்கள்?", "நீங்க நேத்து ராத்திரி எங்க இருந்தீங்க?"),
            ("நான் வீட்டுக்கு போகிறேன்.", "நான் வீட்டுக்கு போறேன்."),
            ("நாம் போக வேண்டும்.", "நாம் போகணும்."),
            ("நீங்கள் அதிகம் வேண்டும் என்று நினைக்கிறேன்.", "நீங்க அதிகம் வேணும்னு நினைக்கிறேன்."),
            ("எனக்கு தெரியவில்லை.", "எனக்கு தெரியல."),
            ("அவர்கள் வந்தார்கள்.", "அவங்க வந்தாங்க."),
            ("இது மிகவும் விசித்திரமாக இருக்கிறது", "இது ரொம்ப விசித்திரமாக இருக்கு"),
            ("நான் இங்கே இருக்கிறேன்!", "நான் இங்க இருக்கேன்!"),
            ("அவன் வருகிறான்.", "அவன் வர்றான்."),
            ("என்ன நடந்தது?", "என்ன நடந்துச்சு?"),
            ("- உன்னுடைய பெயர் என்ன?", "- உன்னோட பெயர் என்ன?"),
            ("நான் அவனுடன் பேசிக்கொண்டிருக்கிறேன்.", "நான் அவன்கூட பேசிக்கிட்டிருக்கேன்."),
            ("நான் இப்போது வீட்டிற்கு செல்கிறேன்.", "நான் இப்போ வீட்டுக்கு போறேன்."),
            ("நான் இப்ப\u{0BC7}\u{0BBE}து", "நான் இப்போ"), // vowel sign written as two characters
            ("நீ என்னுடன் வருகிறாயா?", "நீ என்கூட வர்றியா?"),
            ("அவள் சொல்கிறாள்.", "அவள் சொல்றா."),
            ("அதற்கு போவதற்கு நேரம் இல்லை.", "அதுக்கு போறதுக்கு நேரம் இல்ல."),
            ("நாங்கள் சென்றோம்.", "நாங்க போனோம்."),
            ("நீ இங்கே என்ன செய்கிறாய்?", "நீ இங்க என்ன பண்ற?"),
            ("நான் அதை செய்தேன்.", "நான் அத பண்ணேன்."),
            ("அவள் எல்லாவற்றையும் சொன்னாள்.", "அவள் எல்லாத்தையும் சொன்னா."),
        ];
        for (formal, want) in cases {
            assert_eq!(spoken("ta", formal), want, "from {formal}");
        }
    }

    #[test]
    fn other_languages_unchanged() {
        assert_eq!(spoken("hi", "आप कहाँ थे?"), "आप कहाँ थे?");
    }
}
