//! lrc.red lookups: search for candidates, then fetch word- or line-synced TTML.

use crate::now_playing::Track;

use crate::lyrics::http::{self, encode_component};
use crate::lyrics::json::{self, Value};
use crate::lyrics::parse::parse_ttml;

use super::{
    is_transient_status, number_field, score_candidate, string_field, Candidate, ProviderResult,
    HTTP_TIMEOUT_SECS, JSON_ACCEPT, MAX_JSON_BYTES, MAX_TTML_BYTES, TEXT_ACCEPT, USER_AGENT,
};

const MAX_LRCRED_CANDIDATES: usize = 3;

pub(super) fn fetch_lrc_red(want: &Track, duration: f64) -> ProviderResult {
    let mut result = ProviderResult::default();
    let query = format!("{} {}", want.title.trim(), want.artist.trim());
    let url = format!(
        "https://lrc.red/search.json?q={}",
        encode_component(query.trim())
    );
    let response = match http::get(
        &url,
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
    if response.status != 200 {
        result.note = Some(format!("search returned HTTP {}", response.status));
        result.transient = is_transient_status(response.status);
        return result;
    }
    let root = match json::parse(&response.body) {
        Ok(value) => value,
        Err(error) => {
            result.note = Some(format!("invalid search response ({error})"));
            result.transient = true;
            return result;
        }
    };
    let hits = root
        .get("hits")
        .and_then(Value::as_array)
        .unwrap_or_default();
    let mut candidates = Vec::new();
    for hit in hits {
        let Some(isrc) = hit.get("isrc").and_then(Value::as_str) else {
            continue;
        };
        let candidate = Candidate {
            title: string_field(hit, "title").to_owned(),
            artist: string_field(hit, "artist").to_owned(),
            duration: number_field(hit, "duration"),
        };
        if let Some(score) = score_candidate(want, duration, &candidate) {
            candidates.push((score, isrc.to_owned(), candidate));
        }
    }
    if candidates.is_empty() {
        result.note = Some("no matching track".into());
        return result;
    }
    candidates.sort_by(|a, b| b.0.total_cmp(&a.0));

    let mut tried = 0usize;
    for (_, isrc, _candidate) in candidates {
        if tried >= MAX_LRCRED_CANDIDATES {
            break;
        }
        if !valid_isrc(&isrc) {
            continue;
        }
        tried += 1;

        let metadata_url = format!("https://lrc.red/s/{isrc}.json");
        let metadata = match http::get(
            &metadata_url,
            USER_AGENT,
            JSON_ACCEPT,
            MAX_JSON_BYTES,
            HTTP_TIMEOUT_SECS,
        ) {
            Ok(response) if response.status == 200 => response,
            Ok(response) => {
                if is_transient_status(response.status) {
                    result.transient = true;
                }
                continue;
            }
            Err(_) => {
                result.transient = true;
                continue;
            }
        };
        let Ok(meta) = json::parse(&metadata.body) else {
            result.transient = true;
            continue;
        };
        let sync = string_field(&meta, "sync").to_ascii_lowercase();
        if sync != "word" && sync != "line" {
            continue;
        }

        let ttml_url = format!("https://lrc.red/s/{isrc}.ttml");
        let ttml = match http::get(
            &ttml_url,
            USER_AGENT,
            TEXT_ACCEPT,
            MAX_TTML_BYTES,
            HTTP_TIMEOUT_SECS,
        ) {
            Ok(response) if response.status == 200 => response,
            Ok(response) => {
                if is_transient_status(response.status) {
                    result.transient = true;
                }
                continue;
            }
            Err(_) => {
                result.transient = true;
                continue;
            }
        };
        let ttml = String::from_utf8_lossy(&ttml.body);
        let Ok(lyrics) = parse_ttml(&ttml, sync == "word") else {
            continue;
        };
        if sync == "word" {
            result.word_synced = Some(lyrics);
            return result;
        }
        if result.line_synced.is_none() {
            result.line_synced = Some(lyrics);
        }
    }

    if result.line_synced.is_none() && result.note.is_none() {
        result.note = Some("no lyric timing available".into());
    }
    result
}

fn valid_isrc(isrc: &str) -> bool {
    isrc.len() == 12 && isrc.bytes().all(|byte| byte.is_ascii_alphanumeric())
}
