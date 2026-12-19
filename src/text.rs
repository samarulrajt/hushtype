//! Turns raw speech-recognition output into the text that gets typed.

/// A user-defined fix, e.g. "hush type" -> "Hushtype". Matched case-insensitively on word boundaries.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, PartialEq)]
pub struct Replacement {
    pub from: String,
    pub to: String,
}

/// Clean up a transcript: drop non-speech tags, apply spoken commands and replacements.
pub fn finish(raw: &str, replacements: &[Replacement]) -> String {
    finish_with_vocabulary(raw, replacements, &[])
}

/// Like [`finish`], and also restores the exact spelling and casing of vocabulary terms
/// (e.g. "priya" -> "Priya", "kubernetes" -> "Kubernetes").
pub fn finish_with_vocabulary(raw: &str, replacements: &[Replacement], vocabulary: &[String]) -> String {
    let mut s = strip_tags(raw);
    s = collapse_spaces(&s);
    s = drop_repeats(&s);
    s = remove_fillers(&s);
    s = apply_commands(&s);
    for r in replacements {
        s = replace_words(&s, &r.from, &r.to);
    }
    for v in vocabulary {
        s = replace_words(&s, v, v.trim());
    }
    tidy(&s)
}

/// Whisper sometimes loops on one sentence ("I am not a person. I am not a person. …").
/// Keep the first of any run of identical sentences.
fn drop_repeats(s: &str) -> String {
    let mut out: Vec<&str> = Vec::new();
    let mut start = 0;
    let norm = |x: &str| x.trim().trim_end_matches(['.', '!', '?', '।']).to_lowercase();
    for (i, c) in s.char_indices() {
        if matches!(c, '.' | '!' | '?' | '।') {
            let end = i + c.len_utf8();
            let sent = &s[start..end];
            if out.last().is_none_or(|p| norm(p) != norm(sent)) || norm(sent).is_empty() {
                out.push(sent);
            }
            start = end;
        }
    }
    let rest = &s[start..];
    if !rest.trim().is_empty() && out.last().is_none_or(|p| norm(p) != norm(rest)) {
        out.push(rest);
    }
    out.concat().trim().to_string()
}

const FILLERS: &[&str] = &["um", "umm", "uh", "uhh", "uhm", "erm", "er", "hmm", "mm", "u.m"];

/// Drop hesitation words, keeping any sentence-ending punctuation they carried.
fn remove_fillers(s: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut capitalize_next = false;
    for tok in s.split(' ') {
        let core = tok.trim_end_matches(['.', ',', '?', '!', '…']).to_lowercase();
        if FILLERS.contains(&core.as_str()) {
            let tail = &tok[tok.trim_end_matches(['.', ',', '?', '!', '…']).len()..];
            if tail.contains(['.', '?', '!']) {
                match out.last_mut() {
                    Some(prev) if !prev.ends_with(['.', '?', '!']) => {
                        let trimmed = prev.trim_end_matches(',').to_string();
                        *prev = trimmed + &tail.replace(',', "");
                    }
                    _ => {}
                }
            } else if let Some(prev) = out.last_mut() {
                // "should, uh, ship" -> "should ship": the commas were the hesitation.
                if prev.ends_with(',') {
                    prev.pop();
                }
            }
            if out.is_empty() || out.last().is_some_and(|p| p.ends_with(['.', '?', '!'])) {
                capitalize_next = true;
            }
            continue;
        }
        if capitalize_next {
            out.push(capitalize_first(tok));
            capitalize_next = false;
        } else {
            out.push(tok.to_string());
        }
    }
    out.join(" ")
}

/// Remove "[BLANK_AUDIO]", "(music)", "[ Silence ]" and similar annotations.
fn strip_tags(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut depth = 0usize;
    let mut closer = ' ';
    for c in s.chars() {
        match (depth, c) {
            (0, '[') => {
                depth = 1;
                closer = ']';
            }
            (1, c) if c == closer => depth = 0,
            (1, _) => {}
            _ => out.push(c),
        }
    }
    let mut cleaned = out;
    for tag in ["(music)", "(Music)", "(MUSIC)", "(silence)", "(Silence)", "(applause)", "(laughs)", "*music*", "(upbeat music)", "(inaudible)", "(sighs)", "(coughs)"] {
        cleaned = cleaned.replace(tag, " ");
    }
    cleaned
}

fn collapse_spaces(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Spoken commands. Whisper usually renders them with its own punctuation ("New line."),
/// so the punctuation right around the command is swallowed.
const COMMANDS: &[(&str, &str)] = &[
    ("new paragraph", "\n\n"),
    ("new line", "\n"),
    ("next line", "\n"),
];

fn apply_commands(s: &str) -> String {
    let mut out = s.to_string();
    for (phrase, insert) in COMMANDS {
        loop {
            let lower = out.to_lowercase();
            let Some(pos) = find_word(&lower, phrase) else { break };
            let end = pos + phrase.len();
            // Swallow punctuation/space before and after the command.
            let before = out[..pos].trim_end_matches(' ');
            let after = out[end..].trim_start_matches(['.', ',', '!', '?', ';', ':', ' ']);
            let after = capitalize_first(after);
            out = format!("{before}{insert}{after}");
        }
    }
    out
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '\''
}

/// Find `needle` in `hay` (both lowercase) at word boundaries.
fn find_word(hay: &str, needle: &str) -> Option<usize> {
    let mut start = 0;
    while let Some(i) = hay[start..].find(needle) {
        let pos = start + i;
        let end = pos + needle.len();
        let ok_before = hay[..pos].chars().next_back().is_none_or(|c| !is_word_char(c));
        let ok_after = hay[end..].chars().next().is_none_or(|c| !is_word_char(c));
        if ok_before && ok_after {
            return Some(pos);
        }
        start = pos + needle.len().max(1);
        while !hay.is_char_boundary(start) {
            start += 1;
        }
    }
    None
}

fn replace_words(s: &str, from: &str, to: &str) -> String {
    let from_l = from.trim().to_lowercase();
    if from_l.is_empty() {
        return s.to_string();
    }
    let mut out = String::new();
    let mut rest = s;
    loop {
        // Lowercasing can change byte lengths for some scripts; only use the fast path when it doesn't.
        let lower = rest.to_lowercase();
        if lower.len() != rest.len() {
            out.push_str(rest);
            return out;
        }
        match find_word(&lower, &from_l) {
            Some(pos) => {
                out.push_str(&rest[..pos]);
                out.push_str(to);
                rest = &rest[pos + from_l.len()..];
            }
            None => {
                out.push_str(rest);
                return out;
            }
        }
    }
}

fn capitalize_first(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}

/// Fix spaces around newlines and before punctuation.
fn tidy(s: &str) -> String {
    let lines: Vec<String> = s.split('\n').map(|l| l.trim().to_string()).collect();
    let mut out = lines.join("\n");
    for p in [" .", " ,", " ?", " !", " ;", " :"] {
        out = out.replace(p, &p[1..]);
    }
    out.trim_matches(' ').to_string()
}

/// Whisper's well-known outputs on silence or noise. Only discarded when the audio was quiet.
/// Tidy a live-subtitle line: drop sound descriptions like "(dramatic music)" or "*beeping*"
/// and dialogue dashes, keeping only what is said.
pub fn subtitle_clean(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut depth = 0usize;
    for c in s.chars() {
        match c {
            '(' | '[' => depth += 1,
            ')' | ']' if depth > 0 => depth -= 1,
            '♪' | '♫' | '*' => {}
            _ if depth == 0 => out.push(c),
            _ => {}
        }
    }
    let joined = out.split(" - ").collect::<Vec<_>>().join(" ");
    let t = joined.trim().trim_start_matches(['-', ' ']).trim();
    t.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Lines Whisper produces for music, effects or silence in live subtitles rather than speech.
pub fn is_subtitle_noise(s: &str) -> bool {
    let letters = s.chars().filter(|c| c.is_alphanumeric()).count();
    letters < 2 || is_silence_hallucination(s) || {
        let t = s.to_lowercase();
        ["subtitles by", "subscribe", "amara.org", "thanks for watching"].iter().any(|p| t.contains(p))
    }
}

pub fn is_silence_hallucination(s: &str) -> bool {
    let t = s.trim().trim_end_matches(['.', '!']).to_lowercase();
    t.is_empty()
        || matches!(
            t.as_str(),
            "you" | "thank you" | "thanks for watching" | "thank you for watching" | "bye" | "so" | "okay"
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subtitle_lines_cleaned() {
        assert_eq!(subtitle_clean("(dramatic music)"), "");
        assert_eq!(subtitle_clean("(thunder rumbling) Shouldn't you be down there?"), "Shouldn't you be down there?");
        assert_eq!(subtitle_clean("- You jerk, Tom. - Look, Celia."), "You jerk, Tom. Look, Celia.");
        assert_eq!(subtitle_clean("♪ la la ♪"), "la la");
    }

    #[test]
    fn repeated_sentences_dropped() {
        assert_eq!(drop_repeats("Hello, how are you? I am not a person. I am not a person. I am not a person."),
                   "Hello, how are you? I am not a person.");
        assert_eq!(drop_repeats("Go. Go now. Go."), "Go. Go now. Go.");
        assert_eq!(drop_repeats("வணக்கம். வணக்கம். நன்றி"), "வணக்கம். நன்றி");
    }

    #[test]
    fn strips_tags_and_spaces() {
        assert_eq!(finish(" [BLANK_AUDIO]  Hello   world. ", &[]), "Hello world.");
        assert_eq!(finish("(music) Hi there", &[]), "Hi there");
    }

    #[test]
    fn spoken_commands() {
        assert_eq!(finish("Dear Sam, new line. Thanks for the update.", &[]), "Dear Sam,\nThanks for the update.");
        assert_eq!(finish("First point. New paragraph. second point.", &[]), "First point.\n\nSecond point.");
        // "newline" inside another word is not a command
        assert_eq!(finish("The renewal line is long.", &[]), "The renewal line is long.");
    }

    #[test]
    fn replacements_on_word_boundaries() {
        let r = vec![Replacement { from: "hush type".into(), to: "Hushtype".into() }];
        assert_eq!(finish("I use Hush Type daily.", &r), "I use Hushtype daily.");
        let r = vec![Replacement { from: "cat".into(), to: "dog".into() }];
        assert_eq!(finish("concatenate the cat", &r), "concatenate the dog");
    }

    #[test]
    fn fillers_removed() {
        assert_eq!(finish("Um, so we should, uh, ship it.", &[]), "So we should ship it.");
        assert_eq!(finish("U.M.", &[]), "");
        assert_eq!(finish("I agree, um. Next item.", &[]), "I agree. Next item.");
        assert_eq!(finish("The drummer hummed.", &[]), "The drummer hummed.");
    }

    #[test]
    fn vocabulary_casing() {
        let v = vec!["Priya".to_string(), "Kubernetes".to_string()];
        assert_eq!(finish_with_vocabulary("He priya, deploy to kubernetes.", &[], &v), "He Priya, deploy to Kubernetes.");
    }

    #[test]
    fn hallucinations() {
        assert!(is_silence_hallucination(" Thank you."));
        assert!(is_silence_hallucination(""));
        assert!(!is_silence_hallucination("Thank you for the report."));
    }
}
