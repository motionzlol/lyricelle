//! Parsers that turn lrc.red TTML, Lyricsfile YAML (LRCLIB), and enhanced LRC
//! into the app's single word-timed lyric model.

mod backing;
mod finalize;
mod lrc;
mod lyricsfile;
mod ttml;

pub(crate) use lrc::parse_lrc;
pub(crate) use lyricsfile::parse_lyricsfile;
pub(crate) use ttml::parse_ttml;

use finalize::finalize;

#[derive(Clone, Debug)]
pub(super) struct RawWord {
    pub(super) char_start: usize,
    pub(super) char_end: usize,
    pub(super) start: Option<f64>,
    pub(super) end: Option<f64>,
}

#[derive(Clone, Debug)]
pub(super) struct RawLine {
    pub(super) text: String,
    pub(super) start: f64,
    pub(super) end: Option<f64>,
    pub(super) words: Vec<RawWord>,
    pub(super) word_level: bool,
    /// Backing-vocal phrases that play alongside this lead line.
    pub(super) backing: Vec<RawLine>,
}
