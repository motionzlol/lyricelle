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
                    line.open_span(start, end);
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
    text: String,
    char_count: usize,
    words: Vec<RawWord>,
    spans: Vec<TtmlSpan>,
}

struct TtmlSpan {
    start: Option<f64>,
    end: Option<f64>,
    char_start: usize,
    /// A nested timed span already produced a word; a wrapper span
    /// (`ttm:role="x-bg"`) must not duplicate it.
    had_timed_child: bool,
}

impl TtmlLine {
    fn new(start: f64, end: Option<f64>) -> Self {
        Self {
            start,
            end,
            text: String::new(),
            char_count: 0,
            words: Vec::new(),
            spans: Vec::new(),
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

    fn open_span(&mut self, start: Option<f64>, end: Option<f64>) {
        self.spans.push(TtmlSpan {
            start,
            end,
            char_start: self.char_count,
            had_timed_child: false,
        });
    }

    fn close_span(&mut self) {
        let Some(span) = self.spans.pop() else {
            return;
        };
        let char_end = self.char_count;
        if span.had_timed_child {
            if let Some(parent) = self.spans.last_mut() {
                parent.had_timed_child = true;
            }
            return;
        }
        if char_end <= span.char_start {
            return;
        }
        self.words.push(RawWord {
            char_start: span.char_start,
            char_end,
            start: span.start,
            end: span.end,
        });
        if let Some(parent) = self.spans.last_mut() {
            parent.had_timed_child = true;
        }
    }

    fn finish(mut self, parsed: &mut Vec<RawLine>) {
        while !self.spans.is_empty() {
            self.close_span();
        }
        let word_level = !self.words.is_empty();
        parsed.push(RawLine {
            text: self.text,
            start: self.start,
            end: self.end,
            words: self.words,
            word_level,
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
    fn parses_word_timed_ttml_and_includes_background_vocals() {
        let xml = r#"<tt xmlns="http://www.w3.org/ns/ttml" xmlns:ttm="http://www.w3.org/ns/ttml#metadata" lrc:timing="Word"><body><div><p begin="10.000" end="13.500" ttm:agent="v1"><span begin="10.000" end="10.400">I'm</span> <span begin="10.400" end="10.800">just</span> <span begin="10.800" end="11.100">a</span> <span begin="11.100" end="12.000">poor</span> <span begin="12.000" end="13.000">boy</span> <span ttm:role="x-bg"><span begin="10.200" end="13.200">(Ooh, poor boy)</span></span></p><p begin="13.600" end="15.000">Tom &amp; Jerry&#39;s &quot;show&quot;</p></div></body></tt>"#;
        let lyrics = parse_ttml(xml, true).unwrap();
        assert!(lyrics.word_synced);
        assert_eq!(lyrics.lines.len(), 2);

        let first = &lyrics.lines[0];
        assert_eq!(first.text, "I'm just a poor boy (Ooh, poor boy)");
        assert_eq!(first.start, 10.0);
        assert_eq!(first.end, 13.5);
        assert_eq!(first.words.len(), 6);
        assert_eq!(first.words[0].start, 10.0);
        assert_eq!(first.words[0].end, 10.4);
        assert_eq!(first.words[0].char_start, 0);
        assert_eq!(first.words[0].char_end, 3);
        assert_eq!(first.words[4].char_start, 16);
        assert_eq!(first.words[4].char_end, 19);
        assert_eq!(first.words[5].start, 10.2);
        assert_eq!(first.words[5].end, 13.2);
        assert_eq!(first.words[5].char_start, 20);
        assert_eq!(first.words[5].char_end, 35);

        let second = &lyrics.lines[1];
        assert_eq!(second.text, "Tom & Jerry's \"show\"");
        assert_eq!(second.words.len(), 1);
        assert_eq!(second.words[0].char_start, 0);
        assert_eq!(second.words[0].char_end, second.text.chars().count());
        assert_eq!(second.words[0].start, 13.6);
        assert_eq!(second.words[0].end, 15.0);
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
