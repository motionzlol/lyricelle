//! Tiny settings file for the display mode picked from the menu bar.
//!
//! Stored as plain `key=value` lines under
//! `~/Library/Application Support/lyricelle/settings`.

use std::fs;
use std::path::PathBuf;

use crate::config::{DisplayChoice, APP_NAME};

fn settings_path() -> Option<PathBuf> {
    let home = std::env::var_os("HOME")?;
    Some(
        PathBuf::from(home)
            .join("Library/Application Support")
            .join(APP_NAME)
            .join("settings"),
    )
}

/// Saved display choice, or `None` if nothing usable is on disk.
pub(crate) fn load_display() -> Option<DisplayChoice> {
    let text = fs::read_to_string(settings_path()?).ok()?;
    parse_display(&text)
}

pub(crate) fn save_display(choice: DisplayChoice) {
    let Some(path) = settings_path() else {
        return;
    };
    if let Some(dir) = path.parent() {
        if let Err(error) = fs::create_dir_all(dir) {
            eprintln!("{APP_NAME}: could not save display mode: {error}");
            return;
        }
    }
    if let Err(error) = fs::write(&path, format!("display={}\n", choice.name())) {
        eprintln!("{APP_NAME}: could not save display mode: {error}");
    }
}

fn parse_display(text: &str) -> Option<DisplayChoice> {
    for line in text.lines() {
        let line = line.trim();
        if let Some(value) = line.strip_prefix("display=") {
            return DisplayChoice::parse(value.trim());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::parse_display;
    use crate::config::DisplayChoice;

    #[test]
    fn reads_the_display_line() {
        assert_eq!(
            parse_display("display=menubar\n"),
            Some(DisplayChoice::MenuBar)
        );
        assert_eq!(parse_display("display=both"), Some(DisplayChoice::Both));
        assert_eq!(
            parse_display("other=1\n  display=touchbar \n"),
            Some(DisplayChoice::TouchBar)
        );
    }

    #[test]
    fn ignores_missing_or_unknown_values() {
        assert_eq!(parse_display(""), None);
        assert_eq!(parse_display("display=sideways\n"), None);
        assert_eq!(parse_display("other=1\n"), None);
    }

    #[test]
    fn names_round_trip_through_parse() {
        for choice in [
            DisplayChoice::Auto,
            DisplayChoice::MenuBar,
            DisplayChoice::TouchBar,
            DisplayChoice::Both,
        ] {
            assert_eq!(DisplayChoice::parse(choice.name()), Some(choice));
        }
    }
}
