//! LyricsPlus/KPoe JSON parser. Timestamps arrive in ms (or seconds when
//! fractional); `syllabus` entries flagged `isBackground` become backing
//! phrases on the same line.

use super::{finalize, RawLine, RawWord};
use crate::lyrics::json::Value;
use crate::lyrics::Lyrics;

pub(crate) fn parse_kpoe(root: &Value) -> Result<Lyrics, String> {
    let entries = root
        .get("lyrics")
        .and_then(Value::as_array)
        .or_else(|| {
            root.get("data")
                .and_then(|d| d.get("lyrics"))
                .and_then(Value::as_array)
        })
        .ok_or("no lyrics array")?;
    let word_type = root
        .get("type")
        .and_then(Value::as_str)
        .is_some_and(|kind| kind.eq_ignore_ascii_case("word"));
    let line_type = !word_type;

    let mut raw = Vec::new();
    for entry in entries {
        let text = entry.get("text").and_then(Value::as_str).unwrap_or("");
        let start_ms = to_ms(entry.get("time")).unwrap_or_default();
        let duration_ms = to_ms(entry.get("duration")).unwrap_or_default();
        let line_end_ms = to_ms(entry.get("endTime")).unwrap_or(start_ms + duration_ms);
        let start = start_ms / 1000.0;
        let end = (line_end_ms > start_ms).then_some(line_end_ms / 1000.0);

        let syllables = entry
            .get("syllabus")
            .and_then(Value::as_array)
            .or_else(|| entry.get("words").and_then(Value::as_array));

        let mut lead = Phrase::default();
        let mut backing = Phrase::default();
        if !line_type {
            if let Some(items) = syllables {
                for item in items {
                    let is_bg = item
                        .get("isBackground")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    let phrase = if is_bg { &mut backing } else { &mut lead };
                    phrase.push(item, start_ms, line_end_ms, items.len());
                }
            }
        }

        let mut line = if lead.text.trim().is_empty() {
            RawLine {
                text: text.to_owned(),
                start,
                end,
                words: Vec::new(),
                word_level: false,
                backing: Vec::new(),
            }
        } else {
            // trust the syllables over `text`: they carry the spacing
            let mut line = lead.into_raw(start, end);
            if line.text.trim().is_empty() {
                line.text = text.to_owned();
            }
            line
        };
        if !backing.text.trim().is_empty() {
            let bg = backing.into_raw(start, end);
            line.backing.push(bg);
        }
        if !line.text.trim().is_empty() || !line.backing.is_empty() {
            raw.push(line);
        }
    }
    let hint = !line_type
        && raw
            .iter()
            .any(|line| line.word_level || line.words.len() > 1);
    finalize(raw, hint)
}

#[derive(Default)]
struct Phrase {
    text: String,
    words: Vec<RawWord>,
}

impl Phrase {
    fn push(&mut self, item: &Value, line_start_ms: f64, line_end_ms: f64, count: usize) {
        let piece = item.get("text").and_then(Value::as_str).unwrap_or("");
        if piece.is_empty() {
            return;
        }
        let start_ms = to_ms(item.get("time")).unwrap_or(line_start_ms);
        let duration_ms = to_ms(item.get("duration")).unwrap_or_default();
        let mut end_ms = to_ms(item.get("endTime")).unwrap_or(start_ms + duration_ms);
        if end_ms <= start_ms && count == 1 {
            end_ms = line_end_ms;
        }
        let part = item.get("part").and_then(Value::as_bool).unwrap_or(false);
        let char_start = self.text.chars().count();
        self.text.push_str(piece);
        let char_end = self.text.chars().count();
        // a fragment flagged `part` continues the previous word, so it
        // extends that word instead of starting a new sweep step
        if part {
            if let Some(last) = self.words.last_mut() {
                last.char_end = char_end;
                last.end = Some(end_ms / 1000.0);
                return;
            }
        }
        self.words.push(RawWord {
            char_start,
            char_end,
            start: Some(start_ms / 1000.0),
            end: Some(end_ms / 1000.0),
        });
    }

    fn into_raw(self, fallback_start: f64, fallback_end: Option<f64>) -> RawLine {
        let word_level = !self.words.is_empty();
        RawLine {
            text: self.text,
            start: fallback_start,
            end: fallback_end,
            words: self.words,
            word_level,
            backing: Vec::new(),
        }
    }
}

// KPoe sends whole numbers as ms and fractions as seconds. negative
// times are bogus, so drop them the same way in both shapes.
fn to_ms(value: Option<&Value>) -> Option<f64> {
    let number = value?.as_f64()?;
    if number < 0.0 {
        return None;
    }
    if number.fract() == 0.0 {
        Some(number)
    } else {
        Some(number * 1000.0)
    }
}

#[cfg(test)]
mod tests {
    use super::parse_kpoe;
    use crate::lyrics::json;

    fn word(payload: &str) -> crate::lyrics::Lyrics {
        parse_kpoe(&json::parse(payload.as_bytes()).unwrap()).unwrap()
    }

    #[test]
    fn parses_word_payload_with_backing_syllables() {
        let payload = r#"{"type":"Word","lyrics":[
            {"time":14455,"duration":3308,"text":"He's got love",
             "syllabus":[
               {"time":14455,"duration":536,"text":"He's "},
               {"time":14991,"duration":384,"text":"got "},
               {"time":15375,"duration":559,"text":"love"},
               {"time":16000,"duration":400,"text":"(yeah)","isBackground":true}
             ]}
        ]}"#;
        let lyrics = &word(payload);
        assert!(lyrics.word_synced);
        assert_eq!(lyrics.lines.len(), 1);
        let line = &lyrics.lines[0];
        assert_eq!(line.text, "He's got love");
        assert_eq!(line.words[0].start, 14.455);
        let backing = line.backing.as_ref().expect("backing lane");
        assert!(backing.text.contains("yeah"));
    }

    #[test]
    fn line_type_payload_stays_line_synced() {
        let payload = r#"{"type":"Line","lyrics":[
            {"time":10000,"duration":2000,"text":"Just a line"}
        ]}"#;
        let lyrics = &word(payload);
        assert!(!lyrics.word_synced);
        assert_eq!(lyrics.lines[0].text, "Just a line");
        assert_eq!(lyrics.lines[0].start, 10.0);
    }

    #[test]
    fn part_fragments_join_the_previous_word() {
        let payload = r#"{"type":"Word","lyrics":[
            {"time":0,"duration":2000,"text":"don't stop",
             "syllabus":[
               {"time":0,"duration":300,"text":"do"},
               {"time":300,"duration":300,"text":"n't ","part":true},
               {"time":600,"duration":400,"text":"stop"}
             ]}
        ]}"#;
        let lyrics = word(payload);
        let line = &lyrics.lines[0];
        assert_eq!(line.text, "don't stop");
        assert_eq!(line.words.len(), 2);
        assert_eq!(line.words[0].end, 0.6);
    }

    #[test]
    fn fractional_seconds_are_scaled_to_ms() {
        let payload = r#"{"type":"Word","lyrics":[
            {"time":1.5,"duration":0.5,"text":"hi there",
             "syllabus":[{"time":1.5,"duration":0.25,"text":"hi "},{"time":1.75,"duration":0.25,"text":"there"}]}
        ]}"#;
        let lyrics = &word(payload);
        assert_eq!(lyrics.lines[0].start, 1.5);
    }
}
