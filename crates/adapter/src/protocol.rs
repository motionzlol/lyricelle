//! Binary frame encoding and timing-change detection for the helper stream.

use std::io::{self, Write};

use crate::snapshot::{Snapshot, Timing};

const FRAME_MAGIC: &[u8; 8] = b"LYRICE01";
const TIMING_MAGIC: &[u8; 8] = b"LYRITM01";

pub(super) fn write_metadata_frame(out: &mut impl Write, snapshot: &Snapshot) -> io::Result<()> {
    let lengths = [
        snapshot.title.len(),
        snapshot.artist.len(),
        snapshot.album.len(),
        snapshot.artwork.len(),
    ];

    out.write_all(FRAME_MAGIC)?;
    for length in lengths {
        let length = u32::try_from(length).unwrap_or(u32::MAX);
        out.write_all(&length.to_le_bytes())?;
    }
    out.write_all(snapshot.title.as_bytes())?;
    out.write_all(snapshot.artist.as_bytes())?;
    out.write_all(snapshot.album.as_bytes())?;
    out.write_all(&snapshot.artwork)?;
    out.flush()
}

pub(super) fn write_timing_frame(out: &mut impl Write, timing: &Timing) -> io::Result<()> {
    out.write_all(TIMING_MAGIC)?;
    for value in [timing.elapsed, timing.duration, timing.rate] {
        out.write_all(&value.to_le_bytes())?;
    }
    out.flush()
}

/// Whether a fresh query has a rate change, new duration, or seek-sized jump.
pub(super) fn timing_needs_update(
    previous: Timing,
    predicted_elapsed: f64,
    current: &Timing,
) -> bool {
    let rate_changed = (previous.rate - current.rate).abs() > 0.01;
    let duration_changed = (previous.duration - current.duration).abs() > 0.05;
    let elapsed_jumped = (predicted_elapsed - current.elapsed).abs() > 1.0;
    rate_changed || duration_changed || elapsed_jumped
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_a_fixed_size_timing_frame() {
        let timing = Timing {
            elapsed: 15.5,
            duration: 222.0,
            rate: 1.0,
        };
        let mut bytes = Vec::new();
        write_timing_frame(&mut bytes, &timing).unwrap();
        assert_eq!(bytes.len(), 8 + 3 * 8);
        assert_eq!(&bytes[..8], TIMING_MAGIC);
        assert_eq!(f64::from_le_bytes(bytes[8..16].try_into().unwrap()), 15.5);
        assert_eq!(f64::from_le_bytes(bytes[16..24].try_into().unwrap()), 222.0);
        assert_eq!(f64::from_le_bytes(bytes[24..32].try_into().unwrap()), 1.0);
    }

    #[test]
    fn timing_updates_only_for_meaningful_changes() {
        let playing = Timing {
            elapsed: 10.0,
            duration: 200.0,
            rate: 1.0,
        };
        let expected_progress = Timing {
            elapsed: 10.4,
            duration: 200.0,
            rate: 1.0,
        };
        let paused = Timing {
            elapsed: 10.8,
            duration: 200.0,
            rate: 0.0,
        };
        let seeked = Timing {
            elapsed: 60.0,
            duration: 200.0,
            rate: 1.0,
        };

        assert!(!timing_needs_update(playing, 10.8, &expected_progress));
        assert!(timing_needs_update(playing, 10.8, &paused));
        assert!(timing_needs_update(playing, 10.8, &seeked));
    }
}
