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

pub(crate) const USER_AGENT: &str = concat!(
    "Lyricelle/",
    env!("CARGO_PKG_VERSION"),
    " (macOS Touch Bar lyrics)"
);
const JSON_ACCEPT: &str = "application/json";
const TEXT_ACCEPT: &str = "application/xml, text/xml, text/plain;q=0.9, */*;q=0.5";
const MAX_JSON_BYTES: usize = 16 * 1024 * 1024;
const MAX_TTML_BYTES: usize = 8 * 1024 * 1024;
const HTTP_TIMEOUT_SECS: u64 = 12;

pub(crate) struct FetchResult {
    pub(crate) status: LyricsStatus,
    pub(crate) detail: String,
    /// Provider name when `status` carries lyric data ("lrc.red" or "LRCLIB").
    pub(crate) source: Option<&'static str>,
}

/// HTTP statuses that can succeed if the lookup is tried again later.
pub(super) fn is_transient_status(status: u16) -> bool {
    status == 408 || status == 429 || status >= 500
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
    /// True when at least one request failed in a way that may succeed later.
    transient: bool,
    note: Option<String>,
}

impl ProviderResult {
    fn finish(self, provider: &'static str) -> FetchResult {
        if let Some(lyrics) = self.word_synced {
            FetchResult {
                detail: format!("word-synced, {} lines, from {provider}", lyrics.lines.len()),
                status: LyricsStatus::Ready(lyrics),
                source: Some(provider),
            }
        } else if let Some(lyrics) = self.line_synced {
            FetchResult {
                detail: format!(
                    "line-synced (no word timings), {} lines, from {provider}",
                    lyrics.lines.len()
                ),
                status: LyricsStatus::Ready(lyrics),
                source: Some(provider),
            }
        } else if self.instrumental {
            FetchResult {
                detail: format!("instrumental, from {provider}"),
                status: LyricsStatus::Instrumental,
                source: Some(provider),
            }
        } else {
            let detail = self
                .note
                .unwrap_or_else(|| format!("no match from {provider}"));
            if self.transient {
                FetchResult {
                    detail: format!("lookup failed ({detail})"),
                    status: LyricsStatus::Failed,
                    source: None,
                }
            } else {
                FetchResult {
                    detail,
                    status: LyricsStatus::Unavailable,
                    source: None,
                }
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
            source: None,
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

    let transient = lrc_red.transient || lrclib.transient;
    let mut notes = Vec::new();
    if let Some(note) = lrc_red.note {
        notes.push(format!("lrc.red: {note}"));
    }
    if let Some(note) = lrclib.note {
        notes.push(format!("LRCLIB: {note}"));
    }
    let detail = if notes.is_empty() {
        "no synced lyrics found".into()
    } else {
        format!("no synced lyrics found ({})", notes.join("; "))
    };
    if transient {
        FetchResult {
            detail: format!("lookup failed: {detail}"),
            status: LyricsStatus::Failed,
            source: None,
        }
    } else {
        FetchResult {
            detail,
            status: LyricsStatus::Unavailable,
            source: None,
        }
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

#[cfg(test)]
mod tests {
    use super::{is_transient_status, ProviderResult};
    use crate::lyrics::model::Lyrics;
    use crate::lyrics::service::LyricsStatus;

    fn lyrics(word_synced: bool) -> Lyrics {
        Lyrics {
            lines: Vec::new(),
            word_synced,
        }
    }

    #[test]
    fn classifies_transient_http_statuses() {
        assert!(is_transient_status(408));
        assert!(is_transient_status(429));
        assert!(is_transient_status(500));
        assert!(is_transient_status(503));
        assert!(!is_transient_status(200));
        assert!(!is_transient_status(404));
        assert!(!is_transient_status(400));
    }

    #[test]
    fn finish_separates_transient_failures_from_definitive_misses() {
        let transient = ProviderResult {
            note: Some("search failed (timeout)".into()),
            transient: true,
            ..ProviderResult::default()
        }
        .finish("lrc.red");
        assert_eq!(transient.status, LyricsStatus::Failed);
        assert_eq!(transient.source, None);
        assert!(transient.detail.contains("search failed"));

        let definitive = ProviderResult {
            note: Some("no matching track".into()),
            transient: false,
            ..ProviderResult::default()
        }
        .finish("LRCLIB");
        assert_eq!(definitive.status, LyricsStatus::Unavailable);
        assert_eq!(definitive.source, None);

        let line = ProviderResult {
            line_synced: Some(lyrics(false)),
            transient: true,
            ..ProviderResult::default()
        }
        .finish("lrc.red");
        assert!(matches!(line.status, LyricsStatus::Ready(ref l) if !l.word_synced));
        assert_eq!(line.source, Some("lrc.red"));

        let word = ProviderResult {
            word_synced: Some(lyrics(true)),
            ..ProviderResult::default()
        }
        .finish("LRCLIB");
        assert!(matches!(word.status, LyricsStatus::Ready(ref l) if l.word_synced));
        assert_eq!(word.source, Some("LRCLIB"));
    }

    #[test]
    fn user_agent_tracks_the_crate_version() {
        let expected = format!(
            "Lyricelle/{} (macOS Touch Bar lyrics)",
            env!("CARGO_PKG_VERSION")
        );
        assert_eq!(super::USER_AGENT, expected);
    }
}
