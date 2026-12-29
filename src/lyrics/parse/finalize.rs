//! Turns parsed raw lines into the normalized lyric model. Lead and backing
//! vocals keep separate text and word ranges; a backing tail never extends its
//! lead line's `end`, so the next line can enter while it is still sounding.

use super::backing::{ensure_parenthesized_raw, merge_backing_lines, split_inline_backing};
use super::{RawLine, RawWord};
use crate::lyrics::{BackingVocal, LyricLine, LyricWord, Lyrics};

pub(super) fn finalize(raw: Vec<RawLine>, word_synced_hint: bool) -> Result<Lyrics, String> {
    let mut cleaned = Vec::with_capacity(raw.len());
    for mut line in raw {
        let mut backing = Vec::new();
        for mut bg in line.backing.drain(..) {
            prepare_raw_line(&mut bg);
            if bg.text.is_empty() || !bg.start.is_finite() || bg.start < 0.0 {
                continue;
            }
            backing.push(bg);
        }
        line.backing = backing;
        prepare_raw_line(&mut line);
        if line.text.is_empty() && !line.backing.is_empty() {
            // A backing-only paragraph still has timed content; promote its
            // first phrase so the line is not discarded.
            line.backing.sort_by(|a, b| a.start.total_cmp(&b.start));
            let promoted = line.backing.remove(0);
            line.text = promoted.text;
            line.words = promoted.words;
            line.word_level = promoted.word_level;
        }
        if line.text.is_empty() || !line.start.is_finite() || line.start < 0.0 {
            continue;
        }
        cleaned.push(line);
    }
    if cleaned.is_empty() {
        return Err("no timed lyric lines".into());
    }

    for line in &mut cleaned {
        split_inline_backing(line);
    }

    cleaned.sort_by(|a, b| a.start.total_cmp(&b.start));
    for index in 0..cleaned.len() {
        let start = cleaned[index].start;
        let next_start = cleaned
            .get(index + 1)
            .map(|line| line.start)
            .filter(|next| *next > start);
        let fallback = next_start.unwrap_or(start + 2.5);
        resolve_end(&mut cleaned[index], fallback, next_start);
    }

    for line in &mut cleaned {
        let lead_end = line.end.unwrap_or(line.start);
        for bg in &mut line.backing {
            ensure_parenthesized_raw(bg);
            let fallback = if lead_end > bg.start {
                lead_end
            } else {
                bg.start + 2.5
            };
            resolve_end(bg, fallback, None);
        }
    }

    // Trim a lead line's end to its own last word before merging, so an
    // already-attached backing vocal (TTML x-bg) cannot make the following real
    // line look like another backing phrase. Repeat after merging for backing
    // lines that the merge itself attached.
    cap_backed_lead_ends(&mut cleaned);
    let mut cleaned = merge_backing_lines(cleaned);
    cap_backed_lead_ends(&mut cleaned);

    let mut lines = Vec::with_capacity(cleaned.len());
    let mut any_word_level = false;
    for mut raw_line in cleaned {
        let backing = build_backing(std::mem::take(&mut raw_line.backing));
        let start = raw_line.start;
        let end = raw_line.end.unwrap_or(start + 2.5).max(start);
        raw_line.end = Some(end);
        normalize_raw_words(&mut raw_line);
        let words = words_from_raw(&raw_line);
        let words_are_synced = raw_line.word_level || words.len() > 1;
        any_word_level |= words_are_synced;
        lines.push(LyricLine {
            text: raw_line.text,
            start,
            end,
            words,
            backing,
        });
    }

    Ok(Lyrics {
        lines,
        word_synced: word_synced_hint || any_word_level,
    })
}

fn cap_backed_lead_ends(lines: &mut [RawLine]) {
    for line in lines {
        if line.backing.is_empty() || !line.word_level {
            continue;
        }
        let Some(last_word_end) = line
            .words
            .last()
            .and_then(|word| word.end)
            .filter(|end| end.is_finite() && *end > line.start)
        else {
            continue;
        };
        if line.end.unwrap_or(0.0) > last_word_end {
            line.end = Some(last_word_end);
        }
    }
}

fn prepare_raw_line(line: &mut RawLine) {
    trim_raw_line(line);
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
}

/// Resolves a line's own end. Only its own words can close it; the next line
/// start or an explicit lead end is the fallback.
fn resolve_end(line: &mut RawLine, fallback_end: f64, next_start: Option<f64>) {
    let start = line.start;
    let explicit = line.end.filter(|end| end.is_finite() && *end > start);
    // Only the final word's own end can close the line. Falling back to an
    // earlier word's end would end the line before the last word is sung.
    let last_word_end = line
        .words
        .last()
        .and_then(|word| word.end)
        .filter(|end| *end > start);
    // a word-timed line without a closing tag gets a short tail instead of
    // stretching to the next line, so the next line still gets its lead-in
    let missing_word_end = line.word_level.then(|| {
        let word_start = line
            .words
            .last()
            .and_then(|word| word.start)
            .unwrap_or(start);
        let tail = previous_word_duration(line).unwrap_or(DEFAULT_WORD_TAIL_SECONDS);
        let end = word_start + tail;
        next_start.map_or(end, |next| end.min(next))
    });
    line.end = Some(
        explicit
            .or(last_word_end)
            .or(missing_word_end)
            .unwrap_or(fallback_end),
    );
}

fn previous_word_duration(line: &RawLine) -> Option<f64> {
    let previous = line.words.len().checked_sub(2)?;
    let word = line.words.get(previous)?;
    let start = word.start?;
    let end = word.end?;
    (end.is_finite() && start.is_finite() && end > start).then_some(end - start)
}

const DEFAULT_WORD_TAIL_SECONDS: f64 = 0.5;

/// Builds one backing lane from all attached backing phrases, in time order.
fn build_backing(mut raws: Vec<RawLine>) -> Option<BackingVocal> {
    raws.retain(|raw| !raw.text.trim().is_empty());
    raws.sort_by(|a, b| a.start.total_cmp(&b.start));

    let mut text = String::new();
    let mut words = Vec::new();
    let mut char_count = 0usize;
    for mut raw in raws {
        normalize_raw_words(&mut raw);
        let raw_len = raw.text.chars().count();
        if raw_len == 0 {
            continue;
        }
        if !text.is_empty() {
            text.push(' ');
            char_count += 1;
        }
        let offset = char_count;
        text.push_str(&raw.text);
        char_count += raw_len;
        for word in words_from_raw(&raw) {
            words.push(LyricWord {
                char_start: word.char_start + offset,
                char_end: word.char_end + offset,
                start: word.start,
                end: word.end,
            });
        }
    }
    (!text.is_empty()).then_some(BackingVocal { text, words })
}

fn normalize_raw_words(line: &mut RawLine) {
    let char_len = line.text.chars().count();
    let start = line.start;
    let end = line.end.unwrap_or(start + 2.5).max(start);

    for word in &mut line.words {
        word.char_start = word.char_start.min(char_len);
        word.char_end = word.char_end.min(char_len);
    }
    line.words.retain(|word| word.char_end > word.char_start);
    if line.words.is_empty() {
        line.words.push(RawWord {
            char_start: 0,
            char_end: char_len,
            start: Some(start),
            end: Some(end),
        });
    }
    line.words.sort_by_key(|word| word.char_start);
    if let Some(first) = line.words.first_mut() {
        first.char_start = 0;
    }
    if let Some(last) = line.words.last_mut() {
        last.char_end = char_len;
    }

    let word_count = line.words.len();
    for index in 0..word_count {
        let word_start = line.words[index].start.unwrap_or(start);
        let mut word_end = line.words[index].end.unwrap_or_else(|| {
            line.words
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
        line.words[index].start = Some(word_start);
        line.words[index].end = Some(word_end);
    }
}

fn words_from_raw(line: &RawLine) -> Vec<LyricWord> {
    let char_len = line.text.chars().count();
    let line_end = line.end.unwrap_or(line.start);
    line.words
        .iter()
        .map(|word| LyricWord {
            char_start: word.char_start.min(char_len),
            char_end: word.char_end.min(char_len),
            start: word.start.unwrap_or(line.start),
            end: word.end.unwrap_or(line_end),
        })
        .collect()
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
