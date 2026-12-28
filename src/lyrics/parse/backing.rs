//! Attaches overlapping backing-vocal lines to their lead line.

use super::{RawLine, RawWord};

pub(super) fn is_parenthesized(text: &str) -> bool {
    let text = text.trim();
    (text.starts_with('(') && text.ends_with(')')) || (text.starts_with('[') && text.ends_with(']'))
}

/// Wraps backing text in parentheses when the source did not include them, so
/// the second lane is visually recognizable as a backing vocal.
pub(super) fn ensure_parenthesized_raw(line: &mut RawLine) {
    if line.text.is_empty() || is_parenthesized(&line.text) {
        return;
    }
    line.text.insert(0, '(');
    line.text.push(')');
    for word in &mut line.words {
        word.char_start += 1;
        word.char_end += 1;
    }
}

/// Moves trailing parenthetical phrases out of a word-timed line into its
/// `backing` list. Used for sources that put backing vocals inline (for
/// example "Hello (ooh yeah)") instead of marking them separately.
pub(super) fn split_inline_backing(line: &mut RawLine) {
    if line.words.is_empty() {
        return;
    }
    loop {
        let chars: Vec<char> = line.text.chars().collect();
        let Some(open) = trailing_group_open(&chars) else {
            return;
        };
        if open == 0 {
            return;
        }
        let lead_text: String = chars[..open].iter().collect();
        let lead_text = lead_text.trim_end().to_owned();
        let lead_len = lead_text.chars().count();
        if lead_len == 0 {
            return;
        }
        let mut lead_words = Vec::new();
        let mut backing_words = Vec::new();
        for word in &line.words {
            if word.char_start >= open {
                backing_words.push(RawWord {
                    char_start: word.char_start - open,
                    char_end: word.char_end - open,
                    start: word.start,
                    end: word.end,
                });
            } else if word.char_end <= open {
                lead_words.push(RawWord {
                    char_start: word.char_start.min(lead_len),
                    char_end: word.char_end.min(lead_len),
                    start: word.start,
                    end: word.end,
                });
            } else {
                // A word can span the opening bracket when it only carries
                // the whitespace before the backing phrase (for example a
                // lyric parser starts a word at `" (ooh"`). Anything else is
                // an ambiguous mid-word split, so leave the line untouched.
                let prefix = &chars[word.char_start..open.min(chars.len())];
                if !prefix.iter().all(|character| character.is_whitespace()) {
                    return;
                }
                backing_words.push(RawWord {
                    char_start: 0,
                    char_end: word.char_end - open,
                    start: word.start,
                    end: word.end,
                });
            }
        }
        lead_words.retain(|word| word.char_end > word.char_start);
        if lead_words.is_empty() || backing_words.is_empty() {
            return;
        }
        let backing_text: String = chars[open..].iter().collect();
        if backing_text.chars().count() == 0 {
            return;
        }
        let backing_start = backing_words
            .iter()
            .filter_map(|word| word.start)
            .fold(f64::INFINITY, f64::min);
        let backing_start = if backing_start.is_finite() {
            backing_start
        } else {
            line.start
        };
        let backing_end = backing_words.last().and_then(|word| word.end);
        let backing = RawLine {
            text: backing_text,
            start: backing_start,
            end: backing_end,
            words: backing_words,
            word_level: true,
            backing: Vec::new(),
        };
        line.text = lead_text;
        line.words = lead_words;
        line.backing.push(backing);
    }
}

/// Character index of the opening bracket matching a trailing `)` or `]`.
fn trailing_group_open(chars: &[char]) -> Option<usize> {
    let (open_char, close_char) = match chars.last().copied()? {
        ')' => ('(', ')'),
        ']' => ('[', ']'),
        _ => return None,
    };
    let mut depth = 0usize;
    for index in (0..chars.len()).rev() {
        let character = chars[index];
        if character == close_char {
            depth += 1;
        } else if character == open_char {
            depth = depth.checked_sub(1)?;
            if depth == 0 {
                return Some(index);
            }
        }
    }
    None
}

/// Folds overlapping backing-vocal lines into the lead line's `backing` list.
pub(super) fn merge_backing_lines(lines: Vec<RawLine>) -> Vec<RawLine> {
    let mut merged: Vec<RawLine> = Vec::with_capacity(lines.len());
    for line in lines {
        let Some(previous) = merged.last_mut() else {
            merged.push(line);
            continue;
        };
        let previous_end = previous.end.unwrap_or(previous.start);
        let line_end = line.end.unwrap_or(line.start);

        if overlaps_as_backing(previous, &line) {
            attach_backing(previous, line);
            continue;
        }

        if is_parenthesized(&previous.text)
            && !is_parenthesized(&line.text)
            && line.start < previous_end - 0.15
            && previous_end <= line_end + 1.5
        {
            let backing = merged.pop().expect("previous line exists");
            let mut lead = line;
            attach_backing(&mut lead, backing);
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

fn attach_backing(lead: &mut RawLine, mut backing: RawLine) {
    if backing.text.trim().is_empty() {
        return;
    }
    ensure_parenthesized_raw(&mut backing);
    lead.word_level |= backing.word_level;
    lead.backing.push(backing);
}

#[cfg(test)]
mod tests {
    use super::ensure_parenthesized_raw;
    use super::is_parenthesized;
    use crate::lyrics::parse::{RawLine, RawWord};

    #[test]
    fn detects_and_wraps_parenthetical_backing_text() {
        assert!(is_parenthesized("(ooh)"));
        assert!(is_parenthesized(" [yeah] "));
        assert!(!is_parenthesized("ooh"));
        assert!(!is_parenthesized("(ooh) yeah"));

        let mut line = RawLine {
            text: "ooh".into(),
            start: 1.0,
            end: Some(2.0),
            words: vec![RawWord {
                char_start: 0,
                char_end: 3,
                start: Some(1.0),
                end: Some(2.0),
            }],
            word_level: true,
            backing: Vec::new(),
        };
        ensure_parenthesized_raw(&mut line);
        assert_eq!(line.text, "(ooh)");
        assert_eq!(line.words[0].char_start, 1);
        assert_eq!(line.words[0].char_end, 4);

        ensure_parenthesized_raw(&mut line);
        assert_eq!(line.text, "(ooh)");
        assert_eq!(line.words[0].char_start, 1);
    }
}
