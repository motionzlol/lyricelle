//! Lyricelle: word-by-word lyrics on the MacBook Touch Bar.
//!
//! This crate intentionally has no third-party dependencies. See README.md and
//! docs/architecture.md for the module map, now-playing bridge, and lyrics
//! pipeline.

#[cfg(not(target_os = "macos"))]
compile_error!("Lyricelle only supports macOS.");

mod app;
mod config;
mod display;
mod lyrics;
mod menubar;
mod now_playing;
mod objc;
mod settings;
mod signals;
mod sync;
mod touchbar;
mod update;

use std::process::ExitCode;

use config::Command;

fn main() -> ExitCode {
    let command = match config::parse_args(std::env::args().skip(1)) {
        Ok(command) => command,
        Err(message) => {
            eprintln!("{}: {message}\n\n{}", config::APP_NAME, config::usage());
            return ExitCode::from(2);
        }
    };

    let config = match command {
        Command::Help => {
            print!("{}", config::usage());
            return ExitCode::SUCCESS;
        }
        Command::CheckUpdate => return update::run_cli_check(),
        Command::Run(config) => config,
    };

    match unsafe { app::run(config) } {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("{}: {message}", config::APP_NAME);
            ExitCode::FAILURE
        }
    }
}
