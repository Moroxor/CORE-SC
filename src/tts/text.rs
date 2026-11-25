//! Sentence chunking & text preparation for Kyutai Pocket TTS (MIT, adapted from kyutai-labs/pocket-tts).

use anyhow::{Result, bail};
use std::collections::{BTreeMap, HashSet};

pub trait TextTokenizer {
    fn encode(&self, text: &str) -> Result<Vec<u32>>;
    fn decode(&self, tokens: &[u32]) -> Result<String>;
}

impl TextTokenizer for super::tokenizer::Tokenizer {
    fn encode(&self, text: &str) -> Result<Vec<u32>> {
        super::tokenizer::Tokenizer::encode(self, text)
    }

    fn decode(&self, tokens: &[u32]) -> Result<String> {
        super::tokenizer::Tokenizer::decode(self, tokens)
    }
}

#[derive(Debug, Clone)]
pub struct TextOptions {
    pub pad_with_spaces_for_short_inputs: bool,
    pub remove_semicolons: bool,
    pub append_terminal_punctuation: bool,
    pub capitalize_first_letter: bool,
    pub replace_characters: BTreeMap<char, String>,
}

impl TextOptions {
    pub fn from_config(config: &super::config::Config) -> Self {
        let replace_characters = config
            .replace_characters
            .iter()
            .filter_map(|(key, value)| {
                key.chars()
                    .next()
                    .map(|ch| (ch, value.clone().unwrap_or_default()))
            })
            .collect();
        Self {
            pad_with_spaces_for_short_inputs: config.pad_with_spaces_for_short_inputs,
            remove_semicolons: config.remove_semicolons,
            append_terminal_punctuation: config.append_terminal_punctuation,
            capitalize_first_letter: config.capitalize_first_letter,
            replace_characters,
        }
    }
}

fn collapse_whitespace(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn drop_punctuation_after_sentence_end(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        out.push(c);
        i += 1;
        if matches!(c, '.' | '!' | '?' | '\u{2026}') {
            let mut j = i;
            while j < chars.len() && chars[j].is_whitespace() {
                j += 1;
            }
            if j < chars.len() && matches!(chars[j], ',' | ';' | ':') {
                i = j + 1;
            }
        }
    }
    out
}

const TERMINAL_PUNCTUATION: &str = ".!?\u{2026}";
const WEAK_PUNCTUATION: &str = ",;:-\u{2013}\u{2014}";
const CLOSERS: &str = "\"'\u{201d}\u{2019})]\u{bb}";
const OPENERS: &str = "\"'\u{201c}\u{2018}([\u{ab}";

fn ensure_terminal_punctuation(text: &str) -> String {
    let core = text.trim_end_matches(|c| CLOSERS.contains(c) || c == ' ');
    let closers = text[core.len()..].trim();
    match core.chars().last() {
        None => text.to_string(),
        Some(last) if TERMINAL_PUNCTUATION.contains(last) => text.to_string(),
        Some(last) if WEAK_PUNCTUATION.contains(last) => {
            let core = core.trim_end_matches(|c| WEAK_PUNCTUATION.contains(c) || c == ' ');
            format!("{core}.{closers}")
        }
        Some(_) => format!("{text}."),
    }
}

pub fn prepare_text_prompt(text: &str, options: &TextOptions) -> Result<(String, usize)> {
    let mut text = text.trim().to_string();
    if !options.replace_characters.is_empty() {
        let translated: String = text
            .chars()
            .map(|c| match options.replace_characters.get(&c) {
                Some(replacement) => replacement.clone(),
                None => c.to_string(),
            })
            .collect();
        text = drop_punctuation_after_sentence_end(&collapse_whitespace(&translated));
    }
    if text.is_empty() {
        bail!("Text prompt cannot be empty")
    }
    text = text.replace(['\n', '\r'], " ").replace("  ", " ");
    if options.remove_semicolons {
        text = text.replace(';', ",");
    }
    let number_of_words = text.split_whitespace().count();
    let frames_after_eos_guess = if number_of_words <= 4 { 3 } else { 1 };

    if options.capitalize_first_letter {
        let start = text.len() - text.trim_start_matches(|c| OPENERS.contains(c)).len();
        let (openers, rest) = text.split_at(start);
        let mut chars = rest.chars();
        if let Some(first) = chars.next()
            && !first.is_uppercase()
        {
            text = format!("{openers}{}{}", first.to_uppercase(), chars.as_str());
        }
    }

    if options.append_terminal_punctuation {
        text = ensure_terminal_punctuation(&text);
    }

    if options.pad_with_spaces_for_short_inputs && text.split_whitespace().count() < 5 {
        text = format!("{}{text}", " ".repeat(8));
    }

    Ok((text, frames_after_eos_guess))
}

const TITLES: [&str; 11] = [
    "Mr.", "Mrs.", "Ms.", "Dr.", "Prof.", "Rev.", "vs.", "e.g.", "i.e.", "z.B.", "bzw.",
];

fn is_inner_punctuation(
    tokens: &[u32],
    segment_start_idx: usize,
    tokenizer: &dyn TextTokenizer,
) -> Result<bool> {
    let after: Vec<char> = tokenizer
        .decode(&tokens[segment_start_idx - 1..=segment_start_idx])?
        .chars()
        .collect();
    if after.len() >= 2 && after[1].is_alphanumeric() {
        return Ok(true);
    }
    let window_start = segment_start_idx.saturating_sub(6);
    let window = tokenizer.decode(&tokens[window_start..segment_start_idx])?;
    let words: Vec<&str> = window.split_whitespace().collect();
    Ok(words
        .last()
        .is_some_and(|w| TITLES.contains(w) && (words.len() > 1 || window_start == 0)))
}

fn ends_with_decimal_number(text: &str) -> bool {
    let core = text.trim_end_matches(|c: char| !(c.is_alphanumeric() || c == '_'));
    let decimals = core.trim_end_matches(|c: char| c.is_numeric());
    let mut rest = decimals.chars().rev();
    decimals.len() < core.len()
        && matches!(rest.next(), Some('.' | ','))
        && rest.next().is_some_and(char::is_numeric)
}

const MAX_CLOSER_TOKENS: usize = 8;

fn skip_closers(
    tokens: &[u32],
    segment_start_idx: usize,
    tokenizer: &dyn TextTokenizer,
) -> Result<usize> {
    let punctuation = tokenizer.decode(&tokens[segment_start_idx - 1..segment_start_idx])?;
    let mut start = segment_start_idx;
    let stop = tokens.len().min(segment_start_idx + MAX_CLOSER_TOKENS);
    for end in segment_start_idx + 1..=stop {
        let Ok(window) = tokenizer.decode(&tokens[segment_start_idx - 1..end]) else {
            continue;
        };
        let after = window.get(punctuation.len()..).unwrap_or("");
        if after.is_empty()
            || after
                .chars()
                .any(|c| !(CLOSERS.contains(c) || c == '\u{fffd}'))
        {
            break;
        }
        if !after.contains('\u{fffd}') {
            start = end;
        }
    }
    Ok(start)
}

fn find_boundary_indices(
    tokens: &[u32],
    boundary_tokens: &[u32],
    inner_tokenizer: Option<&dyn TextTokenizer>,
) -> Result<Vec<usize>> {
    let boundary_set: HashSet<u32> = boundary_tokens.iter().copied().collect();
    let mut indices = vec![0];
    let mut previous_was_boundary = false;
    for (idx, token) in tokens.iter().enumerate() {
        if boundary_set.contains(token) {
            previous_was_boundary = true;
            continue;
        }
        if previous_was_boundary {
            let is_inner = match inner_tokenizer {
                Some(tokenizer) => is_inner_punctuation(tokens, idx, tokenizer)?,
                None => false,
            };
            if !is_inner {
                let start = match inner_tokenizer {
                    Some(tokenizer) => skip_closers(tokens, idx, tokenizer)?,
                    None => idx,
                };
                if start < tokens.len() {
                    indices.push(start);
                }
            }
        }
        previous_was_boundary = false;
    }
    indices.push(tokens.len());
    Ok(indices)
}

fn segments_from_boundaries(
    tokens: &[u32],
    boundaries: &[usize],
    tokenizer: &dyn TextTokenizer,
) -> Result<Vec<(usize, String)>> {
    boundaries
        .windows(2)
        .map(|w| Ok((w[1] - w[0], tokenizer.decode(&tokens[w[0]..w[1]])?)))
        .collect()
}

fn marker_tokens(tokenizer: &dyn TextTokenizer, text: &str) -> Result<Vec<u32>> {
    Ok(tokenizer.encode(text)?.into_iter().skip(1).collect())
}

pub fn split_into_best_sentences(
    tokenizer: &dyn TextTokenizer,
    text_to_generate: &str,
    max_tokens: usize,
    options: &TextOptions,
) -> Result<Vec<String>> {
    let (text, _) = prepare_text_prompt(text_to_generate, options)?;
    let text = text.trim();
    let tokens = tokenizer.encode(text)?;

    let end_of_sentence_tokens = marker_tokens(tokenizer, ".!...?")?;
    let sentence_boundaries =
        find_boundary_indices(&tokens, &end_of_sentence_tokens, Some(tokenizer))?;
    let sentences = segments_from_boundaries(&tokens, &sentence_boundaries, tokenizer)?;

    let fallback_tokens = marker_tokens(tokenizer, ",;:")?;
    let mut refined_segments = Vec::new();
    for (nb_tokens, sentence) in sentences {
        if nb_tokens <= max_tokens {
            refined_segments.push((nb_tokens, sentence));
            continue;
        }
        let sub_tokens = tokenizer.encode(sentence.trim())?;
        let sub_boundaries = find_boundary_indices(&sub_tokens, &fallback_tokens, Some(tokenizer))?;
        let sub_segments = segments_from_boundaries(&sub_tokens, &sub_boundaries, tokenizer)?;
        if sub_segments.len() > 1 {
            refined_segments.extend(sub_segments);
        } else {
            refined_segments.push((nb_tokens, sentence));
        }
    }

    let mut glued_segments: Vec<(usize, String)> = Vec::new();
    for (nb_tokens, text) in refined_segments {
        match glued_segments.last_mut() {
            Some((prev_tokens, prev_text)) if ends_with_decimal_number(prev_text) => {
                *prev_tokens += nb_tokens;
                *prev_text = format!("{} {}", prev_text.trim_end(), text.trim());
            }
            _ => glued_segments.push((nb_tokens, text)),
        }
    }

    let mut chunks = Vec::new();
    let mut current_chunk = String::new();
    let mut current_nb_of_tokens = 0;
    for (nb_tokens, sentence) in glued_segments {
        if current_chunk.is_empty() {
            current_chunk = sentence;
            current_nb_of_tokens = nb_tokens;
            continue;
        }
        if current_nb_of_tokens + nb_tokens > max_tokens {
            chunks.push(current_chunk.trim().to_string());
            current_chunk = sentence;
            current_nb_of_tokens = nb_tokens;
        } else {
            current_chunk.push(' ');
            current_chunk.push_str(&sentence);
            current_nb_of_tokens += nb_tokens;
        }
    }
    if !current_chunk.is_empty() {
        chunks.push(current_chunk.trim().to_string());
    }
    Ok(chunks)
}
