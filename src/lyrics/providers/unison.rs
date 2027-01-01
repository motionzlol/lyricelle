//! Unison lookups: one GET, lyrics come back as TTML or LRC in the JSON. No auth.

use crate::now_playing::Track;

use crate::lyrics::http::{self, encode_component};
use crate::lyrics::json;
use crate::lyrics::parse::{parse_lrc, parse_ttml};

use super::{
    is_transient_status, string_field, Candidate, ProviderResult, HTTP_TIMEOUT_SECS, JSON_ACCEPT,
    MAX_JSON_BYTES, USER_AGENT,
};

const UNISON_URL: &str = "https://unison.boidu.dev/lyrics";

pub(super) fn fetch_unison(want: &Track, duration: f64) -> ProviderResult {
    let mut result = ProviderResult::default();
    let mut url = format!(
        "{UNISON_URL}?song={}&artist={}",
        encode_component(want.title.trim()),
        encode_component(want.artist.trim()),
    );
    if !want.album.trim().is_empty() {
        url.push_str(&format!("&album={}", encode_component(want.album.trim())));
    }
    if (1.0..=3600.0).contains(&duration) {
        url.push_str(&format!("&duration={}", duration.round() as i64));
    }

    let response = match http::get(
        &url,
        USER_AGENT,
        JSON_ACCEPT,
        MAX_JSON_BYTES,
        HTTP_TIMEOUT_SECS,
    ) {
        Ok(response) => response,
        Err(error) => {
            result.note = Some(format!("request failed ({error})"));
            result.transient = true;
            return result;
        }
    };
    if response.status == 404 {
        result.note = Some("no matching track".into());
        return result;
    }
    if response.status != 200 {
        result.note = Some(format!("lookup returned HTTP {}", response.status));
        result.transient = is_transient_status(response.status);
        return result;
    }

    let root = match json::parse(&response.body) {
        Ok(value) => value,
        Err(error) => {
            result.note = Some(format!("invalid response ({error})"));
            result.transient = true;
            return result;
        }
    };
    let Some(data) = root.get("data") else {
        result.note = Some("no matching track".into());
        return result;
    };
    let candidate = Candidate {
        title: string_field(data, "song").to_owned(),
        artist: string_field(data, "artist").to_owned(),
        duration: 0.0,
    };
    if super::score_candidate(want, duration, &candidate).is_none() {
        result.note = Some("no matching track".into());
        return result;
    }

    let format = string_field(data, "format").to_ascii_lowercase();
    let sync_type = string_field(data, "syncType").to_ascii_lowercase();
    let body = string_field(data, "lyrics");
    let word_hint = sync_type.contains("word") || sync_type.contains("rich");
    let parsed = match (format.as_str(), sync_type.as_str()) {
        ("ttml", _) => parse_ttml(body, word_hint),
        ("lrc", "plain") => {
            result.note = Some("no synced lyrics".into());
            return result;
        }
        ("lrc", _) => parse_lrc(body),
        _ => {
            result.note = Some("no synced lyrics".into());
            return result;
        }
    };
    match parsed {
        Ok(lyrics) if lyrics.word_synced => result.word_synced = Some(lyrics),
        Ok(lyrics) => result.line_synced = Some(lyrics),
        Err(error) => result.note = Some(format!("invalid lyrics ({error})")),
    }
    if result.word_synced.is_none() && result.line_synced.is_none() && result.note.is_none() {
        result.note = Some("no synced lyrics".into());
    }
    result
}
