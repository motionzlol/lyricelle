//! Enhanced LRC parser.

use super::{finalize, RawLine, RawWord};
use crate::lyrics::Lyrics;

pub(crate) fn parse_lrc(text: &str) -> Result<Lyrics, String> {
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
        let (display, words) = parse_lrc_words(content);
        if display.trim().is_empty() {
            continue;
        }
        let line_end = words.iter().rev().find_map(|word| word.end);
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
            });
        }
    }
    finalize(raw, false)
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

fn parse_lrc_words(content: &str) -> (String, Vec<LrcWord>) {
    let mut display = String::new();
    let mut words: Vec<LrcWord> = Vec::new();
    let mut char_count = 0usize;
    let mut active_start: Option<f64> = None;
    let mut word_start = 0usize;
    let mut rest = content;

    while !rest.is_empty() {
        if let Some(after_open) = rest.strip_prefix('<') {
            if let Some(close) = after_open.find('>') {
                if let Some(stamp) = parse_lrc_time(&after_open[..close]) {
                    if let Some(start) = active_start.take() {
                        if char_count > word_start {
                            words.push(LrcWord {
                                char_start: word_start,
                                char_end: char_count,
                                start,
                                end: Some(stamp),
                            });
                        }
                    }
                    active_start = Some(stamp);
                    word_start = char_count;
                    rest = &after_open[close + 1..];
                    continue;
                }
            }
        }
        let next_tag = rest.find('<').unwrap_or(rest.len());
        let segment = &rest[..next_tag];
        display.push_str(segment);
        char_count += segment.chars().count();
        rest = &rest[next_tag..];
    }

    if let Some(start) = active_start {
        if char_count > word_start {
            words.push(LrcWord {
                char_start: word_start,
                char_end: char_count,
                start,
                end: None,
            });
        }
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
}
