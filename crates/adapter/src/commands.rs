//! Playback commands from the app, forwarded through MediaRemote.

use std::ffi::c_int;
use std::io::{self, Read};
use std::ptr;
use std::sync::mpsc::Sender;

use crate::mediaremote::media_remote;

// MRMediaRemoteCommand values.
const COMMAND_TOGGLE_PLAY_PAUSE: c_int = 2;
const COMMAND_NEXT_TRACK: c_int = 4;
const COMMAND_PREVIOUS_TRACK: c_int = 5;

// Single-byte commands read from the app over stdin.
const WIRE_PREVIOUS: u8 = b'P';
const WIRE_TOGGLE_PLAY_PAUSE: u8 = b'T';
const WIRE_NEXT: u8 = b'N';

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PlaybackCommand {
    Previous,
    TogglePlayPause,
    Next,
}

impl PlaybackCommand {
    fn from_wire(byte: u8) -> Option<Self> {
        match byte {
            WIRE_PREVIOUS => Some(Self::Previous),
            WIRE_TOGGLE_PLAY_PAUSE => Some(Self::TogglePlayPause),
            WIRE_NEXT => Some(Self::Next),
            _ => None,
        }
    }

    fn remote_code(self) -> c_int {
        match self {
            Self::Previous => COMMAND_PREVIOUS_TRACK,
            Self::TogglePlayPause => COMMAND_TOGGLE_PLAY_PAUSE,
            Self::Next => COMMAND_NEXT_TRACK,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Previous => "previous",
            Self::TogglePlayPause => "toggle-play-pause",
            Self::Next => "next",
        }
    }
}

/// Sends one playback command through MediaRemote.
unsafe fn dispatch_command(command: PlaybackCommand) {
    let Some(remote) = media_remote() else {
        return;
    };
    let Some(send_command) = remote.send_command else {
        eprintln!("lyricelle adapter: MRMediaRemoteSendCommand is unavailable");
        return;
    };
    if !send_command(command.remote_code(), ptr::null_mut()) {
        eprintln!(
            "lyricelle adapter: MediaRemote rejected the {} command",
            command.name()
        );
    }
}

/// Reads single-byte playback commands from stdin until EOF. `wake` is
/// notified after each command so the poll loop can sample right away.
pub(super) fn spawn_command_reader(wake: Sender<()>) {
    let spawned = std::thread::Builder::new()
        .name("adapter-commands".to_owned())
        .spawn(move || {
            let stdin = io::stdin();
            let mut input = stdin.lock();
            let mut buffer = [0u8; 32];
            loop {
                match input.read(&mut buffer) {
                    Ok(0) => return,
                    Ok(count) => {
                        for &byte in &buffer[..count] {
                            if let Some(command) = PlaybackCommand::from_wire(byte) {
                                unsafe {
                                    dispatch_command(command);
                                }
                                let _ = wake.send(());
                            }
                        }
                    }
                    Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                    Err(_) => return,
                }
            }
        });
    if spawned.is_err() {
        eprintln!("lyricelle adapter: could not start the command reader");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_wire_commands() {
        assert_eq!(
            PlaybackCommand::from_wire(b'P'),
            Some(PlaybackCommand::Previous)
        );
        assert_eq!(
            PlaybackCommand::from_wire(b'T'),
            Some(PlaybackCommand::TogglePlayPause)
        );
        assert_eq!(
            PlaybackCommand::from_wire(b'N'),
            Some(PlaybackCommand::Next)
        );
        assert_eq!(PlaybackCommand::from_wire(b'X'), None);
        assert_eq!(PlaybackCommand::from_wire(0), None);
    }

    #[test]
    fn maps_to_mediaremote_command_codes() {
        assert_eq!(PlaybackCommand::Previous.remote_code(), 5);
        assert_eq!(PlaybackCommand::TogglePlayPause.remote_code(), 2);
        assert_eq!(PlaybackCommand::Next.remote_code(), 4);
    }
}
