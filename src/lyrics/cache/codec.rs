//! Binary encoding for cached lyric entries.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::lyrics::{BackingVocal, LyricLine, LyricWord, Lyrics, LyricsStatus};

use super::CachedEntry;

const MAGIC: &[u8; 9] = b"LYRCACHE3";
const TAG_READY: u8 = 0;
const TAG_INSTRUMENTAL: u8 = 1;
const MAX_KEY_BYTES: usize = 4096;
const MAX_SOURCE_BYTES: usize = 64;
const MAX_LINES: usize = 10_000;
const MAX_WORDS_PER_LINE: usize = 10_000;
const MAX_TEXT_BYTES: usize = 64 * 1024;

pub(super) fn encode_entry(
    key: &str,
    status: &LyricsStatus,
    source: Option<&str>,
    fetched_at: SystemTime,
) -> Option<Vec<u8>> {
    if key.is_empty() || key.len() > MAX_KEY_BYTES {
        return None;
    }
    let source = source.filter(|name| !name.is_empty()).unwrap_or("");
    if source.len() > MAX_SOURCE_BYTES {
        return None;
    }
    let fetched_secs = fetched_at.duration_since(UNIX_EPOCH).ok()?.as_secs();
    let key_len = u32::try_from(key.len()).ok()?;
    let source_len = u16::try_from(source.len()).ok()?;

    let mut out = Vec::new();
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&key_len.to_le_bytes());
    out.extend_from_slice(key.as_bytes());
    out.extend_from_slice(&fetched_secs.to_le_bytes());
    out.extend_from_slice(&source_len.to_le_bytes());
    out.extend_from_slice(source.as_bytes());

    match status {
        LyricsStatus::Instrumental => out.push(TAG_INSTRUMENTAL),
        LyricsStatus::Ready(lyrics) => {
            if lyrics.lines.len() > MAX_LINES {
                return None;
            }
            out.push(TAG_READY);
            out.push(u8::from(lyrics.word_synced));
            let line_count = u32::try_from(lyrics.lines.len()).ok()?;
            out.extend_from_slice(&line_count.to_le_bytes());
            for line in &lyrics.lines {
                if line.text.len() > MAX_TEXT_BYTES
                    || !line.start.is_finite()
                    || !line.end.is_finite()
                    || line.end < line.start
                {
                    return None;
                }
                out.extend_from_slice(&line.start.to_le_bytes());
                out.extend_from_slice(&line.end.to_le_bytes());
                write_text(&mut out, &line.text)?;
                write_words(&mut out, &line.words, &line.text)?;
                match &line.backing {
                    None => out.push(0),
                    Some(backing) => {
                        if backing.text.len() > MAX_TEXT_BYTES {
                            return None;
                        }
                        out.push(1);
                        write_text(&mut out, &backing.text)?;
                        write_words(&mut out, &backing.words, &backing.text)?;
                    }
                }
            }
        }
        _ => return None,
    }
    Some(out)
}

fn write_text(out: &mut Vec<u8>, text: &str) -> Option<()> {
    let len = u32::try_from(text.len()).ok()?;
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(text.as_bytes());
    Some(())
}

fn write_words(out: &mut Vec<u8>, words: &[LyricWord], text: &str) -> Option<()> {
    if words.len() > MAX_WORDS_PER_LINE {
        return None;
    }
    let char_count = text.chars().count();
    let word_count = u32::try_from(words.len()).ok()?;
    out.extend_from_slice(&word_count.to_le_bytes());
    for word in words {
        if word.char_start > word.char_end
            || word.char_end > char_count
            || !word.start.is_finite()
            || !word.end.is_finite()
            || word.end < word.start
        {
            return None;
        }
        out.extend_from_slice(&u64::try_from(word.char_start).ok()?.to_le_bytes());
        out.extend_from_slice(&u64::try_from(word.char_end).ok()?.to_le_bytes());
        out.extend_from_slice(&word.start.to_le_bytes());
        out.extend_from_slice(&word.end.to_le_bytes());
    }
    Some(())
}

struct Reader<'a> {
    bytes: &'a [u8],
    offset: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, len: usize) -> Option<&'a [u8]> {
        let end = self.offset.checked_add(len)?;
        let slice = self.bytes.get(self.offset..end)?;
        self.offset = end;
        Some(slice)
    }

    fn u8(&mut self) -> Option<u8> {
        self.take(1)?.first().copied()
    }

    fn u16(&mut self) -> Option<u16> {
        Some(u16::from_le_bytes(self.take(2)?.try_into().ok()?))
    }

    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }

    fn u64(&mut self) -> Option<u64> {
        Some(u64::from_le_bytes(self.take(8)?.try_into().ok()?))
    }

    fn f64(&mut self) -> Option<f64> {
        let value = f64::from_le_bytes(self.take(8)?.try_into().ok()?);
        value.is_finite().then_some(value)
    }

    fn text(&mut self) -> Option<String> {
        let len = self.u32()? as usize;
        if len > MAX_TEXT_BYTES {
            return None;
        }
        std::str::from_utf8(self.take(len)?).ok().map(str::to_owned)
    }

    fn words(&mut self, text: &str) -> Option<Vec<LyricWord>> {
        let char_count = text.chars().count();
        let word_count = self.u32()? as usize;
        if word_count > MAX_WORDS_PER_LINE {
            return None;
        }
        let mut words = Vec::with_capacity(word_count);
        for _ in 0..word_count {
            let char_start = usize::try_from(self.u64()?).ok()?;
            let char_end = usize::try_from(self.u64()?).ok()?;
            let start = self.f64()?;
            let end = self.f64()?;
            if char_start > char_end || char_end > char_count || end < start {
                return None;
            }
            words.push(LyricWord {
                char_start,
                char_end,
                start,
                end,
            });
        }
        Some(words)
    }

    fn is_finished(&self) -> bool {
        self.offset == self.bytes.len()
    }
}

pub(super) fn decode_entry(expected_key: &str, bytes: &[u8]) -> Option<CachedEntry> {
    let mut reader = Reader { bytes, offset: 0 };
    if reader.take(MAGIC.len())? != MAGIC {
        return None;
    }
    let key_len = reader.u32()? as usize;
    if key_len == 0 || key_len > MAX_KEY_BYTES {
        return None;
    }
    let key = std::str::from_utf8(reader.take(key_len)?).ok()?;
    if key != expected_key {
        return None;
    }
    let fetched_secs = reader.u64()?;
    let fetched_at = UNIX_EPOCH.checked_add(Duration::from_secs(fetched_secs))?;
    let source_len = reader.u16()? as usize;
    if source_len > MAX_SOURCE_BYTES {
        return None;
    }
    let source = if source_len == 0 {
        None
    } else {
        Some(
            std::str::from_utf8(reader.take(source_len)?)
                .ok()?
                .to_owned(),
        )
    };

    let status = match reader.u8()? {
        TAG_INSTRUMENTAL => LyricsStatus::Instrumental,
        TAG_READY => {
            let word_synced = match reader.u8()? {
                0 => false,
                1 => true,
                _ => return None,
            };
            let line_count = reader.u32()? as usize;
            if line_count > MAX_LINES {
                return None;
            }
            let mut lines = Vec::with_capacity(line_count);
            for _ in 0..line_count {
                let start = reader.f64()?;
                let end = reader.f64()?;
                if end < start {
                    return None;
                }
                let text = reader.text()?;
                let words = reader.words(&text)?;
                let backing = match reader.u8()? {
                    0 => None,
                    1 => {
                        let backing_text = reader.text()?;
                        let backing_words = reader.words(&backing_text)?;
                        Some(BackingVocal {
                            text: backing_text,
                            words: backing_words,
                        })
                    }
                    _ => return None,
                };
                lines.push(LyricLine {
                    text,
                    start,
                    end,
                    words,
                    backing,
                });
            }
            LyricsStatus::Ready(Lyrics { lines, word_synced })
        }
        _ => return None,
    };
    reader.is_finished().then_some(CachedEntry {
        status,
        fetched_at,
        source,
    })
}
