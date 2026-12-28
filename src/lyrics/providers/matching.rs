//! Title/artist/duration matching for provider candidates.

use std::collections::HashSet;

use crate::now_playing::Track;

use super::Candidate;

/// Scores a provider hit against the playing track. Returns `None` when title
/// or artist clearly differs; duration reorders and rejects far-off versions.
pub(super) fn score_candidate(want: &Track, duration: f64, candidate: &Candidate) -> Option<f64> {
    let title = title_score(&want.title, &candidate.title)?;
    let artist = if want.artist.trim().is_empty() {
        if candidate.artist.trim().is_empty() {
            80.0
        } else {
            65.0
        }
    } else {
        artist_score(&want.artist, &candidate.artist)?
    };
    if title < 68.0 || artist < 65.0 {
        return None;
    }

    let mut total = title + artist * 0.9;
    if duration.is_finite() && duration >= 1.0 && candidate.duration >= 1.0 {
        let difference = (duration - candidate.duration).abs();
        if difference > 20.0 {
            return None;
        }
        total -= difference * 3.0;
    }
    Some(total)
}

fn title_score(want: &str, candidate: &str) -> Option<f64> {
    let want_full = normalize(want);
    let candidate_full = normalize(candidate);
    if want_full.is_empty() || candidate_full.is_empty() {
        return None;
    }
    if want_full == candidate_full {
        return Some(100.0);
    }

    let want_core = title_core(want);
    let candidate_core = title_core(candidate);
    if !want_core.is_empty() && want_core == candidate_core {
        return Some(96.0);
    }

    let want_tokens = tokens(&want_full);
    let candidate_tokens = tokens(&candidate_full);
    let jaccard = jaccard(&want_tokens, &candidate_tokens);
    let want_core_tokens = tokens(&want_core);
    let candidate_core_tokens = tokens(&candidate_core);
    if is_subset(&want_core_tokens, &candidate_core_tokens)
        || is_subset(&candidate_core_tokens, &want_core_tokens)
    {
        return Some(78.0 + 10.0 * jaccard);
    }
    if jaccard >= 0.5 {
        return Some(55.0 + 30.0 * jaccard);
    }
    None
}

fn artist_score(want: &str, candidate: &str) -> Option<f64> {
    let want_full = normalize(want);
    let candidate_full = normalize(candidate);
    if want_full.is_empty() || candidate_full.is_empty() {
        return None;
    }
    if want_full == candidate_full {
        return Some(100.0);
    }
    let want_primary = normalize(artist_primary(want));
    let candidate_primary = normalize(artist_primary(candidate));
    if !want_primary.is_empty() && want_primary == candidate_primary {
        return Some(95.0);
    }
    if contains_words(&want_full, &candidate_full)
        || contains_words(&candidate_full, &want_full)
        || contains_words(&want_primary, &candidate_primary)
        || contains_words(&candidate_primary, &want_primary)
    {
        return Some(80.0);
    }
    let jaccard = jaccard(&tokens(&want_full), &tokens(&candidate_full));
    if jaccard >= 0.5 {
        return Some(50.0 + 40.0 * jaccard);
    }
    None
}

fn normalize(text: &str) -> String {
    let mut normalized = String::with_capacity(text.len());
    let mut pending_space = false;
    for character in text.chars().flat_map(char::to_lowercase) {
        if character == '&' {
            if pending_space && !normalized.is_empty() {
                normalized.push(' ');
            }
            normalized.push_str("and ");
            pending_space = false;
        } else if character.is_alphanumeric() {
            if pending_space && !normalized.is_empty() {
                normalized.push(' ');
            }
            normalized.push(character);
            pending_space = false;
        } else if character == '\'' || character == '\u{2019}' {
            // "don't" and "dont" should compare equal.
        } else {
            pending_space = true;
        }
    }
    normalized.trim_end().to_owned()
}

fn title_core(text: &str) -> String {
    let lower = text.trim().to_lowercase();
    let mut end = lower.len();
    for separator in [" (", " [", " - ", " – ", " — ", " feat", " featuring"] {
        if let Some(position) = lower.find(separator) {
            end = end.min(position);
        }
    }
    let core = lower[..end].trim();
    normalize(if core.is_empty() { &lower } else { core })
}

fn artist_primary(text: &str) -> &str {
    let trimmed = text.trim();
    let lower = trimmed.to_lowercase();
    let mut end = trimmed.len();
    for separator in [" feat", " featuring", " with ", " & ", ", "] {
        if let Some(position) = lower.find(separator) {
            if position > 0 {
                end = end.min(position);
            }
        }
    }
    trimmed[..end].trim()
}

fn tokens(normalized: &str) -> HashSet<&str> {
    normalized.split_whitespace().collect()
}

fn jaccard(left: &HashSet<&str>, right: &HashSet<&str>) -> f64 {
    if left.is_empty() || right.is_empty() {
        return 0.0;
    }
    let intersection = left.intersection(right).count() as f64;
    let union = left.union(right).count() as f64;
    intersection / union
}

fn is_subset(left: &HashSet<&str>, right: &HashSet<&str>) -> bool {
    !left.is_empty() && left.is_subset(right)
}

fn contains_words(haystack: &str, needle: &str) -> bool {
    if haystack.len() < 3 || needle.len() < 3 {
        return false;
    }
    let haystack_tokens: HashSet<&str> = haystack.split_whitespace().collect();
    let needle_tokens: HashSet<&str> = needle.split_whitespace().collect();
    needle_tokens.is_subset(&haystack_tokens)
}

#[cfg(test)]
mod tests {
    use super::{score_candidate, Candidate};
    use crate::now_playing::Track;

    fn track(title: &str, artist: &str) -> Track {
        Track {
            title: title.into(),
            artist: artist.into(),
            ..Track::default()
        }
    }

    fn candidate(title: &str, artist: &str, duration: f64) -> Candidate {
        Candidate {
            title: title.into(),
            artist: artist.into(),
            duration,
        }
    }

    #[test]
    fn accepts_exact_title_artist_and_closest_duration() {
        let want = track("Heathens", "twenty one pilots");
        let top = candidate("Heathens", "twenty one pilots", 195.92);
        let other_pressing = candidate("Heathens", "twenty one pilots", 203.0);
        let far_live = candidate(
            "Heathens (Live in Mexico City)",
            "twenty one pilots",
            253.76,
        );
        let top_score = score_candidate(&want, 196.58, &top).unwrap();
        let other_score = score_candidate(&want, 196.58, &other_pressing).unwrap();
        assert!(top_score > other_score);
        assert_eq!(score_candidate(&want, 196.58, &far_live), None);
    }

    #[test]
    fn accepts_remastered_suffix_and_version_dash() {
        let want = track("Bohemian Rhapsody - 2011 Remaster", "Queen");
        let candidate = candidate("Bohemian Rhapsody (Remastered 2011)", "Queen", 356.52);
        assert!(score_candidate(&want, 355.8, &candidate).is_some());
    }

    #[test]
    fn rejects_cover_by_another_artist() {
        let want = track("In My Room", "Insane Clown Posse");
        let tribute = candidate("In My Room", "Murder City No Stars", 222.25);
        assert_eq!(score_candidate(&want, 231.1, &tribute), None);
        let soundalike = candidate("In My Room - Sound-A-Like", "Studio Group", 218.75);
        assert_eq!(score_candidate(&want, 231.1, &soundalike), None);
    }

    #[test]
    fn rejects_a_different_song_by_the_same_artist() {
        let want = track("Trashbag", "Black Kray");
        let other = candidate("Trashbag Baby", "SWMRS", 197.17);
        assert_eq!(score_candidate(&want, 239.0, &other), None);
        let pony = candidate("Light in the Attic", "Trashbag Ponchos", 140.6);
        assert_eq!(score_candidate(&want, 239.0, &pony), None);
    }

    #[test]
    fn handles_featured_artists_and_ampersands() {
        let want = track("All The Stars", "Kendrick Lamar & SZA");
        let hit = candidate("All the Stars (with SZA)", "Kendrick Lamar", 230.0);
        assert!(score_candidate(&want, 232.0, &hit).is_some());

        let want = track("Don't Stop Me Now", "Queen");
        let hit = candidate("Dont Stop Me Now", "Queen", 209.0);
        assert!(score_candidate(&want, 209.0, &hit).is_some());
    }

    #[test]
    fn rejects_wildly_different_durations() {
        let want = track("In My Room", "Frank Ocean");
        let short = candidate("In My Room", "Frank Ocean", 100.0);
        assert_eq!(score_candidate(&want, 133.7, &short), None);
    }
}
