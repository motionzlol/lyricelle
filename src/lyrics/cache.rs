//! On-disk cache for fetched lyrics.
//!
//! Successful lookups (`Ready` and `Instrumental`) are written to
//! `~/Library/Caches/lyricelle/lyrics/` as one small binary file per track key.
//! Each entry records when it was fetched and which provider supplied it, so
//! line-synced entries can be revalidated later. The format is versioned and
//! validated on read; anything unexpected is treated as a cache miss so corrupt
//! or stale entries can never break playback.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use super::model::{LyricLine, LyricWord, Lyrics};
use super::service::LyricsStatus;

const MAGIC: &[u8; 9] = b"LYRCACHE2";
const TAG_READY: u8 = 0;
const TAG_INSTRUMENTAL: u8 = 1;
const MAX_KEY_BYTES: usize = 4096;
const MAX_SOURCE_BYTES: usize = 64;
const MAX_FILE_BYTES: u64 = 8 * 1024 * 1024;
const MAX_LINES: usize = 10_000;
const MAX_WORDS_PER_LINE: usize = 10_000;
const MAX_TEXT_BYTES: usize = 64 * 1024;
const MAX_DISK_ENTRIES: usize = 256;

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// A persisted lyric entry plus the metadata needed to decide whether it
/// should be refreshed.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct CachedEntry {
    pub(crate) status: LyricsStatus,
    pub(crate) fetched_at: SystemTime,
    pub(crate) source: Option<String>,
}

/// Directory that holds persisted lyric entries, when a home directory is known.
fn cache_dir() -> Option<PathBuf> {
    let home = std::env::var_os("HOME")?;
    if home.is_empty() {
        return None;
    }
    Some(
        PathBuf::from(home)
            .join("Library")
            .join("Caches")
            .join("lyricelle")
            .join("lyrics"),
    )
}

/// Returns a previously stored entry for `key`, if the cache has a valid entry.
pub(crate) fn load(key: &str) -> Option<CachedEntry> {
    let dir = cache_dir()?;
    load_from(&dir, key)
}

/// Persists `status` for `key`. Only `Ready` and `Instrumental` are stored;
/// transient statuses are ignored. Failures are silent (the cache is an
/// optimization, never a requirement).
pub(crate) fn store(
    key: &str,
    status: &LyricsStatus,
    source: Option<&str>,
    fetched_at: SystemTime,
) {
    let Some(dir) = cache_dir() else {
        return;
    };
    store_in(&dir, key, status, source, fetched_at);
}

fn load_from(dir: &Path, key: &str) -> Option<CachedEntry> {
    let path = entry_path(dir, key);
    let metadata = fs::metadata(&path).ok()?;
    if !metadata.is_file() || metadata.len() > MAX_FILE_BYTES {
        return None;
    }
    let bytes = fs::read(&path).ok()?;
    decode_entry(key, &bytes)
}

fn store_in(
    dir: &Path,
    key: &str,
    status: &LyricsStatus,
    source: Option<&str>,
    fetched_at: SystemTime,
) {
    let Some(bytes) = encode_entry(key, status, source, fetched_at) else {
        return;
    };
    if bytes.len() as u64 > MAX_FILE_BYTES || fs::create_dir_all(dir).is_err() {
        return;
    }
    let path = entry_path(dir, key);
    let sequence = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let temp = dir.join(format!(
        ".{}.{}.{}.tmp",
        file_stem(key),
        std::process::id(),
        sequence
    ));
    if fs::write(&temp, &bytes).is_ok() && fs::rename(&temp, &path).is_ok() {
        prune(dir);
    } else {
        let _ = fs::remove_file(&temp);
    }
}

/// Keeps the on-disk cache bounded by dropping the oldest files.
fn prune(dir: &Path) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<(SystemTime, PathBuf)> = entries
        .filter_map(|entry| {
            let entry = entry.ok()?;
            let path = entry.path();
            let name = path.file_name()?.to_str()?;
            if !name.ends_with(".lyr") {
                return None;
            }
            let modified = entry
                .metadata()
                .and_then(|metadata| metadata.modified())
                .unwrap_or(SystemTime::UNIX_EPOCH);
            Some((modified, path))
        })
        .collect();
    if files.len() <= MAX_DISK_ENTRIES {
        return;
    }
    files.sort_by_key(|(modified, _)| *modified);
    let remove_count = files.len() - MAX_DISK_ENTRIES;
    for (_, path) in files.into_iter().take(remove_count) {
        let _ = fs::remove_file(path);
    }
}

fn file_stem(key: &str) -> String {
    format!("{:016x}", hash_key(key))
}

fn entry_path(dir: &Path, key: &str) -> PathBuf {
    dir.join(format!("{}.lyr", file_stem(key)))
}

/// FNV-1a 64-bit hash; only used to derive a stable filename for a track key.
fn hash_key(key: &str) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in key.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

fn encode_entry(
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
                    || line.words.len() > MAX_WORDS_PER_LINE
                {
                    return None;
                }
                out.extend_from_slice(&line.start.to_le_bytes());
                out.extend_from_slice(&line.end.to_le_bytes());
                let text_len = u32::try_from(line.text.len()).ok()?;
                out.extend_from_slice(&text_len.to_le_bytes());
                out.extend_from_slice(line.text.as_bytes());
                let char_count = line.text.chars().count();
                let word_count = u32::try_from(line.words.len()).ok()?;
                out.extend_from_slice(&word_count.to_le_bytes());
                for word in &line.words {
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
            }
        }
        _ => return None,
    }
    Some(out)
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

    fn is_finished(&self) -> bool {
        self.offset == self.bytes.len()
    }
}

fn decode_entry(expected_key: &str, bytes: &[u8]) -> Option<CachedEntry> {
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
                let text_len = reader.u32()? as usize;
                if text_len > MAX_TEXT_BYTES {
                    return None;
                }
                let text = std::str::from_utf8(reader.take(text_len)?).ok()?.to_owned();
                let char_count = text.chars().count();
                let word_count = reader.u32()? as usize;
                if word_count > MAX_WORDS_PER_LINE {
                    return None;
                }
                let mut words = Vec::with_capacity(word_count);
                for _ in 0..word_count {
                    let char_start = usize::try_from(reader.u64()?).ok()?;
                    let char_end = usize::try_from(reader.u64()?).ok()?;
                    let start = reader.f64()?;
                    let end = reader.f64()?;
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
                lines.push(LyricLine {
                    text,
                    start,
                    end,
                    words,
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

#[cfg(test)]
mod tests {
    use super::{decode_entry, encode_entry, hash_key, load_from, store_in};
    use crate::lyrics::model::{LyricLine, LyricWord, Lyrics};
    use crate::lyrics::service::LyricsStatus;
    use std::fs;
    use std::path::PathBuf;
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    fn sample_lyrics(word_synced: bool) -> Lyrics {
        Lyrics {
            word_synced,
            lines: vec![LyricLine {
                text: "hello world".into(),
                start: 1.5,
                end: 4.25,
                words: vec![
                    LyricWord {
                        char_start: 0,
                        char_end: 5,
                        start: 1.5,
                        end: 2.5,
                    },
                    LyricWord {
                        char_start: 6,
                        char_end: 11,
                        start: 2.75,
                        end: 4.25,
                    },
                ],
            }],
        }
    }

    fn fetched_at() -> SystemTime {
        UNIX_EPOCH + Duration::from_secs(1_700_000_000)
    }

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "lyricelle-cache-test-{}-{name}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn roundtrips_word_synced_lyrics_with_metadata() {
        let key = "hello\u{1f}world\u{1f}album\u{1f}200";
        let status = LyricsStatus::Ready(sample_lyrics(true));
        let encoded = encode_entry(key, &status, Some("lrc.red"), fetched_at()).unwrap();
        let decoded = decode_entry(key, &encoded).unwrap();
        assert_eq!(decoded.status, status);
        assert_eq!(decoded.fetched_at, fetched_at());
        assert_eq!(decoded.source.as_deref(), Some("lrc.red"));
    }

    #[test]
    fn roundtrips_line_synced_entries_for_later_upgrades() {
        let key = "track";
        let status = LyricsStatus::Ready(sample_lyrics(false));
        let encoded = encode_entry(key, &status, Some("LRCLIB"), fetched_at()).unwrap();
        let decoded = decode_entry(key, &encoded).unwrap();
        assert!(matches!(decoded.status, LyricsStatus::Ready(ref l) if !l.word_synced));
        assert_eq!(decoded.fetched_at, fetched_at());
        assert_eq!(decoded.source.as_deref(), Some("LRCLIB"));

        let encoded = encode_entry(key, &status, None, fetched_at()).unwrap();
        assert_eq!(decode_entry(key, &encoded).unwrap().source, None);
    }

    #[test]
    fn roundtrips_instrumental() {
        let key = "track";
        let encoded = encode_entry(key, &LyricsStatus::Instrumental, None, fetched_at()).unwrap();
        let decoded = decode_entry(key, &encoded).unwrap();
        assert_eq!(decoded.status, LyricsStatus::Instrumental);
        assert_eq!(decoded.source, None);
    }

    #[test]
    fn skips_transient_statuses() {
        assert!(encode_entry("key", &LyricsStatus::Idle, None, fetched_at()).is_none());
        assert!(encode_entry("key", &LyricsStatus::Loading, None, fetched_at()).is_none());
        assert!(encode_entry("key", &LyricsStatus::Unavailable, None, fetched_at()).is_none());
        assert!(encode_entry("key", &LyricsStatus::Failed, None, fetched_at()).is_none());
        assert!(encode_entry("", &LyricsStatus::Instrumental, None, fetched_at()).is_none());
        assert!(encode_entry(
            "key",
            &LyricsStatus::Instrumental,
            Some(&"x".repeat(65)),
            fetched_at()
        )
        .is_none());
    }

    #[test]
    fn rejects_wrong_key_truncation_and_garbage() {
        let key = "key";
        let encoded = encode_entry(key, &LyricsStatus::Instrumental, None, fetched_at()).unwrap();
        assert!(decode_entry("other", &encoded).is_none());
        assert!(decode_entry(key, &encoded[..encoded.len() - 1]).is_none());
        assert!(decode_entry(key, b"not a cache entry").is_none());

        let mut old_format = encoded.clone();
        old_format[..9].copy_from_slice(b"LYRCACHE1");
        assert!(decode_entry(key, &old_format).is_none());

        let mut trailing = encoded.clone();
        trailing.push(0);
        assert!(decode_entry(key, &trailing).is_none());
    }

    #[test]
    fn rejects_invalid_timing_and_ranges() {
        let key = "key";
        let mut bad = sample_lyrics(true);
        bad.lines[0].words[0].end = f64::NAN;
        assert!(encode_entry(key, &LyricsStatus::Ready(bad), None, fetched_at()).is_none());

        let mut bad = sample_lyrics(true);
        bad.lines[0].words[0].char_end = 99;
        assert!(encode_entry(key, &LyricsStatus::Ready(bad), None, fetched_at()).is_none());

        let mut bad = sample_lyrics(true);
        bad.lines[0].end = 0.5;
        assert!(encode_entry(key, &LyricsStatus::Ready(bad), None, fetched_at()).is_none());

        let mut bad = sample_lyrics(true);
        bad.lines[0].words[0].start = f64::INFINITY;
        assert!(encode_entry(key, &LyricsStatus::Ready(bad), None, fetched_at()).is_none());
    }

    #[test]
    fn prune_removes_the_oldest_entries() {
        use super::{prune, MAX_DISK_ENTRIES};
        use std::time::{Duration, SystemTime};

        let dir = temp_dir("prune");
        let total = MAX_DISK_ENTRIES + 4;
        for index in 0..total {
            let path = dir.join(format!("x{index}.lyr"));
            let file = fs::File::create(&path).unwrap();
            file.set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(index as u64))
                .unwrap();
        }
        fs::write(dir.join("keep.tmp"), b"not an entry").unwrap();

        prune(&dir);

        let remaining: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name.ends_with(".lyr"))
            .collect();
        assert_eq!(remaining.len(), MAX_DISK_ENTRIES);
        for index in 0..4 {
            assert!(!dir.join(format!("x{index}.lyr")).exists());
        }
        assert!(dir.join(format!("x{}.lyr", total - 1)).exists());
        assert!(dir.join("keep.tmp").exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn stores_and_loads_from_disk() {
        let dir = temp_dir("disk");
        let key = "hello\u{1f}world\u{1f}album\u{1f}200";
        let status = LyricsStatus::Ready(sample_lyrics(false));
        store_in(&dir, key, &status, Some("LRCLIB"), fetched_at());
        let loaded = load_from(&dir, key).unwrap();
        assert_eq!(loaded.status, status);
        assert_eq!(loaded.fetched_at, fetched_at());
        assert_eq!(loaded.source.as_deref(), Some("LRCLIB"));
        assert_eq!(load_from(&dir, "missing"), None);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn hash_is_stable_and_distinct() {
        assert_eq!(hash_key("abc"), hash_key("abc"));
        assert_ne!(hash_key("abc"), hash_key("abd"));
    }
}
