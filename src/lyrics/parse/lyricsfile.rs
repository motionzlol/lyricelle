//! Lyricsfile (YAML subset) parser.

use super::{finalize, RawLine, RawWord};
use crate::lyrics::Lyrics;

#[derive(Clone, Debug, Default)]
struct DraftWord {
    text: String,
    start_ms: Option<f64>,
    end_ms: Option<f64>,
}

#[derive(Clone, Debug, Default)]
struct DraftLine {
    text: Option<String>,
    start_ms: Option<f64>,
    end_ms: Option<f64>,
    words: Vec<DraftWord>,
}

/// Parses the timed `lines` section of a Lyricsfile document.
pub(crate) fn parse_lyricsfile(yaml: &str, word_level_hint: bool) -> Result<Lyrics, String> {
    let mut drafts: Vec<DraftLine> = Vec::new();
    let mut current: Option<DraftLine> = None;
    let mut current_word: Option<DraftWord> = None;
    let mut in_lines = false;
    let mut words_mode = false;
    let mut line_indent = 0usize;

    for physical in yaml.lines() {
        let physical = physical.trim_end_matches('\r');
        let trimmed_start = physical.trim_start_matches(' ');
        if trimmed_start.is_empty() || trimmed_start.starts_with('#') {
            continue;
        }
        let indent = physical.len() - trimmed_start.len();

        if !in_lines {
            if indent == 0 && trimmed_start.trim_end() == "lines:" {
                in_lines = true;
            }
            continue;
        }

        if !trimmed_start.starts_with('-') && indent == 0 {
            flush_word(&mut current, &mut current_word);
            flush_line(&mut drafts, &mut current);
            break;
        }

        if let Some(rest) = trimmed_start.strip_prefix('-') {
            let rest = rest.strip_prefix(' ').unwrap_or(rest).trim_start();
            let Some((key, value)) = split_key_value(rest) else {
                continue;
            };
            if current.is_none() || indent <= line_indent {
                flush_word(&mut current, &mut current_word);
                flush_line(&mut drafts, &mut current);
                line_indent = indent;
                words_mode = false;
                let mut line = DraftLine::default();
                apply_line_field(&mut line, key, value);
                current = Some(line);
            } else if words_mode {
                flush_word(&mut current, &mut current_word);
                let mut word = DraftWord::default();
                apply_word_field(&mut word, key, value);
                current_word = Some(word);
            }
            continue;
        }

        let Some((key, value)) = split_key_value(trimmed_start) else {
            continue;
        };
        let Some(line) = current.as_mut() else {
            continue;
        };
        if key == "words" {
            flush_word(&mut current, &mut current_word);
            words_mode = true;
            continue;
        }
        if words_mode && indent > line_indent + 2 {
            if let Some(word) = current_word.as_mut() {
                apply_word_field(word, key, value);
            }
        } else {
            apply_line_field(line, key, value);
        }
    }

    flush_word(&mut current, &mut current_word);
    flush_line(&mut drafts, &mut current);

    let mut raw_lines = Vec::new();
    for draft in drafts {
        let start = draft
            .start_ms
            .or_else(|| draft.words.iter().find_map(|word| word.start_ms));
        let Some(start_ms) = start.filter(|value| value.is_finite() && *value >= 0.0) else {
            continue;
        };
        let line_start = start_ms / 1000.0;
        let line_end = draft
            .end_ms
            .filter(|value| value.is_finite() && *value > 0.0)
            .map(|value| value / 1000.0);

        if draft.words.is_empty() {
            let Some(text) = draft.text else {
                continue;
            };
            raw_lines.push(RawLine {
                text,
                start: line_start,
                end: line_end,
                words: Vec::new(),
                word_level: false,
                backing: Vec::new(),
            });
            continue;
        }

        let mut text = String::new();
        let mut char_count = 0usize;
        let mut words = Vec::new();
        for draft_word in &draft.words {
            let char_start = char_count;
            text.push_str(&draft_word.text);
            char_count += draft_word.text.chars().count();
            if char_count > char_start {
                words.push(RawWord {
                    char_start,
                    char_end: char_count,
                    start: draft_word
                        .start_ms
                        .filter(|value| value.is_finite() && *value >= 0.0)
                        .map(|value| value / 1000.0)
                        .or(Some(line_start)),
                    end: draft_word
                        .end_ms
                        .filter(|value| value.is_finite() && *value > 0.0)
                        .map(|value| value / 1000.0),
                });
            }
        }
        if text.trim().is_empty() {
            continue;
        }
        raw_lines.push(RawLine {
            text,
            start: line_start,
            end: line_end,
            words,
            word_level: true,
            backing: Vec::new(),
        });
    }

    finalize(raw_lines, word_level_hint)
}

fn flush_word(current: &mut Option<DraftLine>, current_word: &mut Option<DraftWord>) {
    if let (Some(line), Some(word)) = (current.as_mut(), current_word.take()) {
        line.words.push(word);
    }
}

fn flush_line(lines: &mut Vec<DraftLine>, current: &mut Option<DraftLine>) {
    if let Some(line) = current.take() {
        lines.push(line);
    }
}

fn split_key_value(text: &str) -> Option<(&str, &str)> {
    let (key, value) = text.split_once(':')?;
    let key = key.trim();
    if key.is_empty() {
        return None;
    }
    Some((key, value.trim()))
}

fn apply_line_field(line: &mut DraftLine, key: &str, value: &str) {
    match key {
        "text" => line.text = Some(parse_yaml_scalar(value)),
        "start_ms" => line.start_ms = parse_yaml_number(value),
        "end_ms" => line.end_ms = parse_yaml_number(value),
        _ => {}
    }
}

fn apply_word_field(word: &mut DraftWord, key: &str, value: &str) {
    match key {
        "text" => word.text = parse_yaml_scalar(value),
        "start_ms" => word.start_ms = parse_yaml_number(value),
        "end_ms" => word.end_ms = parse_yaml_number(value),
        _ => {}
    }
}

fn parse_yaml_number(text: &str) -> Option<f64> {
    let text = strip_yaml_comment(text).trim();
    text.parse::<f64>().ok().filter(|value| value.is_finite())
}

fn strip_yaml_comment(text: &str) -> &str {
    let bytes = text.as_bytes();
    for index in 0..bytes.len() {
        if bytes[index] == b'#' && (index == 0 || bytes[index - 1].is_ascii_whitespace()) {
            return &text[..index];
        }
    }
    text
}

fn parse_yaml_scalar(text: &str) -> String {
    let text = text.trim();
    if let Some(rest) = text.strip_prefix('\'') {
        let mut value = String::new();
        let mut chars = rest.chars().peekable();
        while let Some(character) = chars.next() {
            if character == '\'' {
                if chars.peek() == Some(&'\'') {
                    value.push('\'');
                    chars.next();
                } else {
                    break;
                }
            } else {
                value.push(character);
            }
        }
        return value;
    }
    if let Some(rest) = text.strip_prefix('"') {
        let mut value = String::new();
        let mut chars = rest.chars();
        while let Some(character) = chars.next() {
            match character {
                '"' => break,
                '\\' => match chars.next() {
                    Some('n') => value.push('\n'),
                    Some('r') => value.push('\r'),
                    Some('t') => value.push('\t'),
                    Some('"') => value.push('"'),
                    Some('\\') => value.push('\\'),
                    Some('/') => value.push('/'),
                    Some('u') => {
                        let hex: String = chars.by_ref().take(4).collect();
                        if let Some(decoded) =
                            u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32)
                        {
                            value.push(decoded);
                        }
                    }
                    Some(other) => value.push(other),
                    None => break,
                },
                other => value.push(other),
            }
        }
        return value;
    }
    strip_yaml_comment(text).trim().to_owned()
}

#[cfg(test)]
mod tests {
    use super::parse_lyricsfile;

    #[test]
    fn parses_lyricsfile_with_inferred_word_ends() {
        let yaml = r#"version: '1.0'
metadata:
  title: "In My Room"
lines:
  - text: '"Are you gonna let me in?'
    start_ms: 3360
    end_ms: 6430
    words:
      - text: '"Are '
        start_ms: 3479
      - text: 'you '
        start_ms: 3658
      - text: 'gonna '
        start_ms: 3777
      - text: 'let '
        start_ms: 4055
      - text: 'me '
        start_ms: 4274
      - text: in?
        start_ms: 4632
- text: Hello? Hello?"
  start_ms: 6430
  end_ms: 12920
plain: |-
  ignored
"#;
        let lyrics = parse_lyricsfile(yaml, true).unwrap();
        assert_eq!(lyrics.lines.len(), 2);
        let first = &lyrics.lines[0];
        assert_eq!(first.text, "\"Are you gonna let me in?");
        assert_eq!(first.start, 3.36);
        assert_eq!(first.end, 6.43);
        assert_eq!(first.words.len(), 6);
        assert_eq!(first.words[0].start, 3.479);
        assert_eq!(first.words[0].end, 3.658);
        assert_eq!(first.words[0].char_start, 0);
        assert_eq!(first.words[0].char_end, 5);
        assert_eq!(first.words[5].start, 4.632);
        assert_eq!(first.words[5].end, 6.43);
        assert_eq!(first.words[5].char_end, first.text.chars().count());

        let second = &lyrics.lines[1];
        assert_eq!(second.text, "Hello? Hello?\"");
        assert_eq!(second.words.len(), 1);
        assert_eq!(second.words[0].start, 6.43);
        assert_eq!(second.words[0].end, 12.92);
    }

    #[test]
    fn parses_indented_lyricsfile_with_explicit_word_ends() {
        let yaml = r#"version: "1.0"
lines:
  - text: "All my friends"
    start_ms: 6442
    end_ms: 10594
    words:
      - text: "All "
        start_ms: 6442
        end_ms: 6840
      - text: "my "
        start_ms: 6840
        end_ms: 7060
      - text: "friends"
        start_ms: 7060
        end_ms: 8300
plain: |-
  All my friends
"#;
        let lyrics = parse_lyricsfile(yaml, true).unwrap();
        let line = &lyrics.lines[0];
        assert_eq!(line.text, "All my friends");
        assert_eq!(line.words.len(), 3);
        assert_eq!(line.words[2].end, 8.3);
        assert_eq!(line.words[2].char_start, 7);
        assert_eq!(line.words[2].char_end, 14);
    }

    #[test]
    fn keeps_overlapping_backing_lines_in_a_separate_lane() {
        let yaml = r#"version: '1.0'
lines:
  - text: "Hello world"
    start_ms: 1000
    end_ms: 5000
    words:
      - text: "Hello "
        start_ms: 1000
        end_ms: 1800
      - text: "world"
        start_ms: 1800
        end_ms: 4000
  - text: "(Ooh)"
    start_ms: 1500
    end_ms: 5200
    words:
      - text: "(Ooh)"
        start_ms: 1500
        end_ms: 5200
  - text: "Next line"
    start_ms: 6500
    end_ms: 8000
"#;
        let lyrics = parse_lyricsfile(yaml, true).unwrap();
        assert_eq!(lyrics.lines.len(), 2);
        let first = &lyrics.lines[0];
        assert_eq!(first.text, "Hello world");
        assert_eq!(first.start, 1.0);
        assert_eq!(first.end, 4.0);
        assert_eq!(first.tail_end(), 5.2);
        assert_eq!(first.words.len(), 2);
        assert_eq!(first.words[0].char_start, 0);
        assert_eq!(first.words[1].char_start, 6);
        let backing = first.backing.as_ref().expect("backing vocal lane");
        assert_eq!(backing.text, "(Ooh)");
        assert_eq!(backing.words.len(), 1);
        assert_eq!(backing.words[0].char_start, 0);
        assert_eq!(backing.words[0].char_end, 5);
        assert_eq!(backing.words[0].start, 1.5);
        assert_eq!(backing.words[0].end, 5.2);
        assert_eq!(lyrics.lines[1].text, "Next line");
    }

    #[test]
    fn wraps_unparenthesized_backing_and_keeps_it_after_the_lead() {
        let yaml = r#"lines:
  - text: "Lead line"
    start_ms: 1000
    end_ms: 4000
    words:
      - text: "Lead "
        start_ms: 1000
        end_ms: 2000
      - text: "line"
        start_ms: 2000
        end_ms: 3900
  - text: "backing echo"
    start_ms: 1200
    end_ms: 4200
    words:
      - text: "backing echo"
        start_ms: 1200
        end_ms: 4200
"#;
        let lyrics = parse_lyricsfile(yaml, true).unwrap();
        assert_eq!(lyrics.lines.len(), 1);
        let line = &lyrics.lines[0];
        assert_eq!(line.text, "Lead line");
        assert_eq!(line.words.len(), 2);
        assert_eq!(line.end, 3.9);
        assert_eq!(line.tail_end(), 4.2);
        let backing = line.backing.as_ref().expect("backing vocal lane");
        assert_eq!(backing.text, "(backing echo)");
        assert_eq!(backing.words.len(), 1);
        assert_eq!(backing.words[0].char_start, 0);
        assert_eq!(backing.words[0].char_end, 14);
        assert_eq!(backing.words[0].start, 1.2);
        assert_eq!(backing.words[0].end, 4.2);
    }

    #[test]
    fn splits_trailing_parenthetical_backing_from_inline_words() {
        let yaml = r#"lines:
  - text: "Hello world (ooh yeah)"
    start_ms: 1000
    end_ms: 5000
    words:
      - text: "Hello "
        start_ms: 1000
        end_ms: 1800
      - text: "world "
        start_ms: 1800
        end_ms: 3000
      - text: "(ooh "
        start_ms: 2000
        end_ms: 3200
      - text: "yeah)"
        start_ms: 3200
        end_ms: 4500
"#;
        let lyrics = parse_lyricsfile(yaml, true).unwrap();
        assert_eq!(lyrics.lines.len(), 1);
        let line = &lyrics.lines[0];
        assert_eq!(line.text, "Hello world");
        assert_eq!(line.words.len(), 2);
        assert_eq!(line.end, 3.0);
        assert_eq!(line.tail_end(), 4.5);
        let backing = line.backing.as_ref().expect("backing vocal lane");
        assert_eq!(backing.text, "(ooh yeah)");
        assert_eq!(backing.words.len(), 2);
        assert_eq!(backing.words[0].char_start, 0);
        assert_eq!(backing.words[0].char_end, 5);
        assert_eq!(backing.words[0].start, 2.0);
        assert_eq!(backing.words[0].end, 3.2);
        assert_eq!(backing.words[1].char_start, 5);
        assert_eq!(backing.words[1].char_end, 10);
        assert_eq!(backing.words[1].start, 3.2);
        assert_eq!(backing.words[1].end, 4.5);
    }

    #[test]
    fn attaches_a_parenthesized_line_that_starts_before_its_lead() {
        let yaml = r#"lines:
  - text: "(ooh)"
    start_ms: 900
    end_ms: 1600
    words:
      - text: "(ooh)"
        start_ms: 900
        end_ms: 1600
  - text: "Lead"
    start_ms: 1000
    end_ms: 3000
    words:
      - text: "Lead"
        start_ms: 1000
        end_ms: 3000
"#;
        let lyrics = parse_lyricsfile(yaml, true).unwrap();
        assert_eq!(lyrics.lines.len(), 1);
        let line = &lyrics.lines[0];
        assert_eq!(line.text, "Lead");
        assert_eq!(line.start, 1.0);
        let backing = line.backing.as_ref().expect("backing vocal lane");
        assert_eq!(backing.text, "(ooh)");
        assert_eq!(backing.words[0].start, 0.9);
        assert_eq!(backing.words[0].end, 1.6);
    }
}
