//! Parsers that turn lrc.red TTML, Lyricsfile YAML (LRCLIB), and enhanced LRC
//! into the app's single word-timed lyric model.

mod lrc;
mod lyricsfile;
mod ttml;

pub(crate) use lrc::parse_lrc;
pub(crate) use lyricsfile::parse_lyricsfile;
pub(crate) use ttml::parse_ttml;

use crate::lyrics::{LyricLine, LyricWord, Lyrics};

#[derive(Clone, Debug)]
pub(super) struct RawWord {
    pub(super) char_start: usize,
    pub(super) char_end: usize,
    pub(super) start: Option<f64>,
    pub(super) end: Option<f64>,
}

#[derive(Clone, Debug)]
pub(super) struct RawLine {
    pub(super) text: String,
    pub(super) start: f64,
    pub(super) end: Option<f64>,
    pub(super) words: Vec<RawWord>,
    pub(super) word_level: bool,
}

pub(super) fn finalize(mut raw: Vec<RawLine>, word_synced_hint: bool) -> Result<Lyrics, String> {
    let mut cleaned = Vec::new();
    for mut line in raw.drain(..) {
        trim_raw_line(&mut line);
        if line.text.is_empty() || !line.start.is_finite() || line.start < 0.0 {
            continue;
        }
        let char_len = line.text.chars().count();
        line.words.retain_mut(|word| {
            word.char_start = word.char_start.min(char_len);
            word.char_end = word.char_end.min(char_len);
            word.start = word
                .start
                .filter(|value| value.is_finite() && *value >= 0.0);
            word.end = word.end.filter(|value| value.is_finite() && *value >= 0.0);
            word.char_end > word.char_start
        });
        cleaned.push(line);
    }
    if cleaned.is_empty() {
        return Err("no timed lyric lines".into());
    }

    cleaned.sort_by(|a, b| a.start.total_cmp(&b.start));

    for index in 0..cleaned.len() {
        let start = cleaned[index].start;
        let next_start = cleaned
            .get(index + 1)
            .map(|line| line.start)
            .filter(|next| *next > start);
        let explicit = cleaned[index]
            .end
            .filter(|end| end.is_finite() && *end > start);
        // Only the final word's own end can close the line. Falling back to an
        // earlier word's end would end the line before the last word is sung.
        let last_word_end = cleaned[index]
            .words
            .last()
            .and_then(|word| word.end)
            .filter(|end| *end > start);
        cleaned[index].end = Some(
            explicit
                .or(last_word_end)
                .or(next_start)
                .unwrap_or(start + 2.5),
        );
    }

    let cleaned = merge_backing_lines(cleaned);

    let mut lines = Vec::with_capacity(cleaned.len());
    let mut any_word_level = false;
    for mut raw_line in cleaned {
        let char_len = raw_line.text.chars().count();
        let start = raw_line.start;
        let end = raw_line.end.unwrap_or(start + 2.5).max(start);

        if raw_line.words.is_empty() {
            raw_line.words.push(RawWord {
                char_start: 0,
                char_end: char_len,
                start: Some(start),
                end: Some(end),
            });
        }
        raw_line.words.sort_by_key(|word| word.char_start);
        if let Some(first) = raw_line.words.first_mut() {
            first.char_start = 0;
        }
        if let Some(last) = raw_line.words.last_mut() {
            last.char_end = char_len;
        }

        let word_count = raw_line.words.len();
        let mut words = Vec::with_capacity(word_count);
        for (index, word) in raw_line.words.iter().enumerate() {
            let word_start = word.start.unwrap_or(start);
            let mut word_end = word.end.unwrap_or_else(|| {
                raw_line
                    .words
                    .get(index + 1)
                    .and_then(|next| next.start)
                    .filter(|next_start| *next_start > word_start)
                    .unwrap_or(end)
            });
            if word_end <= word_start {
                word_end = if end > word_start { end } else { word_start };
            }
            if end > word_start {
                word_end = word_end.min(end).max(word_start);
            }
            words.push(LyricWord {
                char_start: word.char_start.min(char_len),
                char_end: word.char_end.min(char_len),
                start: word_start,
                end: word_end,
            });
        }
        let words_are_synced = raw_line.word_level || words.len() > 1;
        any_word_level |= words_are_synced;
        lines.push(LyricLine {
            text: raw_line.text,
            start: raw_line.start,
            end,
            words,
        });
    }

    Ok(Lyrics {
        lines,
        word_synced: word_synced_hint || any_word_level,
    })
}

fn is_parenthesized(text: &str) -> bool {
    let text = text.trim();
    (text.starts_with('(') && text.ends_with(')')) || (text.starts_with('[') && text.ends_with(']'))
}

/// Folds overlapping backing-vocal lines into the lead line as a parenthetical.
fn merge_backing_lines(lines: Vec<RawLine>) -> Vec<RawLine> {
    let mut merged: Vec<RawLine> = Vec::with_capacity(lines.len());
    for line in lines {
        let Some(previous) = merged.last_mut() else {
            merged.push(line);
            continue;
        };
        let previous_end = previous.end.unwrap_or(previous.start);
        let line_end = line.end.unwrap_or(line.start);

        if overlaps_as_backing(previous, &line) {
            append_backing(previous, line);
            continue;
        }

        if is_parenthesized(&previous.text)
            && !is_parenthesized(&line.text)
            && line.start < previous_end - 0.15
            && previous_end <= line_end + 1.5
        {
            let backing = merged.pop().expect("previous line exists");
            let mut lead = line;
            append_backing(&mut lead, backing);
            merged.push(lead);
            continue;
        }

        merged.push(line);
    }
    merged
}

fn overlaps_as_backing(lead: &RawLine, candidate: &RawLine) -> bool {
    let Some(lead_end) = lead.end else {
        return false;
    };
    let Some(candidate_end) = candidate.end else {
        return false;
    };
    if candidate.start >= lead_end - 0.15 {
        return false;
    }
    let tolerance = if is_parenthesized(&candidate.text) {
        1.5
    } else {
        0.75
    };
    candidate_end <= lead_end + tolerance
}

fn append_backing(lead: &mut RawLine, backing: RawLine) {
    let fragment = backing.text.trim();
    if fragment.is_empty() {
        return;
    }
    let already_parenthesized = is_parenthesized(fragment);
    let prefix = if already_parenthesized { " " } else { " (" };
    let suffix = if already_parenthesized { "" } else { ")" };

    let base_chars = lead.text.chars().count();
    let prefix_chars = prefix.chars().count();
    lead.text.push_str(prefix);
    lead.text.push_str(fragment);
    lead.text.push_str(suffix);

    let offset = base_chars + prefix_chars;
    if backing.words.is_empty() {
        lead.words.push(RawWord {
            char_start: offset,
            char_end: offset + fragment.chars().count(),
            start: Some(backing.start),
            end: backing.end,
        });
    } else {
        for mut word in backing.words {
            word.char_start += offset;
            word.char_end += offset;
            if word.start.is_none() {
                word.start = Some(backing.start);
            }
            if word.end.is_none() {
                word.end = backing.end;
            }
            lead.words.push(word);
        }
    }
    if let Some(end) = backing.end {
        lead.end = Some(lead.end.unwrap_or(lead.start).max(end));
    }
    if backing.start < lead.start {
        lead.start = backing.start;
    }
    lead.word_level |= backing.word_level;
}

fn trim_raw_line(line: &mut RawLine) {
    let chars: Vec<char> = line.text.chars().collect();
    let leading = chars.iter().take_while(|c| c.is_whitespace()).count();
    let trailing = chars.iter().rev().take_while(|c| c.is_whitespace()).count();
    if leading == 0 && trailing == 0 {
        return;
    }
    let new_len = chars.len().saturating_sub(leading + trailing);
    line.text = chars[leading..leading + new_len].iter().collect();
    for word in &mut line.words {
        word.char_start = word.char_start.saturating_sub(leading).min(new_len);
        word.char_end = word.char_end.saturating_sub(leading).min(new_len);
    }
    line.words.retain(|word| word.char_end > word.char_start);
}
