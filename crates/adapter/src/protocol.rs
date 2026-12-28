//! Binary frame encoding for the helper stream.

use std::io::{self, Write};

use crate::snapshot::Snapshot;
use crate::timing::Timing;

const FRAME_MAGIC: &[u8; 8] = b"LYRICE01";
const TIMING_MAGIC: &[u8; 8] = b"LYRITM02";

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

/// Writes timing values and the monotonic capture instant (nanoseconds).
pub(super) fn write_timing_frame(
    out: &mut impl Write,
    timing: &Timing,
    captured_monotonic_ns: u64,
) -> io::Result<()> {
    out.write_all(TIMING_MAGIC)?;
    for value in [timing.elapsed, timing.duration, timing.rate] {
        out.write_all(&value.to_le_bytes())?;
    }
    out.write_all(&captured_monotonic_ns.to_le_bytes())?;
    out.flush()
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
        write_timing_frame(&mut bytes, &timing, 1_234_567_890_123).unwrap();
        assert_eq!(bytes.len(), 8 + 3 * 8 + 8);
        assert_eq!(&bytes[..8], TIMING_MAGIC);
        assert_eq!(f64::from_le_bytes(bytes[8..16].try_into().unwrap()), 15.5);
        assert_eq!(f64::from_le_bytes(bytes[16..24].try_into().unwrap()), 222.0);
        assert_eq!(f64::from_le_bytes(bytes[24..32].try_into().unwrap()), 1.0);
        assert_eq!(
            u64::from_le_bytes(bytes[32..40].try_into().unwrap()),
            1_234_567_890_123
        );
    }
}
