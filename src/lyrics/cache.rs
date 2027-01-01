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
use std::time::SystemTime;

mod codec;

use super::service::LyricsStatus;
use codec::{decode_entry, encode_entry};

const MAX_FILE_BYTES: u64 = 8 * 1024 * 1024;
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

#[cfg(test)]
mod tests {
    use super::codec::{decode_entry, encode_entry};
    use super::{hash_key, load_from, store_in};
    use crate::lyrics::model::{BackingVocal, LyricLine, LyricWord, Lyrics};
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
                backing: None,
            }],
        }
    }

    #[test]
    fn roundtrips_backing_vocal_lane_and_rejects_bad_ranges() {
        let key = "track";
        let mut lyrics = sample_lyrics(true);
        lyrics.lines[0].backing = Some(BackingVocal {
            text: "(ooh)".into(),
            words: vec![LyricWord {
                char_start: 0,
                char_end: 5,
                start: 1.75,
                end: 3.0,
            }],
        });
        let status = LyricsStatus::Ready(lyrics);
        let encoded = encode_entry(key, &status, Some("lrc.red"), fetched_at()).unwrap();
        let decoded = decode_entry(key, &encoded).unwrap();
        assert_eq!(decoded.status, status);
        assert!(decode_entry(key, &encoded[..encoded.len() - 1]).is_none());
        let mut corrupted = encoded.clone();
        *corrupted.last_mut().unwrap() ^= 0xff;
        assert!(decode_entry(key, &corrupted).is_none());

        let mut bad = sample_lyrics(true);
        bad.lines[0].backing = Some(BackingVocal {
            text: "(ooh)".into(),
            words: vec![LyricWord {
                char_start: 0,
                char_end: 6,
                start: 1.75,
                end: 3.0,
            }],
        });
        assert!(encode_entry(key, &LyricsStatus::Ready(bad), None, fetched_at()).is_none());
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
        let encoded = encode_entry(key, &status, Some("LyricsPlus"), fetched_at()).unwrap();
        let decoded = decode_entry(key, &encoded).unwrap();
        assert!(matches!(decoded.status, LyricsStatus::Ready(ref l) if !l.word_synced));
        assert_eq!(decoded.fetched_at, fetched_at());
        assert_eq!(decoded.source.as_deref(), Some("LyricsPlus"));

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
        old_format[..9].copy_from_slice(b"LYRCACHE2");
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
        store_in(&dir, key, &status, Some("LyricsPlus"), fetched_at());
        let loaded = load_from(&dir, key).unwrap();
        assert_eq!(loaded.status, status);
        assert_eq!(loaded.fetched_at, fetched_at());
        assert_eq!(loaded.source.as_deref(), Some("LyricsPlus"));
        assert_eq!(load_from(&dir, "missing"), None);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn hash_is_stable_and_distinct() {
        assert_eq!(hash_key("abc"), hash_key("abc"));
        assert_ne!(hash_key("abc"), hash_key("abd"));
    }
}
