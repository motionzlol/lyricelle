//! Background lyrics lookup service with a per-track cache.

use std::collections::BTreeMap;
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use crate::config::APP_NAME;
use crate::now_playing::Track;
use crate::sync::lock_or_recover;

use super::cache::{self, CachedEntry};
use super::model::Lyrics;
use super::providers::{self, FetchResult};

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) enum LyricsStatus {
    #[default]
    Idle,
    Loading,
    Ready(Lyrics),
    Instrumental,
    /// The providers had no synced lyrics for this track.
    Unavailable,
    /// The lookup failed for a reason that may clear up (offline, timeout,
    /// rate-limit cooldown, ...). Never cached, and retried automatically.
    Failed,
}

/// What the caller should show right after asking for a track's lyrics.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Lookup {
    /// A worker is now fetching; show `Loading`.
    Started,
    /// Same track is already loading; keep the current display.
    Unchanged,
    /// Answer is immediately known (idle, or a cached result).
    Ready(LyricsStatus),
}

struct Retry {
    key: String,
    track: Track,
    duration: f64,
    /// Number of failed attempts so far (at least 1).
    attempts: u32,
    next_at: Instant,
}

#[derive(Default)]
struct Service {
    generation: u64,
    current_key: Option<String>,
    pending: Option<LyricsStatus>,
    cache: BTreeMap<String, CachedEntry>,
    retry: Option<Retry>,
}

static SERVICE: Mutex<Service> = Mutex::new(Service {
    generation: 0,
    current_key: None,
    pending: None,
    cache: BTreeMap::new(),
    retry: None,
});

const MAX_CACHE_ENTRIES: usize = 64;
/// Line-synced entries older than this are revalidated in the background so
/// they can upgrade to word-synced lyrics when a provider has them.
const LINE_SYNCED_REFRESH_INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);
const RETRY_BASE_SECONDS: u64 = 5;
const RETRY_MAX_SECONDS: u64 = 60;

fn retry_delay(attempts: u32) -> Duration {
    let exponent = attempts.saturating_sub(1).min(16);
    let seconds = RETRY_BASE_SECONDS
        .saturating_mul(1u64 << exponent)
        .min(RETRY_MAX_SECONDS);
    Duration::from_secs(seconds)
}

fn insert_cache(cache: &mut BTreeMap<String, CachedEntry>, key: String, entry: CachedEntry) {
    if cache.len() >= MAX_CACHE_ENTRIES && !cache.contains_key(&key) {
        cache.clear();
    }
    cache.insert(key, entry);
}

fn is_cacheable(status: &LyricsStatus) -> bool {
    matches!(
        status,
        LyricsStatus::Ready(_) | LyricsStatus::Instrumental | LyricsStatus::Unavailable
    )
}

fn is_storable_on_disk(status: &LyricsStatus) -> bool {
    matches!(status, LyricsStatus::Ready(_) | LyricsStatus::Instrumental)
}

/// How useful a cached result is: word-synced lyrics beat line-synced lyrics,
/// which beat an instrumental flag, which beats a definitive miss.
fn quality_rank(status: &LyricsStatus) -> u8 {
    match status {
        LyricsStatus::Ready(lyrics) if lyrics.word_synced => 3,
        LyricsStatus::Ready(_) => 2,
        LyricsStatus::Instrumental => 1,
        _ => 0,
    }
}

fn cached_rank(cache: &BTreeMap<String, CachedEntry>, key: &str) -> u8 {
    cache
        .get(key)
        .map_or(0, |entry| quality_rank(&entry.status))
}

fn needs_line_upgrade(entry: &CachedEntry, now: SystemTime) -> bool {
    matches!(&entry.status, LyricsStatus::Ready(lyrics) if !lyrics.word_synced)
        && now
            .duration_since(entry.fetched_at)
            .is_ok_and(|age| age >= LINE_SYNCED_REFRESH_INTERVAL)
}

impl Service {
    fn clear_track(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.current_key = None;
        self.pending = None;
        self.retry = None;
    }

    fn begin_request(&mut self, key: &str) -> u64 {
        self.generation = self.generation.wrapping_add(1);
        self.current_key = Some(key.to_owned());
        self.pending = None;
        self.retry = None;
        self.generation
    }

    /// Applies a normal lookup result and returns the entry that should be
    /// written to the disk cache, if any.
    #[allow(clippy::too_many_arguments)]
    fn complete_fetch(
        &mut self,
        key: &str,
        generation: u64,
        attempt: u32,
        result: FetchResult,
        fetched_at: SystemTime,
        now: Instant,
        track: &Track,
        duration: f64,
    ) -> Option<CachedEntry> {
        let is_current = self.generation == generation && self.current_key.as_deref() == Some(key);
        let key_is_current = self.current_key.as_deref() == Some(key);
        let incoming_rank = quality_rank(&result.status);
        let existing_rank = cached_rank(&self.cache, key);
        if is_current {
            match result.status {
                LyricsStatus::Failed => {
                    // A superseded worker may already have supplied usable
                    // lyrics for this key; do not replace them with an error.
                    if existing_rank > 0 {
                        return None;
                    }
                    let attempts = attempt.saturating_add(1);
                    self.pending = Some(LyricsStatus::Failed);
                    self.retry = Some(Retry {
                        key: key.to_owned(),
                        track: track.clone(),
                        duration,
                        attempts,
                        next_at: now + retry_delay(attempts),
                    });
                    return None;
                }
                status if is_cacheable(&status) => {
                    // Keep better lyrics if a superseded worker already cached
                    // them (for example word-synced over line-synced).
                    if existing_rank > incoming_rank {
                        return None;
                    }
                    let entry = CachedEntry {
                        status,
                        fetched_at,
                        source: result.source.map(str::to_owned),
                    };
                    insert_cache(&mut self.cache, key.to_owned(), entry.clone());
                    self.pending = Some(entry.status.clone());
                    self.retry = None;
                    return is_storable_on_disk(&entry.status).then_some(entry);
                }
                _ => return None,
            }
        }

        // A superseded worker may still supply useful positive lyrics, but it
        // must never cache a negative outcome for a track the user skipped.
        // Only replace entries of lower quality, and publish if the user has
        // meanwhile returned to this key (A → B → A).
        if incoming_rank == 0 || incoming_rank <= existing_rank {
            return None;
        }
        let entry = CachedEntry {
            status: result.status,
            fetched_at,
            source: result.source.map(str::to_owned),
        };
        insert_cache(&mut self.cache, key.to_owned(), entry.clone());
        if key_is_current {
            self.pending = Some(entry.status.clone());
            self.retry = None;
        }
        Some(entry)
    }

    /// Applies a background refresh of a cached line-synced entry. Only a
    /// word-synced result replaces the shown lyrics; anything else keeps the
    /// existing line-synced lyrics and (for repeated line-synced answers)
    /// resets the freshness clock.
    fn complete_revalidation(
        &mut self,
        key: &str,
        result: FetchResult,
        fetched_at: SystemTime,
    ) -> Option<CachedEntry> {
        // An upgrade is always safe to cache; publish it only while the bar is
        // showing this key, even if it was a superseded generation (A → B → A).
        let key_is_current = self.current_key.as_deref() == Some(key);
        match result.status {
            LyricsStatus::Ready(lyrics) if lyrics.word_synced => {
                let entry = CachedEntry {
                    status: LyricsStatus::Ready(lyrics),
                    fetched_at,
                    source: result.source.map(str::to_owned),
                };
                insert_cache(&mut self.cache, key.to_owned(), entry.clone());
                if key_is_current {
                    self.pending = Some(entry.status.clone());
                    self.retry = None;
                }
                Some(entry)
            }
            LyricsStatus::Ready(_) => {
                let mut entry = self.cache.get(key)?.clone();
                entry.fetched_at = fetched_at;
                insert_cache(&mut self.cache, key.to_owned(), entry.clone());
                Some(entry)
            }
            _ => {
                if let Some(entry) = self.cache.get_mut(key) {
                    entry.fetched_at = fetched_at;
                }
                None
            }
        }
    }

    fn take_due_retry(&mut self, now: Instant) -> Option<(Retry, u64)> {
        let due = self.retry.as_ref().is_some_and(|retry| {
            retry.next_at <= now && self.current_key.as_deref() == Some(retry.key.as_str())
        });
        if !due {
            return None;
        }
        let retry = self.retry.take()?;
        Some((retry, self.generation))
    }
}

/// Starts (or reuses) the lyrics lookup for `track`. `duration` is only used
/// for provider matching.
pub(crate) fn request(track: &Track, duration: f64) -> Lookup {
    if track.title.trim().is_empty() {
        lock_or_recover(&SERVICE).clear_track();
        return Lookup::Ready(LyricsStatus::Idle);
    }

    let duration_key = if duration.is_finite() && duration > 0.0 {
        duration.round() as i64
    } else {
        0
    };
    let key = format!(
        "{}\u{1f}{}\u{1f}{}\u{1f}{duration_key}",
        track.title.trim().to_lowercase(),
        track.artist.trim().to_lowercase(),
        track.album.trim().to_lowercase()
    );

    enum Next {
        Cached {
            entry: CachedEntry,
            revalidate: bool,
        },
        Fetch {
            generation: u64,
        },
    }

    let next = {
        let mut service = lock_or_recover(&SERVICE);
        if service.current_key.as_deref() == Some(key.as_str()) {
            return Lookup::Unchanged;
        }
        let generation = service.begin_request(&key);
        if let Some(entry) = service.cache.get(&key).cloned() {
            let revalidate = needs_line_upgrade(&entry, SystemTime::now());
            Next::Cached { entry, revalidate }
        } else {
            Next::Fetch { generation }
        }
    };

    match next {
        Next::Cached { entry, revalidate } => {
            if revalidate {
                spawn_revalidation(track, duration, &key);
            }
            Lookup::Ready(entry.status)
        }
        Next::Fetch { generation } => {
            // Read the disk cache without holding `SERVICE`, so a slow
            // filesystem can never block the main thread's lyrics updates.
            if let Some(entry) = cache::load(&key) {
                let revalidate = needs_line_upgrade(&entry, SystemTime::now());
                let is_current = {
                    let mut service = lock_or_recover(&SERVICE);
                    let is_current = service.generation == generation
                        && service.current_key.as_deref() == Some(key.as_str());
                    insert_cache(&mut service.cache, key.clone(), entry.clone());
                    is_current
                };
                if is_current && revalidate {
                    spawn_revalidation(track, duration, &key);
                }
                return if is_current {
                    Lookup::Ready(entry.status)
                } else {
                    Lookup::Unchanged
                };
            }

            spawn_fetch(track.clone(), duration, key, generation, 0);
            Lookup::Started
        }
    }
}

fn spawn_fetch(track: Track, duration: f64, key: String, generation: u64, attempt: u32) -> bool {
    let worker_track = track.clone();
    let worker_key = key.clone();
    let spawned = thread::Builder::new()
        .name("lyrics-fetch".to_owned())
        .spawn(move || {
            let result = providers::fetch(&worker_track, duration);
            eprintln!(
                "{APP_NAME}: lyrics: {} — {}: {}",
                worker_track.title, worker_track.artist, result.detail
            );
            let fetched_at = SystemTime::now();
            let now = Instant::now();
            let to_store = {
                let mut service = lock_or_recover(&SERVICE);
                service.complete_fetch(
                    &worker_key,
                    generation,
                    attempt,
                    result,
                    fetched_at,
                    now,
                    &worker_track,
                    duration,
                )
            };
            if let Some(entry) = to_store {
                cache::store(
                    &worker_key,
                    &entry.status,
                    entry.source.as_deref(),
                    entry.fetched_at,
                );
            }
        });
    if let Err(error) = spawned {
        eprintln!("{APP_NAME}: could not start the lyrics worker: {error}");
        let mut service = lock_or_recover(&SERVICE);
        let is_current = service.generation == generation
            && service.current_key.as_deref() == Some(key.as_str());
        if is_current {
            service.pending = Some(LyricsStatus::Failed);
            let attempts = attempt.saturating_add(1);
            service.retry = Some(Retry {
                key,
                track,
                duration,
                attempts,
                next_at: Instant::now() + retry_delay(attempts),
            });
        }
        false
    } else {
        true
    }
}

fn spawn_revalidation(track: &Track, duration: f64, key: &str) {
    let worker_track = track.clone();
    let worker_key = key.to_owned();
    let spawned = thread::Builder::new()
        .name("lyrics-refresh".to_owned())
        .spawn(move || {
            let result = providers::fetch(&worker_track, duration);
            eprintln!(
                "{APP_NAME}: lyrics refresh: {} — {}: {}",
                worker_track.title, worker_track.artist, result.detail
            );
            let fetched_at = SystemTime::now();
            let to_store = {
                let mut service = lock_or_recover(&SERVICE);
                service.complete_revalidation(&worker_key, result, fetched_at)
            };
            if let Some(entry) = to_store {
                cache::store(
                    &worker_key,
                    &entry.status,
                    entry.source.as_deref(),
                    entry.fetched_at,
                );
            }
        });
    if let Err(error) = spawned {
        eprintln!("{APP_NAME}: could not start the lyrics refresh: {error}");
    }
}

/// Takes the newest finished lookup, if any.
pub(crate) fn take_update() -> Option<LyricsStatus> {
    lock_or_recover(&SERVICE).pending.take()
}

/// Retries a transiently failed lookup once its backoff has elapsed, as long
/// as the track is still the current one. Called from the main-loop tick.
pub(crate) fn maybe_retry() {
    let job = {
        let mut service = lock_or_recover(&SERVICE);
        service.take_due_retry(Instant::now())
    };
    let Some((retry, generation)) = job else {
        return;
    };
    spawn_fetch(
        retry.track,
        retry.duration,
        retry.key,
        generation,
        retry.attempts,
    );
}

/// Cancels any in-flight lookup and clears the cache.
pub(crate) fn stop() {
    let mut service = lock_or_recover(&SERVICE);
    service.generation = service.generation.wrapping_add(1);
    service.current_key = None;
    service.pending = None;
    service.cache.clear();
    service.retry = None;
}

#[cfg(test)]
mod tests {
    use super::{
        needs_line_upgrade, retry_delay, CachedEntry, LyricsStatus, Retry, Service,
        LINE_SYNCED_REFRESH_INTERVAL,
    };
    use crate::lyrics::model::{LyricLine, LyricWord, Lyrics};
    use crate::lyrics::providers::FetchResult;
    use crate::now_playing::Track;
    use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

    fn track() -> Track {
        Track {
            title: "Song".into(),
            artist: "Artist".into(),
            ..Track::default()
        }
    }

    fn lyrics(word_synced: bool) -> Lyrics {
        Lyrics {
            word_synced,
            lines: vec![LyricLine {
                text: "hello".into(),
                start: 1.0,
                end: 2.0,
                words: vec![LyricWord {
                    char_start: 0,
                    char_end: 5,
                    start: 1.0,
                    end: 2.0,
                }],
                backing: None,
            }],
        }
    }

    fn result(status: LyricsStatus, source: Option<&'static str>) -> FetchResult {
        FetchResult {
            status,
            detail: String::new(),
            source,
        }
    }

    fn fetched_at() -> SystemTime {
        UNIX_EPOCH + Duration::from_secs(1_700_000_000)
    }

    fn current_service(key: &str) -> Service {
        Service {
            generation: 7,
            current_key: Some(key.to_owned()),
            ..Service::default()
        }
    }

    #[test]
    fn retry_delay_backs_off_and_caps() {
        assert_eq!(retry_delay(1), Duration::from_secs(5));
        assert_eq!(retry_delay(2), Duration::from_secs(10));
        assert_eq!(retry_delay(3), Duration::from_secs(20));
        assert_eq!(retry_delay(4), Duration::from_secs(40));
        assert_eq!(retry_delay(5), Duration::from_secs(60));
        assert_eq!(retry_delay(20), Duration::from_secs(60));
    }

    #[test]
    fn transient_failure_is_not_cached_and_recovers_on_a_later_attempt() {
        let mut service = current_service("track");
        let start = Instant::now();
        let track = track();

        let stored = service.complete_fetch(
            "track",
            7,
            0,
            result(LyricsStatus::Failed, None),
            fetched_at(),
            start,
            &track,
            200.0,
        );
        assert!(stored.is_none());
        assert_eq!(service.pending, Some(LyricsStatus::Failed));
        assert!(service.cache.is_empty());
        let retry = service.retry.as_ref().expect("retry scheduled");
        assert_eq!(retry.attempts, 1);
        assert_eq!(retry.next_at, start + Duration::from_secs(5));

        assert!(service.take_due_retry(start).is_none());
        let (retry, generation) = service
            .take_due_retry(start + Duration::from_secs(5))
            .expect("retry due");
        assert_eq!(generation, 7);
        assert_eq!(retry.key, "track");
        assert_eq!(retry.attempts, 1);
        assert!(service.retry.is_none());

        let ready = LyricsStatus::Ready(lyrics(true));
        let stored = service.complete_fetch(
            "track",
            7,
            retry.attempts,
            result(ready.clone(), Some("lrc.red")),
            fetched_at(),
            start + Duration::from_secs(6),
            &track,
            200.0,
        );
        let stored = stored.expect("word-synced lyrics should be persisted");
        assert_eq!(stored.status, ready);
        assert_eq!(stored.source.as_deref(), Some("lrc.red"));
        assert_eq!(service.pending, Some(ready));
        assert!(service.cache.contains_key("track"));
        assert!(service.retry.is_none());
    }

    #[test]
    fn stale_workers_never_cache_negative_results() {
        let mut service = current_service("new-track");
        let track = track();
        let start = Instant::now();

        for status in [LyricsStatus::Failed, LyricsStatus::Unavailable] {
            let stored = service.complete_fetch(
                "old-track",
                6,
                0,
                result(status, None),
                fetched_at(),
                start,
                &track,
                200.0,
            );
            assert!(stored.is_none());
        }
        assert!(service.pending.is_none());
        assert!(service.cache.is_empty());
        assert!(service.retry.is_none());

        let ready = LyricsStatus::Ready(lyrics(true));
        let stored = service.complete_fetch(
            "old-track",
            6,
            0,
            result(ready.clone(), Some("LyricsPlus")),
            fetched_at(),
            start,
            &track,
            200.0,
        );
        assert_eq!(stored.map(|entry| entry.status), Some(ready));
        assert!(service.pending.is_none());
        assert!(service.cache.contains_key("old-track"));
    }

    #[test]
    fn definitive_misses_are_cached_without_retrying() {
        let mut service = current_service("track");
        let stored = service.complete_fetch(
            "track",
            7,
            0,
            result(LyricsStatus::Unavailable, None),
            fetched_at(),
            Instant::now(),
            &track(),
            200.0,
        );
        assert!(stored.is_none());
        assert_eq!(service.pending, Some(LyricsStatus::Unavailable));
        assert!(service.cache.contains_key("track"));
        assert!(service.retry.is_none());
    }

    #[test]
    fn line_synced_cache_entries_become_stale_and_upgrade_to_word_synced() {
        let line_entry = CachedEntry {
            status: LyricsStatus::Ready(lyrics(false)),
            fetched_at: fetched_at(),
            source: Some("LyricsPlus".into()),
        };
        assert!(!needs_line_upgrade(&line_entry, fetched_at()));
        assert!(!needs_line_upgrade(
            &line_entry,
            fetched_at() + LINE_SYNCED_REFRESH_INTERVAL - Duration::from_secs(1)
        ));
        assert!(needs_line_upgrade(
            &line_entry,
            fetched_at() + LINE_SYNCED_REFRESH_INTERVAL
        ));
        let word_entry = CachedEntry {
            status: LyricsStatus::Ready(lyrics(true)),
            ..line_entry.clone()
        };
        assert!(!needs_line_upgrade(
            &word_entry,
            fetched_at() + LINE_SYNCED_REFRESH_INTERVAL * 10
        ));
        let instrumental = CachedEntry {
            status: LyricsStatus::Instrumental,
            ..line_entry.clone()
        };
        assert!(!needs_line_upgrade(
            &instrumental,
            fetched_at() + LINE_SYNCED_REFRESH_INTERVAL * 10
        ));

        let mut service = current_service("track");
        service.cache.insert("track".into(), line_entry.clone());
        let later = fetched_at() + LINE_SYNCED_REFRESH_INTERVAL;
        let upgraded = LyricsStatus::Ready(lyrics(true));
        let stored = service
            .complete_revalidation("track", result(upgraded.clone(), Some("lrc.red")), later)
            .expect("upgrade persisted");
        assert_eq!(stored.status, upgraded);
        assert_eq!(stored.source.as_deref(), Some("lrc.red"));
        assert_eq!(service.pending, Some(upgraded.clone()));
        assert_eq!(
            service.cache.get("track").map(|e| &e.status),
            Some(&upgraded)
        );
        assert!(matches!(upgraded, LyricsStatus::Ready(ref l) if l.word_synced));
    }

    #[test]
    fn revalidation_keeps_line_synced_lyrics_when_no_upgrade_is_found() {
        let line_entry = CachedEntry {
            status: LyricsStatus::Ready(lyrics(false)),
            fetched_at: fetched_at(),
            source: Some("LyricsPlus".into()),
        };
        let mut service = current_service("track");
        service.cache.insert("track".into(), line_entry.clone());
        let later = fetched_at() + LINE_SYNCED_REFRESH_INTERVAL;

        let stored = service.complete_revalidation(
            "track",
            result(line_entry.status.clone(), Some("LyricsPlus")),
            later,
        );
        let stored = stored.expect("refreshed entry persisted");
        assert_eq!(stored.status, line_entry.status);
        assert_eq!(stored.fetched_at, later);
        assert!(service.pending.is_none());

        let stored = service.complete_revalidation(
            "track",
            result(LyricsStatus::Failed, None),
            later + Duration::from_secs(1),
        );
        assert!(stored.is_none());
        let cached = service.cache.get("track").unwrap();
        assert_eq!(cached.status, line_entry.status);
        assert_eq!(cached.fetched_at, later + Duration::from_secs(1));
        assert!(service.pending.is_none());
    }

    #[test]
    fn a_revalidation_upgrade_surfaces_when_the_key_is_current_again() {
        let mut service = Service::default();
        service.begin_request("track");
        service.begin_request("other");
        service.begin_request("track");
        service.cache.insert(
            "track".into(),
            CachedEntry {
                status: LyricsStatus::Ready(lyrics(false)),
                fetched_at: fetched_at(),
                source: Some("LyricsPlus".into()),
            },
        );
        let upgraded = LyricsStatus::Ready(lyrics(true));
        let stored = service
            .complete_revalidation(
                "track",
                result(upgraded.clone(), Some("lrc.red")),
                fetched_at() + LINE_SYNCED_REFRESH_INTERVAL,
            )
            .expect("upgrade persisted");
        assert_eq!(stored.status, upgraded);
        assert_eq!(service.pending, Some(upgraded));
    }

    #[test]
    fn beginning_a_new_request_clears_retry_state() {
        let mut service = current_service("track");
        service.retry = Some(Retry {
            key: "track".into(),
            track: track(),
            duration: 200.0,
            attempts: 1,
            next_at: Instant::now(),
        });
        let old_generation = service.generation;
        let new_generation = service.begin_request("other");
        assert_eq!(new_generation, old_generation.wrapping_add(1));
        assert!(service.retry.is_none());
        assert!(service.pending.is_none());
        assert_eq!(service.current_key.as_deref(), Some("other"));
        assert!(service
            .take_due_retry(Instant::now() + Duration::from_secs(10))
            .is_none());
    }

    #[test]
    fn stale_positive_results_upgrade_the_cache_and_surface_when_current() {
        let mut service = Service::default();
        let old_generation = service.begin_request("track");
        service.begin_request("other");
        service.begin_request("track");
        service.cache.insert(
            "track".into(),
            CachedEntry {
                status: LyricsStatus::Unavailable,
                fetched_at: fetched_at(),
                source: None,
            },
        );

        let ready = LyricsStatus::Ready(lyrics(true));
        let stored = service
            .complete_fetch(
                "track",
                old_generation,
                0,
                result(ready.clone(), Some("LyricsPlus")),
                fetched_at(),
                Instant::now(),
                &track(),
                200.0,
            )
            .expect("better late result should be kept");
        assert_eq!(stored.status, ready);
        assert_eq!(
            service.cache.get("track").map(|entry| &entry.status),
            Some(&ready)
        );
        assert_eq!(service.pending, Some(ready));
    }

    #[test]
    fn stale_results_never_downgrade_better_cached_lyrics() {
        let mut service = Service::default();
        let old_generation = service.begin_request("track");
        service.begin_request("other");
        let current_generation = service.begin_request("track");
        assert_ne!(old_generation, current_generation);

        let word = LyricsStatus::Ready(lyrics(true));
        service.cache.insert(
            "track".into(),
            CachedEntry {
                status: word.clone(),
                fetched_at: fetched_at(),
                source: Some("lrc.red".into()),
            },
        );
        let line = LyricsStatus::Ready(lyrics(false));
        let stored = service.complete_fetch(
            "track",
            old_generation,
            0,
            result(line, Some("LyricsPlus")),
            fetched_at(),
            Instant::now(),
            &track(),
            200.0,
        );
        assert!(stored.is_none());
        assert_eq!(
            service.cache.get("track").map(|entry| &entry.status),
            Some(&word)
        );
        assert!(service.pending.is_none());

        // A current-generation line-synced reply must not overwrite the better
        // word-synced lyrics a superseded worker already cached either.
        let stored = service.complete_fetch(
            "track",
            current_generation,
            0,
            result(LyricsStatus::Ready(lyrics(false)), Some("LyricsPlus")),
            fetched_at(),
            Instant::now(),
            &track(),
            200.0,
        );
        assert!(stored.is_none());
        assert_eq!(
            service.cache.get("track").map(|entry| &entry.status),
            Some(&word)
        );
        assert!(service.pending.is_none());
    }

    #[test]
    fn a_current_failure_does_not_hide_cached_lyrics() {
        let mut service = current_service("track");
        let word = LyricsStatus::Ready(lyrics(true));
        service.cache.insert(
            "track".into(),
            CachedEntry {
                status: word.clone(),
                fetched_at: fetched_at(),
                source: Some("lrc.red".into()),
            },
        );
        let stored = service.complete_fetch(
            "track",
            7,
            0,
            result(LyricsStatus::Failed, None),
            fetched_at(),
            Instant::now(),
            &track(),
            200.0,
        );
        assert!(stored.is_none());
        assert!(service.pending.is_none());
        assert!(service.retry.is_none());
        assert_eq!(
            service.cache.get("track").map(|entry| &entry.status),
            Some(&word)
        );
    }
}
