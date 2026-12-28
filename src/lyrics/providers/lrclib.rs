//! LRCLIB lookups: exact get first, then search, honoring `Retry-After`.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::lyrics::Lyrics;
use crate::now_playing::Track;
use crate::sync::lock_or_recover;

use super::{
    is_transient_status, number_field, score_candidate, string_field, Candidate, ProviderResult,
    HTTP_TIMEOUT_SECS, JSON_ACCEPT, MAX_JSON_BYTES, USER_AGENT,
};
use crate::lyrics::http::{self, encode_component};
use crate::lyrics::json::{self, Value};
use crate::lyrics::parse::{parse_lrc, parse_lyricsfile};

const MAX_RETRY_AFTER_SECS: u64 = 120;
const MAX_LRCLIB_CANDIDATES: usize = 3;

/// Set while LRCLIB's `Retry-After` cooldown after a 429/503 is active.
static LRCLIB_COOLDOWN: Mutex<Option<Instant>> = Mutex::new(None);

fn cooldown_active(until: Option<Instant>, now: Instant) -> bool {
    matches!(until, Some(until) if now < until)
}

fn cooldown_until(now: Instant, retry_after: Option<u64>) -> (Instant, u64) {
    let seconds = retry_after.unwrap_or(1).clamp(1, MAX_RETRY_AFTER_SECS) + 1;
    (now + Duration::from_secs(seconds), seconds)
}

fn lrclib_cooling_down() -> bool {
    let mut guard = lock_or_recover(&LRCLIB_COOLDOWN);
    if cooldown_active(*guard, Instant::now()) {
        true
    } else {
        *guard = None;
        false
    }
}

/// Starts an LRCLIB cooldown and returns the wait in seconds.
fn lrclib_start_cooldown(retry_after: Option<u64>) -> u64 {
    let (until, seconds) = cooldown_until(Instant::now(), retry_after);
    *lock_or_recover(&LRCLIB_COOLDOWN) = Some(until);
    seconds
}

struct LrclibRecord {
    candidate: Candidate,
    instrumental: bool,
    has_word_sync: bool,
    lyricsfile: String,
    synced_lyrics: String,
}

impl LrclibRecord {
    fn from_value(value: &Value) -> Option<Self> {
        let title = string_field(value, "trackName");
        let artist = string_field(value, "artistName");
        if title.is_empty() && artist.is_empty() {
            return None;
        }
        Some(Self {
            candidate: Candidate {
                title: title.to_owned(),
                artist: artist.to_owned(),
                duration: number_field(value, "duration"),
            },
            instrumental: value
                .get("instrumental")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            has_word_sync: value
                .get("hasWordSync")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            lyricsfile: string_field(value, "lyricsfile").to_owned(),
            synced_lyrics: string_field(value, "syncedLyrics").to_owned(),
        })
    }

    fn parse(&self) -> Option<Lyrics> {
        if !self.lyricsfile.trim().is_empty() {
            if let Ok(lyrics) = parse_lyricsfile(&self.lyricsfile, self.has_word_sync) {
                return Some(lyrics);
            }
        }
        if !self.synced_lyrics.trim().is_empty() {
            if let Ok(lyrics) = parse_lrc(&self.synced_lyrics) {
                return Some(lyrics);
            }
        }
        None
    }
}

pub(super) fn fetch_lrclib(want: &Track, duration: f64) -> ProviderResult {
    let mut result = ProviderResult::default();
    if lrclib_cooling_down() {
        result.note = Some("waiting out a rate-limit cooldown".into());
        result.transient = true;
        return result;
    }

    let mut get_url = format!(
        "https://lrclib.net/api/get?artist_name={}&track_name={}",
        encode_component(want.artist.trim()),
        encode_component(want.title.trim())
    );
    if !want.album.trim().is_empty() {
        get_url.push_str(&format!(
            "&album_name={}",
            encode_component(want.album.trim())
        ));
    }
    if (1.0..=3600.0).contains(&duration) {
        get_url.push_str(&format!("&duration={}", duration.round() as i64));
    }

    match http::get(
        &get_url,
        USER_AGENT,
        JSON_ACCEPT,
        MAX_JSON_BYTES,
        HTTP_TIMEOUT_SECS,
    ) {
        Ok(response) if response.status == 200 => match json::parse(&response.body) {
            Ok(value) => {
                if let Some(record) = LrclibRecord::from_value(&value) {
                    if score_candidate(want, duration, &record.candidate).is_some() {
                        merge_lrclib_record(record, &mut result);
                        if result.word_synced.is_some()
                            || result.line_synced.is_some()
                            || result.instrumental
                        {
                            return result;
                        }
                    }
                }
            }
            Err(_) => result.transient = true,
        },
        Ok(response) if response.status == 404 => {}
        Ok(response) if response.status == 429 || response.status == 503 => {
            let wait = lrclib_start_cooldown(response.retry_after);
            result.note = Some(format!(
                "rate limited (HTTP {}); cooling down for {wait}s",
                response.status
            ));
            result.transient = true;
            return result;
        }
        Ok(response) => {
            result.note = Some(format!("get returned HTTP {}", response.status));
            result.transient = is_transient_status(response.status);
        }
        Err(error) => {
            result.note = Some(format!("request failed ({error})"));
            result.transient = true;
            return result;
        }
    }

    let mut search_url = format!(
        "https://lrclib.net/api/search?track_name={}",
        encode_component(want.title.trim())
    );
    if !want.artist.trim().is_empty() {
        search_url.push_str(&format!(
            "&artist_name={}",
            encode_component(want.artist.trim())
        ));
    }
    let response = match http::get(
        &search_url,
        USER_AGENT,
        JSON_ACCEPT,
        MAX_JSON_BYTES,
        HTTP_TIMEOUT_SECS,
    ) {
        Ok(response) => response,
        Err(error) => {
            result.note = Some(format!("search failed ({error})"));
            result.transient = true;
            return result;
        }
    };
    if response.status == 429 || response.status == 503 {
        let wait = lrclib_start_cooldown(response.retry_after);
        result.note = Some(format!(
            "rate limited (HTTP {}); cooling down for {wait}s",
            response.status
        ));
        result.transient = true;
        return result;
    }
    if response.status != 200 {
        result.note = Some(format!("search returned HTTP {}", response.status));
        result.transient = is_transient_status(response.status);
        return result;
    }
    let Ok(root) = json::parse(&response.body) else {
        result.note = Some("invalid search response".into());
        result.transient = true;
        return result;
    };
    let items = root.as_array().unwrap_or_default();
    let mut records = Vec::new();
    for item in items {
        let Some(record) = LrclibRecord::from_value(item) else {
            continue;
        };
        if let Some(score) = score_candidate(want, duration, &record.candidate) {
            records.push((score, record));
        }
    }
    if records.is_empty() {
        if result.note.is_none() {
            result.note = Some("no matching track".into());
        }
        return result;
    }
    records.sort_by(|a, b| b.0.total_cmp(&a.0));

    for (_, record) in records.into_iter().take(MAX_LRCLIB_CANDIDATES) {
        merge_lrclib_record(record, &mut result);
        if result.word_synced.is_some() {
            return result;
        }
    }
    if result.line_synced.is_none() && !result.instrumental && result.note.is_none() {
        result.note = Some("no lyric timing available".into());
    }
    result
}

fn merge_lrclib_record(record: LrclibRecord, result: &mut ProviderResult) {
    if record.instrumental && record.lyricsfile.trim().is_empty() {
        result.instrumental = true;
        return;
    }
    match record.parse() {
        Some(lyrics) if lyrics.word_synced => {
            result.word_synced = Some(lyrics);
        }
        Some(lyrics) => {
            if result.line_synced.is_none() {
                result.line_synced = Some(lyrics);
            }
        }
        None if record.instrumental => {
            result.instrumental = true;
        }
        None => {}
    }
}

#[cfg(test)]
mod tests {
    use super::{cooldown_active, cooldown_until, MAX_RETRY_AFTER_SECS};
    use std::time::{Duration, Instant};

    #[test]
    fn cooldown_expires_at_its_deadline() {
        let start = Instant::now();
        assert!(!cooldown_active(None, start));
        let until = start + Duration::from_secs(5);
        assert!(cooldown_active(Some(until), start));
        assert!(cooldown_active(Some(until), start + Duration::from_secs(4)));
        assert!(!cooldown_active(Some(until), until));
        assert!(!cooldown_active(
            Some(until),
            start + Duration::from_secs(6)
        ));
    }

    #[test]
    fn cooldown_duration_clamps_retry_after() {
        let now = Instant::now();
        let (until, seconds) = cooldown_until(now, None);
        assert_eq!(seconds, 2);
        assert_eq!(until, now + Duration::from_secs(2));

        let (_, seconds) = cooldown_until(now, Some(0));
        assert_eq!(seconds, 2);

        let (_, seconds) = cooldown_until(now, Some(30));
        assert_eq!(seconds, 31);

        let (_, seconds) = cooldown_until(now, Some(999));
        assert_eq!(seconds, MAX_RETRY_AFTER_SECS + 1);
    }
}
