//! Binary frame parsing for the now-playing helper stream.

use std::io::{self, Read};

use super::{PlaybackTiming, Track};

const FRAME_MAGIC: &[u8; 8] = b"LYRICE01";
const TIMING_MAGIC: &[u8; 8] = b"LYRITM02";
const MAX_TEXT_LEN: usize = 64 * 1024;
const MAX_ARTWORK_LEN: usize = 16 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct TimingFrame {
    pub(super) timing: PlaybackTiming,
    /// Shared monotonic-clock instant (nanoseconds) when `timing` was sampled.
    pub(super) captured_monotonic_ns: u64,
}

#[derive(Debug)]
pub(super) enum Incoming {
    Track(Track),
    Timing(TimingFrame),
}

/// Reads one binary frame. `Ok(None)` means the helper closed stdout cleanly.
pub(super) fn read_message(reader: &mut impl Read) -> io::Result<Option<Incoming>> {
    let mut magic = [0u8; 8];
    match reader.read_exact(&mut magic) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(error) => return Err(error),
    }

    match &magic {
        magic if magic == FRAME_MAGIC => {
            read_track(reader).map(|track| Some(Incoming::Track(track)))
        }
        magic if magic == TIMING_MAGIC => {
            read_timing(reader).map(|timing| Some(Incoming::Timing(timing)))
        }
        _ => Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "now-playing frame has a bad magic header",
        )),
    }
}

fn read_track(reader: &mut impl Read) -> io::Result<Track> {
    let mut length_bytes = [0u8; 16];
    reader.read_exact(&mut length_bytes)?;

    let mut lengths = [0usize; 4];
    let (chunks, _) = length_bytes.as_chunks::<4>();
    for (index, chunk) in chunks.iter().enumerate() {
        lengths[index] = u32::from_le_bytes(*chunk) as usize;
    }

    let [title_len, artist_len, album_len, artwork_len] = lengths;
    if title_len > MAX_TEXT_LEN
        || artist_len > MAX_TEXT_LEN
        || album_len > MAX_TEXT_LEN
        || artwork_len > MAX_ARTWORK_LEN
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "now-playing frame is unreasonably large",
        ));
    }

    let title = String::from_utf8_lossy(&read_field(reader, title_len)?).into_owned();
    let artist = String::from_utf8_lossy(&read_field(reader, artist_len)?).into_owned();
    let album = String::from_utf8_lossy(&read_field(reader, album_len)?).into_owned();
    let artwork = read_field(reader, artwork_len)?;

    Ok(Track {
        title,
        artist,
        album,
        artwork,
    })
}

fn read_timing(reader: &mut impl Read) -> io::Result<TimingFrame> {
    let mut bytes = [0u8; 32];
    reader.read_exact(&mut bytes)?;

    let (timing_bytes, captured_bytes) = bytes.split_at(24);
    let mut values = [0f64; 3];
    let (chunks, _) = timing_bytes.as_chunks::<8>();
    for (index, chunk) in chunks.iter().enumerate() {
        values[index] = f64::from_le_bytes(*chunk);
    }
    let [elapsed, duration, rate] = values;
    if !elapsed.is_finite()
        || !duration.is_finite()
        || !rate.is_finite()
        || elapsed < 0.0
        || duration < 0.0
        || rate < 0.0
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "timing frame has an invalid value",
        ));
    }
    let captured_bytes: [u8; 8] = captured_bytes
        .try_into()
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "timing frame is too short"))?;

    Ok(TimingFrame {
        timing: PlaybackTiming {
            elapsed,
            duration,
            rate,
        },
        captured_monotonic_ns: u64::from_le_bytes(captured_bytes),
    })
}

fn read_field(reader: &mut impl Read, length: usize) -> io::Result<Vec<u8>> {
    let mut bytes = vec![0u8; length];
    reader.read_exact(&mut bytes)?;
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::{read_message, Incoming, TimingFrame, FRAME_MAGIC, TIMING_MAGIC};
    use crate::now_playing::{MediaCommand, PlaybackTiming, Track};
    use std::io::Cursor;

    fn read_track_frame(frame: Vec<u8>) -> Track {
        match read_message(&mut Cursor::new(frame)).unwrap().unwrap() {
            Incoming::Track(track) => track,
            Incoming::Timing(_) => panic!("expected a track frame"),
        }
    }

    fn read_timing_frame(frame: Vec<u8>) -> TimingFrame {
        match read_message(&mut Cursor::new(frame)).unwrap().unwrap() {
            Incoming::Timing(timing) => timing,
            Incoming::Track(_) => panic!("expected a timing frame"),
        }
    }

    #[test]
    fn media_commands_use_the_adapter_wire_bytes() {
        assert_eq!(MediaCommand::Previous.wire_byte(), b'P');
        assert_eq!(MediaCommand::TogglePlayPause.wire_byte(), b'T');
        assert_eq!(MediaCommand::Next.wire_byte(), b'N');
    }

    fn encode(title: &str, artist: &str, album: &str, artwork: &[u8]) -> Vec<u8> {
        let fields = [
            title.as_bytes(),
            artist.as_bytes(),
            album.as_bytes(),
            artwork,
        ];
        let mut frame = FRAME_MAGIC.to_vec();
        for field in fields {
            frame.extend_from_slice(&(field.len() as u32).to_le_bytes());
        }
        for field in fields {
            frame.extend_from_slice(field);
        }
        frame
    }

    fn encode_timing(elapsed: f64, duration: f64, rate: f64, captured_ns: u64) -> Vec<u8> {
        let mut frame = TIMING_MAGIC.to_vec();
        for value in [elapsed, duration, rate] {
            frame.extend_from_slice(&value.to_le_bytes());
        }
        frame.extend_from_slice(&captured_ns.to_le_bytes());
        frame
    }

    #[test]
    fn parses_a_track_with_artwork() {
        let frame = encode("Just What I Am", "Kid Cudi", "Indicud", &[0xFF, 0xD8, 0xFF]);
        let track = read_track_frame(frame);
        assert_eq!(
            track,
            Track {
                title: "Just What I Am".into(),
                artist: "Kid Cudi".into(),
                album: "Indicud".into(),
                artwork: vec![0xFF, 0xD8, 0xFF],
            }
        );
    }

    #[test]
    fn parses_an_empty_frame_as_no_track() {
        let frame = encode("", "", "", &[]);
        assert_eq!(read_track_frame(frame), Track::default());
    }

    #[test]
    fn parses_a_timing_frame() {
        let frame = read_timing_frame(encode_timing(15.5, 222.0, 1.0, 1_234_567_890));
        assert_eq!(
            frame.timing,
            PlaybackTiming {
                elapsed: 15.5,
                duration: 222.0,
                rate: 1.0,
            }
        );
        assert_eq!(frame.captured_monotonic_ns, 1_234_567_890);
    }

    #[test]
    fn parses_track_and_timing_frames_in_sequence() {
        let mut stream = encode("Song", "Artist", "Album", &[]);
        stream.extend_from_slice(&encode_timing(1.0, 3.0, 1.0, 42));

        let mut reader = Cursor::new(stream);
        assert!(matches!(
            read_message(&mut reader).unwrap(),
            Some(Incoming::Track(_))
        ));
        assert_eq!(
            match read_message(&mut reader).unwrap() {
                Some(Incoming::Timing(frame)) => Some(frame),
                _ => None,
            },
            Some(TimingFrame {
                timing: PlaybackTiming {
                    elapsed: 1.0,
                    duration: 3.0,
                    rate: 1.0,
                },
                captured_monotonic_ns: 42,
            })
        );
        assert!(read_message(&mut reader).unwrap().is_none());
    }

    #[test]
    fn rejects_invalid_timing_values() {
        let error =
            read_message(&mut Cursor::new(encode_timing(f64::NAN, 3.0, 1.0, 0))).unwrap_err();
        assert!(error.to_string().contains("invalid"));
        let error = read_message(&mut Cursor::new(encode_timing(1.0, -3.0, 1.0, 0))).unwrap_err();
        assert!(error.to_string().contains("invalid"));
    }

    #[test]
    fn clean_eof_returns_none() {
        assert!(read_message(&mut Cursor::new(Vec::new()))
            .unwrap()
            .is_none());
    }

    #[test]
    fn rejects_bad_magic_and_old_timing_frames() {
        let error = read_message(&mut Cursor::new(b"NOTMAGIC".to_vec())).unwrap_err();
        assert!(error.to_string().contains("magic"));

        let mut old = b"LYRITM01".to_vec();
        old.extend_from_slice(&[0u8; 24]);
        let error = read_message(&mut Cursor::new(old)).unwrap_err();
        assert!(error.to_string().contains("magic"));
    }

    #[test]
    fn rejects_oversized_artwork() {
        let mut frame = FRAME_MAGIC.to_vec();
        for length in [0u32, 0, 0, u32::MAX] {
            frame.extend_from_slice(&length.to_le_bytes());
        }
        let error = read_message(&mut Cursor::new(frame)).unwrap_err();
        assert!(error.to_string().contains("large"));
    }
}
