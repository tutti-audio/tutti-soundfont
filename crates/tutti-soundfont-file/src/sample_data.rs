//! The sample data (§6).

use crate::error::{ChunkId, ParseError};
use crate::ignored::{Ignored, Log, LowBytesFault, Place};
use crate::info::Version;
use crate::riff;
use tutti_buffers::I24;
use tutti_units::Samples;

/// The first version whose `sm24` counts (§6.2).
const WIDE: Version = Version { major: 2, minor: 4 };

/// The sample data of a bank, borrowed from the file: the 16-bit points of `smpl` and, when
/// §6.2 lets it count, one low byte per point from `sm24`.
///
/// `sm24` counts when the file is version 2.04 or later, has `smpl`, and the chunk's size is
/// half that of `smpl`, plus one byte when that half is odd (§6.2). The extra byte is read as
/// part of the chunk's own size, not only the RIFF pad that follows it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SampleData<'a> {
    /// The points of `smpl`, little-endian.
    high: &'a [[u8; 2]],
    /// When present, as long as `high`.
    low: Option<&'a [u8]>,
}

impl<'a> SampleData<'a> {
    /// The number of sample data points.
    #[must_use]
    pub fn frames(&self) -> Samples {
        Samples::new(self.high.len())
    }

    /// The least significant byte of each 24-bit point, from `sm24`.
    #[must_use]
    pub fn low_bytes(&self) -> Option<&'a [u8]> {
        self.low
    }

    /// The 16-bit points of `smpl` (§6.1). With `sm24` these are the upper 16 bits.
    pub fn points(&self) -> impl ExactSizeIterator<Item = i16> + 'a {
        self.high.iter().map(|&point| i16::from_le_bytes(point))
    }

    /// The 24-bit points, `smpl` above `sm24` (§6.2), when `sm24` counts.
    pub fn wide_points(&self) -> Option<impl ExactSizeIterator<Item = I24> + 'a> {
        let pairs = self.high.iter().zip(self.low?);
        Some(pairs.map(|(&[mid, high], &low)| I24::from_le_bytes([low, mid, high])))
    }
}

pub(crate) fn read<'a>(
    list: &'a [u8],
    version: Version,
    log: &mut Log,
) -> Result<SampleData<'a>, ParseError> {
    let sdta = ChunkId(*b"sdta");
    let ids = [*b"smpl", *b"sm24"].map(ChunkId);
    let [smpl, sm24] = riff::ordered(&riff::chunks(list, sdta)?, ids, sdta)?;
    let bytes = smpl.unwrap_or_default();
    let (high, odd) = bytes.as_chunks::<2>();
    if !odd.is_empty() {
        return Err(ParseError::OddSampleData { size: bytes.len() });
    }
    let low = sm24.and_then(|low| {
        let fault = if smpl.is_none() {
            LowBytesFault::NoSampleData
        } else if version < WIDE {
            LowBytesFault::Version
        } else if low.len() != high.len().next_multiple_of(2) {
            LowBytesFault::Size
        } else {
            return low.get(..high.len());
        };
        log.push(Place::SampleData, 0, Ignored::LowBytes { fault });
        None
    });
    Ok(SampleData { high, low })
}
