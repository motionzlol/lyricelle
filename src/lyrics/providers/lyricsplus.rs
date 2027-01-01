//! LyricsPlus (KPoe) lookups: one GET returns whichever upstream synced
//! best, word-timed when there is any. No auth needed.

use crate::now_playing::Track;

use crate::lyrics::http::{self, encode_component};
use crate::lyrics::json;
use crate::lyrics::parse::parse_kpoe;

use super::{
    is_transient_status, string_field, Candidate, ProviderResult, HTTP_TIMEOUT_SECS, JSON_ACCEPT,
    MAX_JSON_BYTES, USER_AGENT,
};

const KPOE_URL: &str = "https://lyricsplus.binimum.org/v2/lyrics/get";
const SOURCE_ORDER: &str = "apple,lyricsplus,musixmatch,spotify,qq,deezer,musixmatch-word";

pub(super) fn fetch_lyricsplus(want: &Track, duration: f64) -> ProviderResult {
    let mut result = ProviderResult::default();
    let mut url = format!(
        "{KPOE_URL}?title={}&artist={}&source={SOURCE_ORDER}",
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

    let metadata = root.get("metadata");
    let candidate = Candidate {
        title: metadata
            .map(|m| string_field(m, "title").to_owned())
            .unwrap_or_default(),
        artist: metadata
            .map(|m| string_field(m, "artist").to_owned())
            .unwrap_or_default(),
        duration: metadata
            .and_then(|m| m.get("totalDuration"))
            .and_then(|v| {
                v.as_f64()
                    .or_else(|| v.as_str().and_then(parse_total_duration))
            })
            .unwrap_or(0.0),
    };
    if super::score_candidate(want, duration, &candidate).is_none() {
        result.note = Some("no matching track".into());
        return result;
    }

    match parse_kpoe(&root) {
        Ok(lyrics) if lyrics.word_synced => result.word_synced = Some(lyrics),
        Ok(lyrics) => result.line_synced = Some(lyrics),
        Err(error) => result.note = Some(format!("invalid lyrics ({error})")),
    }
    result
}

// KPoe reports totalDuration as "m:ss.mmm" (or plain seconds upstream).
fn parse_total_duration(text: &str) -> Option<f64> {
    if let Some((minutes, seconds)) = text.split_once(':') {
        let minutes: f64 = minutes.trim().parse().ok()?;
        let seconds: f64 = seconds.trim().parse().ok()?;
        Some(minutes * 60.0 + seconds)
    } else {
        text.trim().parse().ok()
    }
}

#[cfg(test)]
mod tests {
    use super::parse_total_duration;

    #[test]
    fn reads_kpoe_total_duration() {
        assert_eq!(parse_total_duration("4:18.067"), Some(258.067));
        assert_eq!(parse_total_duration("0:07.500"), Some(7.5));
        assert_eq!(parse_total_duration("212.5"), Some(212.5));
        assert_eq!(parse_total_duration("nope"), None);
    }
}
