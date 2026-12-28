//! Background lyrics lookup service with a per-track cache.

use std::collections::BTreeMap;
use std::sync::Mutex;
use std::thread;

use crate::config::APP_NAME;
use crate::now_playing::Track;
use crate::sync::lock_or_recover;

use super::model::Lyrics;
use super::providers;

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) enum LyricsStatus {
    #[default]
    Idle,
    Loading,
    Ready(Lyrics),
    Instrumental,
    Unavailable,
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

#[derive(Default)]
struct Service {
    generation: u64,
    current_key: Option<String>,
    pending: Option<LyricsStatus>,
    cache: BTreeMap<String, LyricsStatus>,
}

static SERVICE: Mutex<Service> = Mutex::new(Service {
    generation: 0,
    current_key: None,
    pending: None,
    cache: BTreeMap::new(),
});

const MAX_CACHE_ENTRIES: usize = 64;

/// Starts (or reuses) the lyrics lookup for `track`. `duration` is only used
/// for provider matching.
pub(crate) fn request(track: &Track, duration: f64) -> Lookup {
    if track.title.trim().is_empty() {
        let mut service = lock_or_recover(&SERVICE);
        service.generation = service.generation.wrapping_add(1);
        service.current_key = None;
        service.pending = None;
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

    let generation = {
        let mut service = lock_or_recover(&SERVICE);
        if service.current_key.as_deref() == Some(key.as_str()) {
            return Lookup::Unchanged;
        }
        service.generation = service.generation.wrapping_add(1);
        service.current_key = Some(key.clone());
        service.pending = None;
        if let Some(status) = service.cache.get(&key).cloned() {
            return Lookup::Ready(status);
        }
        service.generation
    };

    // Read the disk cache without holding `SERVICE`, so a slow filesystem can
    // never block the main thread's lyrics status updates.
    if let Some(status) = super::cache::load(&key) {
        let mut service = lock_or_recover(&SERVICE);
        let is_current = service.generation == generation
            && service.current_key.as_deref() == Some(key.as_str());
        if service.cache.len() >= MAX_CACHE_ENTRIES {
            service.cache.clear();
        }
        service.cache.insert(key, status.clone());
        return if is_current {
            Lookup::Ready(status)
        } else {
            Lookup::Unchanged
        };
    }

    let track = track.clone();
    let worker_key = key.clone();
    let spawned = thread::Builder::new()
        .name("lyrics-fetch".to_owned())
        .spawn(move || {
            let result = providers::fetch(&track, duration);
            eprintln!(
                "{APP_NAME}: lyrics: {} — {}: {}",
                track.title, track.artist, result.detail
            );

            let mut service = lock_or_recover(&SERVICE);
            let is_current = service.generation == generation
                && service.current_key.as_deref() == Some(worker_key.as_str());
            if is_current {
                service.pending = Some(result.status.clone());
            }
            let should_cache = is_current || !service.cache.contains_key(&worker_key);
            if should_cache {
                if service.cache.len() >= MAX_CACHE_ENTRIES {
                    service.cache.clear();
                }
                service
                    .cache
                    .insert(worker_key.clone(), result.status.clone());
            }
            drop(service);
            // Persist successful lookups so replays work offline across runs.
            super::cache::store(&worker_key, &result.status);
        });
    if let Err(error) = spawned {
        eprintln!("{APP_NAME}: could not start the lyrics worker: {error}");
        let mut service = lock_or_recover(&SERVICE);
        if service.generation == generation {
            service.pending = Some(LyricsStatus::Unavailable);
        }
    }
    Lookup::Started
}

/// Takes the newest finished lookup, if any.
pub(crate) fn take_update() -> Option<LyricsStatus> {
    lock_or_recover(&SERVICE).pending.take()
}

/// Cancels any in-flight lookup and clears the cache.
pub(crate) fn stop() {
    let mut service = lock_or_recover(&SERVICE);
    service.generation = service.generation.wrapping_add(1);
    service.current_key = None;
    service.pending = None;
    service.cache.clear();
}
