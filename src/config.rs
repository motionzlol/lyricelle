//! Command-line configuration for Lyricelle.

pub(crate) const APP_NAME: &str = "lyricelle";
pub(crate) const DEFAULT_IDLE_TEXT: &str = "Nothing playing";

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Config {
    /// Text shown next to the placeholder cover when no music is playing.
    pub(crate) idle_text: String,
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
    let mut check_update = false;

    for arg in args {
        match arg.as_str() {
            "-h" | "--help" => return Ok(Command::Help),
            "--check-update" => check_update = true,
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
    }))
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
music-note icon also sits in the menu bar with Show, Check for Updates…, and
Quit items.

IDLE_TEXT is shown next to the placeholder cover when nothing is playing
(default: \"{DEFAULT_IDLE_TEXT}\").

Options:
  -h, --help      Show this help and exit
  --check-update  Check GitHub for a newer release and exit

Signals:
  SIGHUP, SIGINT, SIGTERM    Quit and remove the Touch Bar (Ctrl-C in a terminal)
  SIGUSR1                    Show the bar
  SIGUSR2                    Collapse the bar to the Control Strip
"
    )
}

#[cfg(test)]
mod tests {
    use super::{parse_args, Command, Config, DEFAULT_IDLE_TEXT};

    fn run(args: &[&str]) -> Result<Command, String> {
        parse_args(args.iter().map(|arg| (*arg).to_owned()))
    }

    fn idle_text_of(command: Command) -> String {
        match command {
            Command::Run(Config { idle_text }) => idle_text,
            Command::Help => panic!("expected Run, got Help"),
            Command::CheckUpdate => panic!("expected Run, got CheckUpdate"),
        }
    }

    #[test]
    fn defaults_to_nothing_playing() {
        assert_eq!(idle_text_of(run(&[]).unwrap()), DEFAULT_IDLE_TEXT);
        assert_eq!(idle_text_of(run(&[]).unwrap()), "Nothing playing");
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
