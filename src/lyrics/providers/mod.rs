//! Lyrics lookup: lrc.red first (TTML), LRCLIB fallback (Lyricsfile, then LRC).

mod lrc_red;
mod lrclib;
mod matching;

use crate::lyrics::{Lyrics, LyricsStatus};
use crate::now_playing::Track;

use super::json::Value;
use lrc_red::fetch_lrc_red;
use lrclib::fetch_lrclib;
use matching::score_candidate;

pub(crate) const USER_AGENT: &str = "Lyricelle/0.1.0 (macOS Touch Bar lyrics)";
const JSON_ACCEPT: &str = "application/json";
const TEXT_ACCEPT: &str = "application/xml, text/xml, text/plain;q=0.9, */*;q=0.5";
const MAX_JSON_BYTES: usize = 16 * 1024 * 1024;
const MAX_TTML_BYTES: usize = 8 * 1024 * 1024;
const HTTP_TIMEOUT_SECS: u64 = 12;

pub(crate) struct FetchResult {
    pub(crate) status: LyricsStatus,
    pub(crate) detail: String,
}

#[derive(Clone, Debug, PartialEq)]
struct Candidate {
    title: String,
    artist: String,
    duration: f64,
}

#[derive(Default)]
struct ProviderResult {
    word_synced: Option<Lyrics>,
    line_synced: Option<Lyrics>,
    instrumental: bool,
    note: Option<String>,
}

impl ProviderResult {
    fn finish(self, provider: &str) -> FetchResult {
        if let Some(lyrics) = self.word_synced {
            FetchResult {
                detail: format!("word-synced, {} lines, from {provider}", lyrics.lines.len()),
                status: LyricsStatus::Ready(lyrics),
            }
        } else if let Some(lyrics) = self.line_synced {
            FetchResult {
                detail: format!(
                    "line-synced (no word timings), {} lines, from {provider}",
                    lyrics.lines.len()
                ),
                status: LyricsStatus::Ready(lyrics),
            }
        } else if self.instrumental {
            FetchResult {
                detail: format!("instrumental, from {provider}"),
                status: LyricsStatus::Instrumental,
            }
        } else {
            FetchResult {
                detail: self
                    .note
                    .unwrap_or_else(|| format!("no match from {provider}")),
                status: LyricsStatus::Unavailable,
            }
        }
    }
}

/// Fetches synced lyrics for `want`. Blocking; runs on the lyrics worker.
pub(crate) fn fetch(want: &Track, duration: f64) -> FetchResult {
    if want.title.trim().is_empty() {
        return FetchResult {
            detail: "idle".into(),
            status: LyricsStatus::Idle,
        };
    }

    let lrc_red = fetch_lrc_red(want, duration);
    if lrc_red.word_synced.is_some() {
        return ProviderResult {
            word_synced: lrc_red.word_synced,
            ..ProviderResult::default()
        }
        .finish("lrc.red");
    }

    let lrclib = fetch_lrclib(want, duration);
    if lrclib.word_synced.is_some() {
        return ProviderResult {
            word_synced: lrclib.word_synced,
            ..ProviderResult::default()
        }
        .finish("LRCLIB");
    }

    if let Some(lyrics) = lrc_red.line_synced {
        return ProviderResult {
            line_synced: Some(lyrics),
            ..ProviderResult::default()
        }
        .finish("lrc.red");
    }
    if let Some(lyrics) = lrclib.line_synced {
        return ProviderResult {
            line_synced: Some(lyrics),
            ..ProviderResult::default()
        }
        .finish("LRCLIB");
    }

    if lrc_red.instrumental {
        return ProviderResult {
            instrumental: true,
            ..ProviderResult::default()
        }
        .finish("lrc.red");
    }
    if lrclib.instrumental {
        return ProviderResult {
            instrumental: true,
            ..ProviderResult::default()
        }
        .finish("LRCLIB");
    }

    let mut notes = Vec::new();
    if let Some(note) = lrc_red.note {
        notes.push(format!("lrc.red: {note}"));
    }
    if let Some(note) = lrclib.note {
        notes.push(format!("LRCLIB: {note}"));
    }
    FetchResult {
        detail: if notes.is_empty() {
            "no synced lyrics found".into()
        } else {
            format!("no synced lyrics found ({})", notes.join("; "))
        },
        status: LyricsStatus::Unavailable,
    }
}

fn string_field<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or("")
}

fn number_field(value: &Value, key: &str) -> f64 {
    value
        .get(key)
        .and_then(Value::as_f64)
        .filter(|number| number.is_finite() && *number >= 0.0)
        .unwrap_or(0.0)
}
