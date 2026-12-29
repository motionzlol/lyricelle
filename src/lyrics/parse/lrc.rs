//! Enhanced LRC parser.

use super::{finalize, RawLine, RawWord};
use crate::lyrics::Lyrics;

pub(crate) fn parse_lrc(text: &str) -> Result<Lyrics, String> {
    let offset = parse_offset(text);
    let mut raw = Vec::new();
    for physical in text.lines() {
        let line = physical.trim_end_matches('\r');
        let mut rest = line;
        let mut stamps = Vec::new();
        while let Some(after_open) = rest.strip_prefix('[') {
            let Some(close) = after_open.find(']') else {
                break;
            };
            let Some(stamp) = parse_lrc_time(&after_open[..close]) else {
                break;
            };
            stamps.push(stamp);
            rest = &after_open[close + 1..];
        }
        if stamps.is_empty() {
            continue;
        }
        let content = rest.trim();
        if content.is_empty() {
            continue;
        }
        let (display, words) = parse_lrc_words(content, stamps[0]);
        if display.trim().is_empty() {
            continue;
        }
        let line_end = words.last().and_then(|word| word.end);
        for stamp in stamps {
            raw.push(RawLine {
                text: display.clone(),
                start: stamp,
                end: line_end,
                words: words
                    .iter()
                    .map(|word| RawWord {
                        char_start: word.char_start,
                        char_end: word.char_end,
                        start: Some(word.start),
                        end: word.end,
                    })
                    .collect(),
                word_level: !words.is_empty(),
                backing: Vec::new(),
            });
        }
    }
    if offset != 0.0 {
        apply_offset(&mut raw, offset);
    }
    finalize(raw, false)
}

// [offset:ms] shifts every timestamp; positive means lyrics show sooner
fn parse_offset(text: &str) -> f64 {
    let mut offset_ms = 0.0;
    for physical in text.lines() {
        let line = physical.trim_end_matches('\r').trim_start();
        let mut rest = line;
        while let Some(after_open) = rest.strip_prefix('[') {
            let Some(close) = after_open.find(']') else {
                break;
            };
            let tag = &after_open[..close];
            let is_offset = tag
                .get(..7)
                .is_some_and(|prefix| prefix.eq_ignore_ascii_case("offset:"));
            if is_offset {
                if let Some(value) = tag
                    .get(7..)
                    .and_then(|value| value.trim().parse::<f64>().ok())
                    .filter(|value| value.is_finite())
                {
                    offset_ms = value;
                }
            }
            rest = &after_open[close + 1..];
        }
    }
    offset_ms / 1000.0
}

fn apply_offset(lines: &mut [RawLine], offset: f64) {
    for line in lines {
        line.start = (line.start - offset).max(0.0);
        if let Some(end) = line.end.as_mut() {
            *end = (*end - offset).max(0.0);
        }
        for word in &mut line.words {
            if let Some(start) = word.start.as_mut() {
                *start = (*start - offset).max(0.0);
            }
            if let Some(end) = word.end.as_mut() {
                *end = (*end - offset).max(0.0);
            }
        }
    }
}

struct LrcWord {
    char_start: usize,
    char_end: usize,
    start: f64,
    end: Option<f64>,
}

fn parse_lrc_time(text: &str) -> Option<f64> {
    let text = text.trim();
    let (minutes, seconds) = text.split_once(':')?;
    let minutes: f64 = minutes.trim().parse().ok()?;
    let seconds: f64 = seconds.trim().replace(':', ".").parse().ok()?;
    let value = minutes * 60.0 + seconds;
    (value.is_finite() && value >= 0.0).then_some(value)
}

fn parse_lrc_words(content: &str, line_start: f64) -> (String, Vec<LrcWord>) {
    let mut display = String::new();
    let mut words: Vec<LrcWord> = Vec::new();
    let mut char_count = 0usize;
    let mut active_start: Option<f64> = None;
    let mut word_start = 0usize;
    let mut has_inline_tag = false;
    let mut rest = content;

    while !rest.is_empty() {
        if let Some(after_open) = rest.strip_prefix('<') {
            if let Some(close) = after_open.find('>') {
                if let Some(stamp) = parse_lrc_time(&after_open[..close]) {
                    has_inline_tag = true;
                    if char_count > word_start {
                        words.push(LrcWord {
                            char_start: word_start,
                            char_end: char_count,
                            start: active_start.unwrap_or(line_start),
                            end: Some(stamp),
                        });
                    }
                    active_start = Some(stamp);
                    word_start = char_count;
                    rest = &after_open[close + 1..];
                    continue;
                }
            }
        }
        // A '<' that does not start a valid timestamp is literal lyric text.
        // Consume it (or the text up to the next '<') so the loop always makes
        // progress, even for malformed tags such as `<3`, `<i>`, or a lone `<`.
        let next_tag = rest.find('<').unwrap_or(rest.len());
        let segment = if next_tag == 0 {
            "<"
        } else {
            &rest[..next_tag]
        };
        display.push_str(segment);
        char_count += segment.chars().count();
        rest = &rest[segment.len()..];
    }

    if has_inline_tag && char_count > word_start {
        words.push(LrcWord {
            char_start: word_start,
            char_end: char_count,
            start: active_start.unwrap_or(line_start),
            end: None,
        });
    }
    (display, words)
}

#[cfg(test)]
mod tests {
    use super::parse_lrc;

    #[test]
    fn parses_enhanced_lrc_as_a_fallback() {
        let lrc =
            "[ti:Song]\n[00:10.00]<00:10.00>Hello <00:10.50>world <00:11.20>\n[00:12.00]Again\n";
        let lyrics = parse_lrc(lrc).unwrap();
        assert_eq!(lyrics.lines.len(), 2);
        let first = &lyrics.lines[0];
        assert_eq!(first.text, "Hello world");
        assert_eq!(first.words.len(), 2);
        assert_eq!(first.words[0].start, 10.0);
        assert_eq!(first.words[0].end, 10.5);
        assert_eq!(first.words[1].start, 10.5);
        assert_eq!(first.words[1].end, 11.2);
        assert_eq!(lyrics.lines[1].text, "Again");
        assert_eq!(lyrics.lines[1].end, 14.5);
    }

    #[test]
    fn treats_stray_angle_brackets_as_literal_text_and_terminates() {
        let cases = [
            "[00:10.00]<3\n",
            "[00:10.00]<i>hello</i>\n",
            "[00:10.00]hello <00:10.50>world <broken\n",
            "[00:10.00]<00:10.00>hello <00:11.00>world <\n",
            "[00:10.00]\u{1f600} <3 <00:11.00>you <00:12.00>\n",
        ];
        for case in cases {
            let lyrics = parse_lrc(case).unwrap_or_else(|_| panic!("did not parse: {case:?}"));
            assert!(!lyrics.lines.is_empty());
        }

        let lyrics = parse_lrc("[00:10.00]<3 <00:11.00>you <00:12.00>\n").unwrap();
        let line = &lyrics.lines[0];
        assert_eq!(line.text, "<3 you");
        assert_eq!(line.words.len(), 2);
        assert_eq!(line.words[0].start, 10.0);
        assert_eq!(line.words[0].end, 11.0);
        assert_eq!(line.words[1].start, 11.0);
        assert_eq!(line.words[1].end, 12.0);
        assert_eq!(line.end, 12.0);
    }

    #[test]
    fn final_word_without_an_end_tag_gets_a_short_tail() {
        let lrc = "[00:10.00]<00:10.00>Hello <00:10.50>world\n[00:20.00]Next\n";
        let lyrics = parse_lrc(lrc).unwrap();
        let first = &lyrics.lines[0];
        assert_eq!(first.text, "Hello world");
        assert_eq!(first.words[1].start, 10.5);
        assert_eq!(first.words[1].end, 11.0);
        assert_eq!(first.end, 11.0);

        let single = parse_lrc("[00:10.00]<00:10.00>Hello <00:10.50>world\n").unwrap();
        let line = &single.lines[0];
        assert_eq!(line.words[1].end, 11.0);
        assert_eq!(line.end, 11.0);
    }

    #[test]
    fn leading_untimed_text_gets_its_own_word_range() {
        let lyrics =
            parse_lrc("[00:10.00]Hello <00:11.00>world <00:12.00>\n[00:13.00]Again\n").unwrap();
        let line = &lyrics.lines[0];
        assert_eq!(line.text, "Hello world");
        assert!(lyrics.word_synced);
        assert_eq!(line.words.len(), 2);
        assert_eq!(line.words[0].char_start, 0);
        assert_eq!(line.words[0].char_end, 6);
        assert_eq!(line.words[0].start, 10.0);
        assert_eq!(line.words[0].end, 11.0);
        assert_eq!(line.words[1].char_start, 6);
        assert_eq!(line.words[1].char_end, 11);
        assert_eq!(line.words[1].start, 11.0);
        assert_eq!(line.words[1].end, 12.0);
    }

    #[test]
    fn splits_inline_parenthetical_backing_in_enhanced_lrc() {
        let lrc =
            "[00:10.00]<00:10.00>Hello <00:10.50>world <00:11.00>(ooh <00:12.00>yeah<00:13.00>)\n";
        let lyrics = parse_lrc(lrc).unwrap();
        assert_eq!(lyrics.lines.len(), 1);
        let line = &lyrics.lines[0];
        assert_eq!(line.text, "Hello world");
        assert_eq!(line.words.len(), 2);
        assert_eq!(line.end, 11.0);
        let backing = line.backing.as_ref().expect("backing vocal lane");
        assert_eq!(backing.text, "(ooh yeah)");
        assert_eq!(backing.words.len(), 3);
        assert_eq!(backing.words[0].start, 11.0);
        assert_eq!(backing.words[0].end, 12.0);
        assert_eq!(backing.words[2].start, 13.0);
        assert!(line.tail_end() >= 13.0);
    }

    #[test]
    fn splits_backing_when_a_word_starts_with_leading_whitespace() {
        let lrc = "[00:10.00]<00:10.00>Hello <00:10.50> (ooh <00:11.00>yeah<00:12.00>)\n";
        let lyrics = parse_lrc(lrc).unwrap();
        let line = &lyrics.lines[0];
        assert_eq!(line.text, "Hello");
        assert_eq!(line.words.len(), 1);
        let backing = line.backing.as_ref().expect("backing vocal lane");
        assert_eq!(backing.text, "(ooh yeah)");
        assert_eq!(backing.words.len(), 3);
        assert_eq!(backing.words[0].start, 10.5);
        assert_eq!(backing.words[0].end, 11.0);
    }

    #[test]
    fn splits_trailing_bracket_backing_too() {
        let lrc = "[00:10.00]<00:10.00>Hello <00:11.00>[ooh <00:12.00>yeah<00:13.00>]\n";
        let lyrics = parse_lrc(lrc).unwrap();
        let line = &lyrics.lines[0];
        assert_eq!(line.text, "Hello");
        let backing = line.backing.as_ref().expect("backing vocal lane");
        assert_eq!(backing.text, "[ooh yeah]");
        assert_eq!(backing.words.len(), 3);
    }

    #[test]
    fn positive_offset_moves_lines_and_words_earlier() {
        let lrc =
            "[offset:500]\n[00:10.00]<00:10.00>Hello <00:10.50>world <00:11.20>\n[00:12.00]Again\n";
        let lyrics = parse_lrc(lrc).unwrap();
        let first = &lyrics.lines[0];
        assert_eq!(first.start, 9.5);
        assert_eq!(first.end, 10.7);
        assert_eq!(first.words[0].start, 9.5);
        assert_eq!(first.words[0].end, 10.0);
        assert_eq!(first.words[1].start, 10.0);
        assert_eq!(first.words[1].end, 10.7);
        assert_eq!(lyrics.lines[1].start, 11.5);
    }

    #[test]
    fn offset_clamps_timestamps_at_zero() {
        let lrc = "[offset:11000]\n[00:10.00]Hello\n[00:12.00]Bye\n";
        let lyrics = parse_lrc(lrc).unwrap();
        assert_eq!(lyrics.lines[0].start, 0.0);
        assert_eq!(lyrics.lines[1].start, 1.0);
    }

    #[test]
    fn final_word_tail_uses_previous_word_duration_and_caps_at_next_line() {
        let long_previous = "[00:10.00]<00:10.00>Hello <00:12.00>world\n[00:20.00]Next\n";
        let lyrics = parse_lrc(long_previous).unwrap();
        assert_eq!(lyrics.lines[0].words[1].end, 14.0);
        assert_eq!(lyrics.lines[0].end, 14.0);

        let capped = "[00:10.00]<00:10.00>Hello <00:12.00>world\n[00:13.50]Next\n";
        let lyrics = parse_lrc(capped).unwrap();
        assert_eq!(lyrics.lines[0].words[1].end, 13.5);
        assert_eq!(lyrics.lines[0].end, 13.5);

        let single = "[00:10.00]<00:10.00>Hello\n[00:20.00]Next\n";
        let lyrics = parse_lrc(single).unwrap();
        assert_eq!(lyrics.lines[0].words[0].end, 10.5);
        assert_eq!(lyrics.lines[0].end, 10.5);
    }

    #[test]
    fn plain_lrc_lines_stay_line_synced() {
        let lyrics = parse_lrc("[00:10.00]Hello world\n[00:12.00]Again\n").unwrap();
        assert!(!lyrics.word_synced);
        assert_eq!(lyrics.lines[0].words.len(), 1);
        assert_eq!(lyrics.lines[0].words[0].char_start, 0);
        assert_eq!(lyrics.lines[0].words[0].char_end, 11);
    }
}
