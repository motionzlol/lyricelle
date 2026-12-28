//! lrc.red TTML parser.

use super::{finalize, RawLine, RawWord};
use crate::lyrics::Lyrics;

/// Parses lrc.red's TTML, including background-vocal spans (`ttm:role="x-bg"`)
/// inline with the lead line.
pub(crate) fn parse_ttml(xml: &str, word_level_hint: bool) -> Result<Lyrics, String> {
    let mut parsed = Vec::new();
    let mut builder: Option<TtmlLine> = None;
    let mut position = 0usize;

    while position < xml.len() {
        let Some(relative) = xml[position..].find('<') else {
            if let Some(line) = builder.as_mut() {
                line.push_text(&decode_xml_entities(&xml[position..]));
            }
            break;
        };
        let tag_start = position + relative;
        if tag_start > position {
            if let Some(line) = builder.as_mut() {
                line.push_text(&decode_xml_entities(&xml[position..tag_start]));
            }
        }

        if xml[tag_start..].starts_with("<!--") {
            position = find_after(xml, tag_start + 4, "-->").unwrap_or(xml.len());
            continue;
        }
        if xml[tag_start..].starts_with("<![CDATA[") {
            let content_start = tag_start + 9;
            let Some(end) = xml[content_start..].find("]]>") else {
                break;
            };
            if let Some(line) = builder.as_mut() {
                line.push_text(&xml[content_start..content_start + end]);
            }
            position = content_start + end + 3;
            continue;
        }
        if xml[tag_start..].starts_with("<?") {
            position = find_after(xml, tag_start + 2, "?>").unwrap_or(xml.len());
            continue;
        }
        if xml[tag_start..].starts_with("<!") {
            position = find_after(xml, tag_start + 2, ">").unwrap_or(xml.len());
            continue;
        }

        let Some(tag_end) = find_tag_end(xml, tag_start) else {
            break;
        };
        let inner = xml[tag_start + 1..tag_end].trim();
        position = tag_end + 1;

        let closing = inner.starts_with('/');
        let self_closing = !closing && inner.ends_with('/');
        let body = inner
            .trim_start_matches('/')
            .trim_end_matches('/')
            .trim_start();
        let (name, attrs) = parse_tag(body);
        let local = local_name(&name);

        if closing {
            match local {
                "span" => {
                    if let Some(line) = builder.as_mut() {
                        line.close_span();
                    }
                }
                "p" => {
                    if let Some(line) = builder.take() {
                        line.finish(&mut parsed);
                    }
                }
                _ => {}
            }
            continue;
        }

        match local {
            "p" => {
                if builder.is_none() && !self_closing {
                    if let Some(start) = attr(&attrs, "begin").and_then(parse_time) {
                        builder = Some(TtmlLine::new(
                            start,
                            attr(&attrs, "end").and_then(parse_time),
                        ));
                    }
                }
            }
            "span" => {
                if self_closing {
                    continue;
                }
                if let Some(line) = builder.as_mut() {
                    let start = attr(&attrs, "begin").and_then(parse_time);
                    let end = attr(&attrs, "end").and_then(parse_time);
                    let role = attr(&attrs, "ttm:role").or_else(|| attr(&attrs, "role"));
                    let background = role
                        .map(|value| value.split_whitespace().any(|token| token == "x-bg"))
                        .unwrap_or(false);
                    line.open_span(start, end, background);
                }
            }
            "br" => {
                if let Some(line) = builder.as_mut() {
                    line.push_space();
                }
            }
            _ => {}
        }
    }

    if let Some(line) = builder.take() {
        let mut ignored = Vec::new();
        line.finish(&mut ignored);
    }

    finalize(parsed, word_level_hint)
}

struct TtmlLine {
    start: f64,
    end: Option<f64>,
    lead: TtmlPhrase,
    backing: Vec<TtmlPhrase>,
    open_backing: Vec<usize>,
    spans: Vec<TtmlSpan>,
}

struct TtmlPhrase {
    text: String,
    char_count: usize,
    words: Vec<RawWord>,
    start: Option<f64>,
    end: Option<f64>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PhraseId {
    Lead,
    Backing(usize),
}

struct TtmlSpan {
    start: Option<f64>,
    end: Option<f64>,
    char_start: usize,
    phrase: PhraseId,
    /// A nested timed span already produced a word; a wrapper span
    /// (`ttm:role="x-bg"`) must not duplicate it.
    had_timed_child: bool,
    closes_backing: bool,
}

impl TtmlPhrase {
    fn new() -> Self {
        Self {
            text: String::new(),
            char_count: 0,
            words: Vec::new(),
            start: None,
            end: None,
        }
    }

    fn push_text(&mut self, decoded: &str) {
        for character in decoded.chars() {
            if character.is_whitespace() {
                self.push_space();
            } else {
                self.text.push(character);
                self.char_count += 1;
            }
        }
    }

    fn push_space(&mut self) {
        if self.text.is_empty() || self.text.ends_with(' ') {
            return;
        }
        self.text.push(' ');
        self.char_count += 1;
    }
}

impl TtmlLine {
    fn new(start: f64, end: Option<f64>) -> Self {
        Self {
            start,
            end,
            lead: TtmlPhrase::new(),
            backing: Vec::new(),
            open_backing: Vec::new(),
            spans: Vec::new(),
        }
    }

    fn current_phrase(&mut self) -> &mut TtmlPhrase {
        match self.open_backing.last().copied() {
            Some(index) => &mut self.backing[index],
            None => &mut self.lead,
        }
    }

    fn phrase_mut(&mut self, phrase: PhraseId) -> &mut TtmlPhrase {
        match phrase {
            PhraseId::Lead => &mut self.lead,
            PhraseId::Backing(index) => &mut self.backing[index],
        }
    }

    fn push_text(&mut self, decoded: &str) {
        self.current_phrase().push_text(decoded);
    }

    fn push_space(&mut self) {
        self.current_phrase().push_space();
    }

    fn open_span(&mut self, start: Option<f64>, end: Option<f64>, background: bool) {
        let closes_backing = background && self.open_backing.is_empty();
        let phrase = if closes_backing {
            let index = self.backing.len();
            let mut phrase = TtmlPhrase::new();
            phrase.start = start;
            phrase.end = end;
            self.backing.push(phrase);
            self.open_backing.push(index);
            PhraseId::Backing(index)
        } else if let Some(index) = self.open_backing.last().copied() {
            PhraseId::Backing(index)
        } else {
            PhraseId::Lead
        };
        let char_start = self.phrase_mut(phrase).char_count;
        self.spans.push(TtmlSpan {
            start,
            end,
            char_start,
            phrase,
            had_timed_child: false,
            closes_backing,
        });
    }

    fn close_span(&mut self) {
        let Some(span) = self.spans.pop() else {
            return;
        };
        let char_end = self.phrase_mut(span.phrase).char_count;
        if !span.had_timed_child && char_end > span.char_start {
            self.phrase_mut(span.phrase).words.push(RawWord {
                char_start: span.char_start,
                char_end,
                start: span.start,
                end: span.end,
            });
            self.mark_parent_timed(span.phrase);
        } else if span.had_timed_child {
            self.mark_parent_timed(span.phrase);
        }
        if span.closes_backing {
            self.open_backing.pop();
        }
    }

    /// Marks the parent span timed only when both spans shape the same phrase.
    /// A background span nested in a lead span must not suppress the lead span's
    /// own word.
    fn mark_parent_timed(&mut self, phrase: PhraseId) {
        if let Some(parent) = self.spans.last_mut() {
            if parent.phrase == phrase {
                parent.had_timed_child = true;
            }
        }
    }

    fn finish(mut self, parsed: &mut Vec<RawLine>) {
        while !self.spans.is_empty() {
            self.close_span();
        }
        let mut backing = Vec::new();
        for phrase in self.backing {
            let TtmlPhrase {
                text,
                words,
                start,
                end,
                ..
            } = phrase;
            if text.trim().is_empty() {
                continue;
            }
            let bg_start = start
                .or_else(|| words.first().and_then(|word| word.start))
                .unwrap_or(self.start);
            let bg_end = end.or_else(|| words.last().and_then(|word| word.end));
            let word_level = !words.is_empty();
            backing.push(RawLine {
                text,
                start: bg_start,
                end: bg_end,
                words,
                word_level,
                backing: Vec::new(),
            });
        }
        let word_level = !self.lead.words.is_empty();
        parsed.push(RawLine {
            text: self.lead.text,
            start: self.start,
            end: self.end,
            words: self.lead.words,
            word_level,
            backing,
        });
    }
}

fn find_after(text: &str, from: usize, needle: &str) -> Option<usize> {
    text.get(from..)?
        .find(needle)
        .map(|offset| from + offset + needle.len())
}

fn find_tag_end(xml: &str, tag_start: usize) -> Option<usize> {
    let mut quote: Option<u8> = None;
    for (offset, byte) in xml.as_bytes()[tag_start + 1..].iter().copied().enumerate() {
        match quote {
            Some(active) if byte == active => quote = None,
            Some(_) => {}
            None if byte == b'"' || byte == b'\'' => quote = Some(byte),
            None if byte == b'>' => return Some(tag_start + 1 + offset),
            None => {}
        }
    }
    None
}

fn parse_tag(body: &str) -> (String, Vec<(String, String)>) {
    let body = body.trim();
    let name_end = body.find(char::is_whitespace).unwrap_or(body.len());
    let name = body[..name_end].to_owned();
    let mut attrs = Vec::new();
    let rest = &body[name_end..];
    let mut position = 0usize;

    while position < rest.len() {
        let Some(character) = rest[position..].chars().next() else {
            break;
        };
        if character.is_whitespace() {
            position += character.len_utf8();
            continue;
        }

        let key_start = position;
        while position < rest.len() {
            let Some(next) = rest[position..].chars().next() else {
                break;
            };
            if next.is_whitespace() || next == '=' {
                break;
            }
            position += next.len_utf8();
        }
        let key = rest[key_start..position].to_owned();
        if key.is_empty() {
            position += character.len_utf8();
            continue;
        }

        while position < rest.len() {
            let Some(next) = rest[position..].chars().next() else {
                break;
            };
            if next.is_whitespace() {
                position += next.len_utf8();
            } else {
                break;
            }
        }
        if !rest[position..].starts_with('=') {
            attrs.push((key, String::new()));
            continue;
        }
        position += 1;
        while position < rest.len() {
            let Some(next) = rest[position..].chars().next() else {
                break;
            };
            if next.is_whitespace() {
                position += next.len_utf8();
            } else {
                break;
            }
        }

        let Some(quote) = rest[position..]
            .chars()
            .next()
            .filter(|c| *c == '"' || *c == '\'')
        else {
            let value_start = position;
            while position < rest.len() {
                let Some(next) = rest[position..].chars().next() else {
                    break;
                };
                if next.is_whitespace() {
                    break;
                }
                position += next.len_utf8();
            }
            attrs.push((key, decode_xml_entities(&rest[value_start..position])));
            continue;
        };
        position += quote.len_utf8();
        let value_start = position;
        while position < rest.len() {
            let Some(next) = rest[position..].chars().next() else {
                break;
            };
            if next == quote {
                break;
            }
            position += next.len_utf8();
        }
        attrs.push((key, decode_xml_entities(&rest[value_start..position])));
        if position < rest.len() {
            position += quote.len_utf8();
        }
    }

    (name, attrs)
}

fn attr<'a>(attrs: &'a [(String, String)], name: &str) -> Option<&'a str> {
    attrs
        .iter()
        .find_map(|(key, value)| (key == name).then_some(value.as_str()))
}

fn local_name(name: &str) -> &str {
    name.rsplit(':').next().unwrap_or(name)
}

fn decode_xml_entities(text: &str) -> String {
    if !text.contains('&') {
        return text.to_owned();
    }
    let mut decoded = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(amp) = rest.find('&') {
        decoded.push_str(&rest[..amp]);
        rest = &rest[amp + 1..];
        let Some(end) = rest.find(';') else {
            decoded.push('&');
            decoded.push_str(rest);
            return decoded;
        };
        let entity = &rest[..end];
        let replacement = match entity {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            "nbsp" => Some(' '),
            _ if entity.starts_with("#x") || entity.starts_with("#X") => {
                u32::from_str_radix(&entity[2..], 16)
                    .ok()
                    .and_then(char::from_u32)
            }
            _ if entity.starts_with('#') => {
                entity[1..].parse::<u32>().ok().and_then(char::from_u32)
            }
            _ => None,
        };
        match replacement {
            Some(character) => {
                decoded.push(character);
                rest = &rest[end + 1..];
            }
            None => {
                decoded.push('&');
                decoded.push_str(entity);
                decoded.push(';');
                rest = &rest[end + 1..];
            }
        }
    }
    decoded.push_str(rest);
    decoded
}

fn parse_time(text: &str) -> Option<f64> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    let parts: Vec<&str> = text.split(':').collect();
    if parts.len() > 3 {
        return None;
    }
    let mut total = 0.0;
    for (index, part) in parts.iter().enumerate() {
        let value: f64 = part.trim().parse().ok()?;
        if !value.is_finite() || value < 0.0 {
            return None;
        }
        if index + 1 == parts.len() {
            total += value;
        } else {
            total = (total + value) * 60.0;
        }
    }
    Some(total)
}

#[cfg(test)]
mod tests {
    use super::parse_ttml;

    #[test]
    fn parses_word_timed_ttml_with_background_vocals_in_a_separate_lane() {
        let xml = r#"<tt xmlns="http://www.w3.org/ns/ttml" xmlns:ttm="http://www.w3.org/ns/ttml#metadata" lrc:timing="Word"><body><div><p begin="10.000" end="13.500" ttm:agent="v1"><span begin="10.000" end="10.400">I'm</span> <span begin="10.400" end="10.800">just</span> <span begin="10.800" end="11.100">a</span> <span begin="11.100" end="12.000">poor</span> <span begin="12.000" end="13.000">boy</span> <span ttm:role="x-bg"><span begin="10.200" end="13.200">(Ooh, poor boy)</span></span></p><p begin="13.600" end="15.000">Tom &amp; Jerry&#39;s &quot;show&quot;</p></div></body></tt>"#;
        let lyrics = parse_ttml(xml, true).unwrap();
        assert!(lyrics.word_synced);
        assert_eq!(lyrics.lines.len(), 2);

        let first = &lyrics.lines[0];
        assert_eq!(first.text, "I'm just a poor boy");
        assert_eq!(first.start, 10.0);
        assert_eq!(first.end, 13.0);
        assert_eq!(first.tail_end(), 13.2);
        assert_eq!(first.words.len(), 5);
        assert_eq!(first.words[0].start, 10.0);
        assert_eq!(first.words[0].end, 10.4);
        assert_eq!(first.words[0].char_start, 0);
        assert_eq!(first.words[0].char_end, 3);
        assert_eq!(first.words[4].char_start, 16);
        assert_eq!(first.words[4].char_end, 19);

        let backing = first.backing.as_ref().expect("background vocal lane");
        assert_eq!(backing.text, "(Ooh, poor boy)");
        assert_eq!(backing.words.len(), 1);
        assert_eq!(backing.words[0].start, 10.2);
        assert_eq!(backing.words[0].end, 13.2);
        assert_eq!(backing.words[0].char_start, 0);
        assert_eq!(backing.words[0].char_end, 15);

        let second = &lyrics.lines[1];
        assert_eq!(second.text, "Tom & Jerry's \"show\"");
        assert_eq!(second.words.len(), 1);
        assert_eq!(second.words[0].char_start, 0);
        assert_eq!(second.words[0].char_end, second.text.chars().count());
        assert_eq!(second.words[0].start, 13.6);
        assert_eq!(second.words[0].end, 15.0);
    }

    #[test]
    fn ttml_background_wrapper_timing_and_parentheses_are_handled() {
        let xml = r#"<tt><body><p begin="1.000"><span begin="1.000" end="1.500">Lead</span> <span ttm:role="x-bg" begin="2.000" end="3.500">ooh</span></p><p begin="4.000" end="5.000">Next</p></body></tt>"#;
        let lyrics = parse_ttml(xml, true).unwrap();
        let first = &lyrics.lines[0];
        // No explicit </p> end: the lead's own last word closes the line, not
        // the parenthesized backing vocal that runs longer.
        assert_eq!(first.text, "Lead");
        assert_eq!(first.end, 1.5);
        assert_eq!(first.tail_end(), 3.5);
        let backing = first.backing.as_ref().expect("background vocal lane");
        assert_eq!(backing.text, "(ooh)");
        assert_eq!(backing.words.len(), 1);
        assert_eq!(backing.words[0].start, 2.0);
        assert_eq!(backing.words[0].end, 3.5);
        assert_eq!(backing.words[0].char_start, 0);
        assert_eq!(backing.words[0].char_end, 5);
    }

    #[test]
    fn ttml_background_nested_in_a_lead_span_keeps_both_words() {
        let xml = r#"<tt><body><p begin="1.000" end="3.000"><span begin="1.000" end="3.000">Hello <span ttm:role="x-bg"><span begin="1.500" end="2.500">(ooh)</span></span></span></p></body></tt>"#;
        let lyrics = parse_ttml(xml, true).unwrap();
        let line = &lyrics.lines[0];
        assert_eq!(line.text, "Hello");
        assert_eq!(line.words.len(), 1);
        assert_eq!(line.words[0].start, 1.0);
        assert_eq!(line.words[0].end, 3.0);
        let backing = line.backing.as_ref().expect("backing vocal lane");
        assert_eq!(backing.text, "(ooh)");
        assert_eq!(backing.words.len(), 1);
        assert_eq!(backing.words[0].start, 1.5);
        assert_eq!(backing.words[0].end, 2.5);
    }

    #[test]
    fn ttml_next_line_enters_while_previous_backing_vocal_is_still_playing() {
        let xml = r#"<tt><body><div><p begin="10.000" end="20.000"><span begin="10.000" end="14.000">Lead line</span> <span ttm:role="x-bg"><span begin="12.000" end="20.000">(long ooh)</span></span></p><p begin="15.500" end="18.000"><span begin="15.500" end="18.000">Next line</span></p></div></body></tt>"#;
        let lyrics = parse_ttml(xml, true).unwrap();
        assert_eq!(lyrics.lines.len(), 2);
        let first = &lyrics.lines[0];
        assert_eq!(first.text, "Lead line");
        assert_eq!(first.end, 14.0);
        assert_eq!(first.tail_end(), 20.0);
        assert_eq!(lyrics.lines[1].text, "Next line");
        assert_eq!(
            lyrics.active_content(15.0, 30.0),
            Some(crate::lyrics::ActiveContent::Line(1))
        );
    }

    #[test]
    fn ttml_combines_multiple_background_spans_in_time_order() {
        let xml = r#"<tt><body><p begin="1.000" end="4.000"><span begin="1.000" end="2.000">Lead</span> <span ttm:role="x-bg"><span begin="3.000" end="3.500">(yeah)</span></span> <span ttm:role="x-bg"><span begin="2.000" end="2.500">(ooh)</span></span></p></body></tt>"#;
        let lyrics = parse_ttml(xml, true).unwrap();
        let line = &lyrics.lines[0];
        assert_eq!(line.text, "Lead");
        let backing = line.backing.as_ref().expect("backing vocal lane");
        assert_eq!(backing.text, "(ooh) (yeah)");
        assert_eq!(backing.words.len(), 2);
        assert_eq!(backing.words[0].start, 2.0);
        assert_eq!(backing.words[0].end, 2.5);
        assert_eq!(backing.words[1].start, 3.0);
        assert_eq!(backing.words[1].end, 3.5);
    }

    #[test]
    fn ttml_backing_only_paragraph_is_promoted_to_a_lead_line() {
        let xml = r#"<tt><body><p begin="2.000" end="3.000"><span ttm:role="x-bg"><span begin="2.200" end="2.800">(ooh)</span></span></p></body></tt>"#;
        let lyrics = parse_ttml(xml, true).unwrap();
        assert_eq!(lyrics.lines.len(), 1);
        let line = &lyrics.lines[0];
        assert_eq!(line.text, "(ooh)");
        assert_eq!(line.words.len(), 1);
        assert_eq!(line.words[0].start, 2.2);
        assert_eq!(line.words[0].end, 2.8);
        assert!(line.backing.is_none());
    }

    #[test]
    fn ttml_concatenates_syllable_spans_without_spaces() {
        let xml = r#"<tt><body><p begin="0.000" end="2.000"><span begin="0.000" end="0.500">fan</span><span begin="0.500" end="0.900">ta</span><span begin="0.900" end="1.500">sy</span></p></body></tt>"#;
        let lyrics = parse_ttml(xml, true).unwrap();
        let line = &lyrics.lines[0];
        assert_eq!(line.text, "fantasy");
        assert_eq!(line.words.len(), 3);
        assert_eq!(
            line.words
                .iter()
                .map(|word| (word.char_start, word.char_end, word.start, word.end))
                .collect::<Vec<_>>(),
            vec![(0, 3, 0.0, 0.5), (3, 5, 0.5, 0.9), (5, 7, 0.9, 1.5),]
        );
    }
}
