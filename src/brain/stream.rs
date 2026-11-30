//! Streaming German sentence boundary splitter and Gemini multimodal audio stream parser.

use serde_json::Value;

/// Buffers streaming LLM text deltas and emits complete German sentences as early as possible
/// so Pocket TTS can start speaking sentence 1 while the LLM is still generating sentences 2+.
pub struct SentenceSplitter {
    buf: String,
}

const ABBREVIATIONS: &[&str] = &[
    "z.b.", "bzw.", "ca.", "usw.", "dr.", "prof.", "mr.", "mrs.", "ms.", "nr.", "st.", "d.h.",
    "evtl.", "inkl.", "max.", "min.", "vgl.", "etc.",
];

impl SentenceSplitter {
    pub fn new() -> Self {
        Self { buf: String::new() }
    }

    pub fn push(&mut self, delta: &str) -> Vec<String> {
        if delta.is_empty() {
            return Vec::new();
        }
        self.buf.push_str(delta);
        self.drain_ready()
    }

    pub fn flush(&mut self) -> Option<String> {
        let rem = self.buf.trim().to_string();
        self.buf.clear();
        if rem.is_empty() { None } else { Some(rem) }
    }

    fn drain_ready(&mut self) -> Vec<String> {
        let mut ready = Vec::new();
        loop {
            let Some(split_at) = find_sentence_boundary(&self.buf) else {
                break;
            };
            let head = self.buf[..split_at].trim().to_string();
            let rest = self.buf[split_at..].trim_start().to_string();
            self.buf = rest;
            if !head.is_empty() {
                ready.push(head);
            }
        }
        ready
    }
}

fn find_sentence_boundary(text: &str) -> Option<usize> {
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    for idx in 0..chars.len() {
        let (byte_pos, ch) = chars[idx];
        if !matches!(ch, '.' | '!' | '?' | '…') {
            continue;
        }
        if ch == '.' && idx + 1 < chars.len() && chars[idx + 1].1 == '.' {
            continue;
        }
        let mut end_idx = idx + 1;
        while end_idx < chars.len()
            && matches!(chars[end_idx].1, '"' | '\'' | '”' | '’' | ')' | ']' | '»')
        {
            end_idx += 1;
        }
        if end_idx >= chars.len() || !chars[end_idx].1.is_whitespace() {
            continue;
        }

        let end_byte = chars[end_idx].0;
        let candidate = text[..end_byte].trim();
        if candidate.chars().count() < 10 {
            continue;
        }
        if ch == '.' {
            let last_word = candidate
                .split_whitespace()
                .last()
                .unwrap_or("")
                .trim_matches(|c: char| matches!(c, '"' | '\'' | '(' | '„' | '“'))
                .to_lowercase();
            if ABBREVIATIONS.contains(&last_word.as_str()) {
                continue;
            }
            if last_word.ends_with('.')
                && last_word.len() > 1
                && last_word[..last_word.len() - 1]
                    .chars()
                    .all(|c| c.is_ascii_digit())
            {
                continue;
            }
            if byte_pos > 0 && idx > 0 && chars[idx - 1].1.is_ascii_digit() {
                let mut next_non_ws = end_idx;
                while next_non_ws < chars.len() && chars[next_non_ws].1.is_whitespace() {
                    next_non_ws += 1;
                }
                if next_non_ws < chars.len() && chars[next_non_ws].1.is_ascii_digit() {
                    continue;
                }
            }
        }
        return Some(end_byte);
    }
    None
}

/// Streaming parser for Gemini multimodal `ask_audio` format:
///   TRANSCRIPT: <what pilot said>
///   SPEECH: <live streamed reply>
pub(super) struct AudioStreamParser {
    raw_head: String,
    in_speech: bool,
    transcript: String,
    speech_accum: String,
    splitter: SentenceSplitter,
}

impl AudioStreamParser {
    pub(super) fn new() -> Self {
        Self {
            raw_head: String::new(),
            in_speech: false,
            transcript: String::new(),
            speech_accum: String::new(),
            splitter: SentenceSplitter::new(),
        }
    }

    pub(super) fn push(&mut self, delta: &str) -> Vec<String> {
        if self.in_speech {
            self.speech_accum.push_str(delta);
            return self.splitter.push(delta);
        }

        self.raw_head.push_str(delta);
        let upper = self.raw_head.to_uppercase();
        if let Some(pos) = upper.find("SPEECH:") {
            let before = &self.raw_head[..pos];
            self.transcript = extract_transcript_line(before);
            let after_marker = self.raw_head[pos + "SPEECH:".len()..]
                .trim_start_matches([' ', '\t'])
                .to_string();
            self.in_speech = true;
            self.raw_head.clear();
            if !after_marker.is_empty() {
                self.speech_accum.push_str(&after_marker);
                return self.splitter.push(&after_marker);
            }
            return Vec::new();
        }

        if self.raw_head.len() > 80 && !upper.trim_start().starts_with("TRANSCRIPT") {
            let text = std::mem::take(&mut self.raw_head);
            self.in_speech = true;
            self.speech_accum.push_str(&text);
            return self.splitter.push(&text);
        }

        Vec::new()
    }

    pub(super) fn finish(mut self) -> (String, String, Option<String>) {
        if !self.in_speech {
            let trimmed = self.raw_head.trim().to_string();
            if let Ok(v) = serde_json::from_str::<Value>(&trimmed) {
                let speech = v["speech"].as_str().unwrap_or("").trim().to_string();
                let transcript = v["transcript"].as_str().unwrap_or("").trim().to_string();
                if !speech.is_empty() {
                    return (transcript, speech.clone(), Some(speech));
                }
            }
            let fallback = trimmed
                .strip_prefix("TRANSCRIPT:")
                .or_else(|| trimmed.strip_prefix("SPEECH:"))
                .unwrap_or(&trimmed)
                .trim()
                .to_string();
            let last_sent = if fallback.is_empty() {
                None
            } else {
                Some(fallback.clone())
            };
            return (String::new(), fallback, last_sent);
        }
        let tail = self.splitter.flush();
        (
            self.transcript.trim().to_string(),
            self.speech_accum.trim().to_string(),
            tail,
        )
    }
}

fn extract_transcript_line(header: &str) -> String {
    for line in header.lines() {
        let trimmed = line.trim();
        let up = trimmed.to_uppercase();
        if up.starts_with("TRANSCRIPT:") {
            return trimmed["TRANSCRIPT:".len()..].trim().to_string();
        }
    }
    header.trim().to_string()
}
