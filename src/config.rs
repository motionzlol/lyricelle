//! Command-line configuration for Lyricelle.

pub(crate) const APP_NAME: &str = "lyricelle";
pub(crate) const DEFAULT_IDLE_TEXT: &str = "Nothing playing";

/// Where the lyrics are shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DisplayChoice {
    /// Touch Bar if the Mac has one, otherwise the menu bar.
    Auto,
    MenuBar,
    TouchBar,
    Both,
}

impl DisplayChoice {
    pub(crate) fn parse(value: &str) -> Option<Self> {
        match value {
            "auto" => Some(Self::Auto),
            "menubar" | "menu-bar" => Some(Self::MenuBar),
            "touchbar" | "touch-bar" => Some(Self::TouchBar),
            "both" => Some(Self::Both),
            _ => None,
        }
    }

    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::MenuBar => "menubar",
            Self::TouchBar => "touchbar",
            Self::Both => "both",
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Config {
    /// Text shown next to the placeholder cover when no music is playing.
    pub(crate) idle_text: String,
    /// `None` when `--display` was not passed, so the last mode picked from the
    /// menu bar (or `auto`) applies.
    pub(crate) display: Option<DisplayChoice>,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Command {
    Run(Config),
    CheckUpdate,
    Help,
}

/// Parses arguments after the executable name.
///
/// Lyricelle takes at most one positional argument: the idle text shown when
/// nothing is playing. With no argument it uses [`DEFAULT_IDLE_TEXT`].
pub(crate) fn parse_args<I>(args: I) -> Result<Command, String>
where
    I: IntoIterator<Item = String>,
{
    let mut idle_text: Option<String> = None;
    let mut display: Option<DisplayChoice> = None;
    let mut check_update = false;

    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-h" | "--help" => return Ok(Command::Help),
            "--check-update" => check_update = true,
            "--display" => {
                let value = args
                    .next()
                    .ok_or_else(|| "`--display` needs a value".to_owned())?;
                display = Some(parse_display(&value)?);
            }
            _ if arg.starts_with("--display=") => {
                display = Some(parse_display(&arg["--display=".len()..])?);
            }
            _ if arg.starts_with('-') && arg.len() > 1 => {
                return Err(format!("unknown option `{arg}`"));
            }
            _ => {
                if idle_text.is_some() {
                    return Err("expected at most one IDLE_TEXT argument".into());
                }
                if arg.is_empty() {
                    return Err("IDLE_TEXT must not be empty".into());
                }
                idle_text = Some(arg);
            }
        }
    }

    if check_update {
        if idle_text.is_some() {
            return Err("`--check-update` takes no other arguments".into());
        }
        return Ok(Command::CheckUpdate);
    }

    Ok(Command::Run(Config {
        idle_text: idle_text.unwrap_or_else(|| DEFAULT_IDLE_TEXT.to_owned()),
        display,
    }))
}

fn parse_display(value: &str) -> Result<DisplayChoice, String> {
    DisplayChoice::parse(value).ok_or_else(|| {
        format!("unknown display mode `{value}` (expected auto, menubar, touchbar, or both)")
    })
}

pub(crate) fn usage() -> String {
    format!(
        "\
Usage: {APP_NAME} [OPTIONS] [IDLE_TEXT]

Show the currently playing song on the MacBook Touch Bar: a small album cover
with the song title and artist at the far left, the current word-by-word lyric
line sweeping left to right in the middle, the elapsed/total time just left of
the close button, and a close button at the far right. Lyrics are fetched from
lrc.red first, with LRCLIB as fallback. Tap anywhere else on the bar to
play/pause, swipe right for the next track, or swipe left for the previous
track. The bar stays visible across apps; press the close button to collapse it
to the Control Strip, and press the music-note button there to reopen it. A
music-note icon also sits in the menu bar with Show, Check for Updates…,
Display, and Quit items.

On a Mac without a Touch Bar, the current lyric line is shown in the menu bar
instead, replacing the music note while a song is playing.

IDLE_TEXT is shown next to the placeholder cover when nothing is playing
(default: \"{DEFAULT_IDLE_TEXT}\").

Options:
  -h, --help         Show this help and exit
  --check-update     Check GitHub for a newer release and exit
  --display MODE     Where to show lyrics: auto, menubar, touchbar, or both
                     (default: auto, which picks the Touch Bar if this Mac has
                     one and the menu bar otherwise). The menu bar item's
                     Display submenu switches modes live and remembers the
                     choice; passing --display overrides it for this run.

Signals:
  SIGHUP, SIGINT, SIGTERM    Quit and remove the Touch Bar (Ctrl-C in a terminal)
  SIGUSR1                    Show the bar
  SIGUSR2                    Collapse the bar to the Control Strip
"
    )
}

#[cfg(test)]
mod tests {
    use super::{parse_args, Command, Config, DisplayChoice, DEFAULT_IDLE_TEXT};

    fn run(args: &[&str]) -> Result<Command, String> {
        parse_args(args.iter().map(|arg| (*arg).to_owned()))
    }

    fn config_of(command: Command) -> Config {
        match command {
            Command::Run(config) => config,
            Command::Help => panic!("expected Run, got Help"),
            Command::CheckUpdate => panic!("expected Run, got CheckUpdate"),
        }
    }

    fn idle_text_of(command: Command) -> String {
        config_of(command).idle_text
    }

    #[test]
    fn defaults_to_nothing_playing() {
        assert_eq!(idle_text_of(run(&[]).unwrap()), DEFAULT_IDLE_TEXT);
        assert_eq!(idle_text_of(run(&[]).unwrap()), "Nothing playing");
        assert_eq!(config_of(run(&[]).unwrap()).display, None);
    }

    #[test]
    fn accepts_one_word_or_phrase() {
        assert_eq!(idle_text_of(run(&["paused"]).unwrap()), "paused");
        assert_eq!(
            idle_text_of(run(&["nothing here"]).unwrap()),
            "nothing here"
        );
    }

    #[test]
    fn parses_display_modes() {
        let cases = [
            ("auto", DisplayChoice::Auto),
            ("menubar", DisplayChoice::MenuBar),
            ("touchbar", DisplayChoice::TouchBar),
            ("both", DisplayChoice::Both),
        ];
        for (value, expected) in cases {
            let split = config_of(run(&["--display", value]).unwrap());
            assert_eq!(split.display, Some(expected));
            let joined = config_of(run(&[&format!("--display={value}")]).unwrap());
            assert_eq!(joined.display, Some(expected));
        }
    }

    #[test]
    fn rejects_bad_display_modes() {
        assert!(run(&["--display", "side"])
            .unwrap_err()
            .contains("unknown display mode"));
        assert!(run(&["--display"]).unwrap_err().contains("needs a value"));
        assert!(run(&["--display="])
            .unwrap_err()
            .contains("unknown display mode"));
    }

    #[test]
    fn recognizes_help() {
        assert_eq!(run(&["-h"]).unwrap(), Command::Help);
        assert_eq!(run(&["--help"]).unwrap(), Command::Help);
    }

    #[test]
    fn recognizes_update_check() {
        assert_eq!(run(&["--check-update"]).unwrap(), Command::CheckUpdate);
        assert!(run(&["--check-update", "idle"])
            .unwrap_err()
            .contains("no other arguments"));
        assert!(run(&["idle", "--check-update"])
            .unwrap_err()
            .contains("no other arguments"));
    }

    #[test]
    fn rejects_unknown_options() {
        assert!(run(&["--loud"]).unwrap_err().contains("unknown option"));
    }

    #[test]
    fn rejects_extra_arguments() {
        assert!(run(&["one", "two"]).unwrap_err().contains("at most one"));
    }

    #[test]
    fn rejects_empty_text() {
        assert!(run(&[""]).unwrap_err().contains("must not be empty"));
    }
}
