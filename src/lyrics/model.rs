//! Lyric model and pure playback-time helpers.

/// How early a line starts sliding in before its first word.
pub(crate) const LINE_LEAD: f64 = 0.55;

/// Minimum instrumental gap length that shows the three-dot break.
pub(crate) const DOTS_MIN_GAP: f64 = 4.0;

/// Outro dot span used when the track duration is unknown.
const DOTS_UNKNOWN_DURATION: f64 = 20.0;

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct LyricWord {
    pub(crate) char_start: usize,
    pub(crate) char_end: usize,
    pub(crate) start: f64,
    pub(crate) end: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct LyricLine {
    pub(crate) text: String,
    pub(crate) start: f64,
    pub(crate) end: f64,
    pub(crate) words: Vec<LyricWord>,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub(crate) struct Lyrics {
    pub(crate) lines: Vec<LyricLine>,
    /// True when the source supplied or declared word-level timings.
    pub(crate) word_synced: bool,
}

/// What the lyric area should show at a given playback position.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum ActiveContent {
    Line(usize),
    /// Three-dot instrumental break whose fill spans `since..until`.
    Dots {
        since: f64,
        until: f64,
    },
}

impl Lyrics {
    /// Playback time at which line `index` may take over the display: up to
    /// `LINE_LEAD` seconds before it is sung, but never before every earlier
    /// line has finished.
    fn line_entry(&self, index: usize) -> f64 {
        let line = &self.lines[index];
        let lead_in = line.start - LINE_LEAD;
        if index == 0 {
            return lead_in;
        }
        let previous_end = self.lines[..index]
            .iter()
            .map(|line| line.end)
            .fold(0.0, f64::max);
        lead_in.max(previous_end)
    }

    /// Index of the line that owns `elapsed` seconds, ignoring dot breaks.
    pub(crate) fn active_line(&self, elapsed: f64) -> Option<usize> {
        if self.lines.is_empty() || !elapsed.is_finite() {
            return None;
        }
        let mut current = None;
        let mut max_end = 0.0f64;
        for (index, line) in self.lines.iter().enumerate() {
            let entry = if index == 0 {
                line.start - LINE_LEAD
            } else {
                (line.start - LINE_LEAD).max(max_end)
            };
            if index == 0 || elapsed >= entry {
                current = Some(index);
            } else {
                break;
            }
            max_end = max_end.max(line.end);
        }
        current
    }

    /// What should be on screen at `elapsed` seconds. `duration` is the track
    /// length, or zero when unknown.
    pub(crate) fn active_content(&self, elapsed: f64, duration: f64) -> Option<ActiveContent> {
        let index = self.active_line(elapsed)?;
        let line = &self.lines[index];

        if index == 0 && elapsed < self.line_entry(0) {
            if line.start >= DOTS_MIN_GAP {
                return Some(ActiveContent::Dots {
                    since: 0.0,
                    until: self.line_entry(0),
                });
            }
            return Some(ActiveContent::Line(0));
        }

        if elapsed >= line.end {
            if let Some(next) = self.lines.get(index + 1) {
                let gap = next.start - line.end;
                if gap >= DOTS_MIN_GAP {
                    return Some(ActiveContent::Dots {
                        since: line.end,
                        until: self.line_entry(index + 1),
                    });
                }
            } else {
                let outro_end = if duration.is_finite() && duration > 0.0 {
                    duration.max(line.end)
                } else {
                    line.end + DOTS_UNKNOWN_DURATION
                };
                if outro_end - line.end >= DOTS_MIN_GAP {
                    return Some(ActiveContent::Dots {
                        since: line.end,
                        until: outro_end,
                    });
                }
            }
        }

        Some(ActiveContent::Line(index))
    }
}

/// Linear fill progress across a dot break, clamped to 0..=1.
pub(crate) fn dots_progress(since: f64, until: f64, elapsed: f64) -> f64 {
    let span = until - since;
    if !span.is_finite() || span <= 0.0 {
        return if elapsed >= since { 1.0 } else { 0.0 };
    }
    ((elapsed - since) / span).clamp(0.0, 1.0)
}

/// Sweep head position in Unicode scalar values. It moves linearly through
/// each word and glides across spaces and pauses.
pub(crate) fn sweep_position(line: &LyricLine, elapsed: f64) -> f64 {
    let Some(first) = line.words.first() else {
        return 0.0;
    };
    if !elapsed.is_finite() {
        return 0.0;
    }

    let mut cursor_t = first.start;
    let mut cursor_c = first.char_start as f64;
    if elapsed <= cursor_t {
        return cursor_c;
    }

    for word in &line.words {
        if word.start > cursor_t {
            if elapsed < word.start {
                let fraction = ((elapsed - cursor_t) / (word.start - cursor_t)).clamp(0.0, 1.0);
                return cursor_c + (word.char_start as f64 - cursor_c) * fraction;
            }
            cursor_t = word.start;
        }
        if elapsed < word.end {
            let span = word.end - word.start;
            let fraction = if span > 0.0 {
                ((elapsed - word.start) / span).clamp(0.0, 1.0)
            } else {
                1.0
            };
            return word.char_start as f64
                + (word.char_end as f64 - word.char_start as f64) * fraction;
        }
        cursor_t = if word.end > cursor_t {
            word.end
        } else {
            cursor_t
        };
        cursor_c = word.char_end as f64;
    }
    cursor_c
}

#[cfg(test)]
mod tests {
    use super::{
        dots_progress, sweep_position, ActiveContent, LyricLine, LyricWord, Lyrics, LINE_LEAD,
    };

    fn line(start: f64, end: f64) -> LyricLine {
        LyricLine {
            text: String::new(),
            start,
            end,
            words: Vec::new(),
        }
    }

    #[test]
    fn chooses_the_line_that_should_be_on_screen() {
        let lyrics = Lyrics {
            lines: vec![line(10.0, 15.0), line(20.0, 25.0), line(30.0, 35.0)],
            word_synced: false,
        };
        assert_eq!(lyrics.active_line(0.0), Some(0));
        assert_eq!(lyrics.active_line(10.0), Some(0));
        assert_eq!(lyrics.active_line(19.44), Some(0));
        assert_eq!(lyrics.active_line(20.0 - LINE_LEAD), Some(1));
        assert_eq!(lyrics.active_line(25.0), Some(1));
        assert_eq!(lyrics.active_line(30.0 - LINE_LEAD + 0.01), Some(2));
        assert_eq!(lyrics.active_line(200.0), Some(2));
        assert_eq!(Lyrics::default().active_line(5.0), None);
    }

    #[test]
    fn next_line_never_cuts_off_the_previous_lines_last_word() {
        let lyrics = Lyrics {
            lines: vec![line(10.0, 15.0), line(15.04, 18.0)],
            word_synced: false,
        };
        assert_eq!(
            lyrics.active_content(14.6, 30.0),
            Some(ActiveContent::Line(0))
        );
        assert_eq!(
            lyrics.active_content(14.99, 30.0),
            Some(ActiveContent::Line(0))
        );
        assert_eq!(
            lyrics.active_content(15.0, 30.0),
            Some(ActiveContent::Line(1))
        );

        let short_pause = Lyrics {
            lines: vec![line(10.0, 15.0), line(15.3, 18.0)],
            word_synced: false,
        };
        assert_eq!(
            short_pause.active_content(14.99, 30.0),
            Some(ActiveContent::Line(0))
        );
        assert_eq!(
            short_pause.active_content(15.0, 30.0),
            Some(ActiveContent::Line(1))
        );

        let medium_pause = Lyrics {
            lines: vec![line(10.0, 15.0), line(17.0, 19.0)],
            word_synced: false,
        };
        assert_eq!(
            medium_pause.active_content(16.0, 30.0),
            Some(ActiveContent::Line(0))
        );
        assert_eq!(
            medium_pause.active_content(16.44, 30.0),
            Some(ActiveContent::Line(0))
        );
        assert_eq!(
            medium_pause.active_content(16.45, 30.0),
            Some(ActiveContent::Line(1))
        );
    }

    #[test]
    fn long_gaps_show_dots_and_short_gaps_hold_the_line() {
        let lyrics = Lyrics {
            lines: vec![
                line(8.0, 12.0),  // 8 s intro: dots first
                line(20.0, 22.0), // 8 s gap: dots between
                line(26.0, 28.0), // 4 s gap exactly: dots
                line(30.0, 32.0), // 2 s gap: hold line
                line(34.0, 36.0), // 2 s gap: hold line
            ],
            word_synced: false,
        };

        assert_eq!(
            lyrics.active_content(1.0, 50.0),
            Some(ActiveContent::Dots {
                since: 0.0,
                until: 8.0 - LINE_LEAD
            })
        );
        assert_eq!(
            lyrics.active_content(8.0 - LINE_LEAD, 50.0),
            Some(ActiveContent::Line(0))
        );
        assert_eq!(
            lyrics.active_content(12.0, 50.0),
            Some(ActiveContent::Dots {
                since: 12.0,
                until: 19.45
            })
        );
        assert_eq!(
            lyrics.active_content(20.0 - LINE_LEAD - 0.01, 50.0),
            Some(ActiveContent::Dots {
                since: 12.0,
                until: 19.45
            })
        );
        assert_eq!(
            lyrics.active_content(20.0 - LINE_LEAD, 50.0),
            Some(ActiveContent::Line(1))
        );
        assert_eq!(
            lyrics.active_content(22.2, 50.0),
            Some(ActiveContent::Dots {
                since: 22.0,
                until: 25.45
            })
        );
        assert_eq!(
            lyrics.active_content(28.5, 50.0),
            Some(ActiveContent::Line(2))
        );
        assert_eq!(
            lyrics.active_content(30.0 - LINE_LEAD, 50.0),
            Some(ActiveContent::Line(3))
        );
        assert_eq!(
            lyrics.active_content(36.0, 40.0),
            Some(ActiveContent::Dots {
                since: 36.0,
                until: 40.0
            })
        );
        assert_eq!(
            lyrics.active_content(36.0, 38.0),
            Some(ActiveContent::Line(4))
        );
        assert_eq!(
            lyrics.active_content(36.0, 0.0),
            Some(ActiveContent::Dots {
                since: 36.0,
                until: 56.0
            })
        );
        let short_intro = Lyrics {
            lines: vec![line(3.0, 5.0)],
            word_synced: false,
        };
        assert_eq!(
            short_intro.active_content(0.5, 10.0),
            Some(ActiveContent::Line(0))
        );
    }

    #[test]
    fn dots_fill_once_over_the_whole_gap_and_stay_filled() {
        assert_eq!(dots_progress(10.0, 30.0, 10.0), 0.0);
        assert_eq!(dots_progress(10.0, 30.0, 12.0), 0.1);
        assert_eq!(dots_progress(10.0, 30.0, 20.0), 0.5);
        assert_eq!(dots_progress(10.0, 30.0, 29.0), 0.95);
        assert_eq!(dots_progress(10.0, 30.0, 30.0), 1.0);
        assert_eq!(dots_progress(10.0, 30.0, 45.0), 1.0);
        assert_eq!(dots_progress(10.0, 10.0, 10.0), 1.0);
    }

    #[test]
    fn sweep_follows_words_and_glides_across_gaps() {
        let line = LyricLine {
            text: "ab cd".into(),
            start: 1.0,
            end: 5.0,
            words: vec![
                LyricWord {
                    char_start: 0,
                    char_end: 2,
                    start: 1.0,
                    end: 2.0,
                },
                LyricWord {
                    char_start: 3,
                    char_end: 5,
                    start: 3.0,
                    end: 4.0,
                },
            ],
        };
        assert_eq!(sweep_position(&line, 0.0), 0.0);
        assert_eq!(sweep_position(&line, 1.0), 0.0);
        assert!((sweep_position(&line, 1.5) - 1.0).abs() < 1e-9);
        assert!((sweep_position(&line, 2.0) - 2.0).abs() < 1e-9);
        assert!((sweep_position(&line, 2.5) - 2.5).abs() < 1e-9);
        assert!((sweep_position(&line, 3.0) - 3.0).abs() < 1e-9);
        assert!((sweep_position(&line, 3.5) - 4.0).abs() < 1e-9);
        assert!((sweep_position(&line, 4.0) - 5.0).abs() < 1e-9);
        assert_eq!(sweep_position(&line, 100.0), 5.0);
    }

    #[test]
    fn sweep_treats_line_level_words_as_one_linear_pass() {
        let line = LyricLine {
            text: "hello".into(),
            start: 10.0,
            end: 14.0,
            words: vec![LyricWord {
                char_start: 0,
                char_end: 5,
                start: 10.0,
                end: 14.0,
            }],
        };
        assert_eq!(sweep_position(&line, 9.0), 0.0);
        assert!((sweep_position(&line, 12.0) - 2.5).abs() < 1e-9);
        assert_eq!(sweep_position(&line, 14.0), 5.0);
    }
}
