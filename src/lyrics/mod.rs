//! Lyrics model, playback-time helpers, and the background lookup service.
//!
//! Lookups run on a worker thread; lrc.red is tried first, then LyricsPlus
//! and Unison. Results are cached per track and only the newest request may
//! publish an update.

mod cache;
pub(crate) mod http;
pub(crate) mod json;
mod model;
mod parse;
mod providers;
mod service;

pub(crate) use model::{
    dots_progress, sweep_position, ActiveContent, BackingVocal, LyricLine, LyricWord, Lyrics,
};
pub(crate) use service::{maybe_retry, request, stop, take_update, Lookup, LyricsStatus};
