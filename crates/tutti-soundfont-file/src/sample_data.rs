//! The sample data (§6).

use crate::error::{ChunkId, ParseError};
use crate::ignored::{Ignored, Log, LowBytesFault, Place};
use crate::info::Version;
use crate::riff;
use crate::sample::CompressedSpan;
use alloc::vec::Vec;
use core::ops::Range;
use tutti_buffers::I24;
use tutti_units::Samples;

/// The first minor version whose `sm24` counts (§6.2), of major version 2 and 3 alike.
const WIDE_MINOR: u16 = 4;

/// The sample points of a file that was read.
///
/// A *point* is one number of a recording. The `smpl` chunk holds 16 bits of each, and the optional
/// `sm24` chunk 8 more, which makes 24-bit points (§6). The data is borrowed from the file.
///
/// # Examples
///
/// The samples of a file lie one after another, each followed by 46 zero points (§6.1):
///
/// ```
/// # let bytes = tutti_soundfont_file_testing::Bank::default().bytes();
/// let bank = tutti_soundfont_file::parse(&bytes)?;
/// let data = bank.sample_data();
///
/// assert_eq!(data.frames().get(), 48 + 46); // one sample of 48 points
/// assert_eq!(data.points().take(3).collect::<Vec<_>>(), [1, 2, 3]);
/// assert!(data.wide_points().is_none()); // no sm24 chunk
/// # Ok::<(), tutti_soundfont_file::ParseError>(())
/// ```
///
/// # When `sm24` counts
///
/// It counts when all of these hold (§6.2):
///
/// - The file is version 2.04 or later.
/// - The file has `smpl`.
/// - The size of `sm24` is half that of `smpl`, plus one byte when that half is odd. The extra byte
///   is read as part of the chunk's own size, not only the pad that follows it.
///
/// Otherwise it is listed as [`Ignored::LowBytes`], and the points have
/// 16 bits.
///
/// # In a version 3 file
///
/// `smpl` may hold compressed streams after the points. [`points`](Self::points) reads the whole
/// chunk as points, so only the ranges a [`PcmSpan`](crate::PcmSpan) names are samples. A stream's
/// bytes come from [`stream`](Self::stream).
///
/// `sm24` counts from minor version 4, at the same size; its bytes beside the streams mean nothing.
/// The description of version 3 suggests a writer may give it only the points. Such a chunk is
/// listed as [`LowBytesFault::Size`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SampleData<'a> {
    /// The points of `smpl`, little-endian.
    high: &'a [[u8; 2]],
    /// When present, as long as `high`.
    low: Option<&'a [u8]>,
    /// The whole of `smpl`.
    bytes: &'a [u8],
}

impl<'a> SampleData<'a> {
    /// Returns the number of points.
    #[must_use]
    pub fn frames(&self) -> Samples {
        Samples::new(self.high.len())
    }

    /// Returns the bytes of a compressed sample, or `None` if its range is empty or outside `smpl`.
    ///
    /// # Examples
    ///
    /// A range past the data gives nothing:
    ///
    /// ```
    /// use tutti_soundfont_file::CompressedSpan;
    ///
    /// # let bytes = tutti_soundfont_file_testing::Bank::default().bytes();
    /// let bank = tutti_soundfont_file::parse(&bytes)?;
    /// let span = CompressedSpan {
    ///     first_byte: 0,
    ///     end_byte: 4,
    ///     decoded_loop_start: 0,
    ///     decoded_loop_end: 0,
    /// };
    /// assert_eq!(bank.sample_data().stream(span), Some(&[1, 0, 2, 0][..]));
    /// let outside = CompressedSpan { end_byte: 1_000, ..span };
    /// assert_eq!(bank.sample_data().stream(outside), None);
    /// # Ok::<(), tutti_soundfont_file::ParseError>(())
    /// ```
    #[must_use]
    pub fn stream(&self, span: CompressedSpan) -> Option<&'a [u8]> {
        self.bytes
            .get(span.byte_range())
            .filter(|stream| !stream.is_empty())
    }

    /// The bytes of `smpl` in `range`, which lies in it.
    pub(crate) fn bytes_range(&self, range: Range<usize>) -> &'a [u8] {
        self.bytes.get(range).unwrap_or_default()
    }

    /// The 16-bit points of `range`, which lies in the data.
    pub(crate) fn short_range(&self, range: Range<usize>) -> Vec<i16> {
        let points = self.high.get(range).unwrap_or_default();
        points
            .iter()
            .map(|&point| i16::from_le_bytes(point))
            .collect()
    }

    /// The 24-bit points of `range`, which lies in the data, when `sm24` counts.
    pub(crate) fn wide_range(&self, range: Range<usize>) -> Option<Vec<I24>> {
        let low = self.low?.get(range.clone())?;
        let pairs = self.high.get(range)?.iter().zip(low);
        Some(
            pairs
                .map(|(&[mid, high], &low)| I24::from_le_bytes([low, mid, high]))
                .collect(),
        )
    }

    /// Returns the low 8 bits of each 24-bit point, from `sm24`, when it counts.
    #[must_use]
    pub fn low_bytes(&self) -> Option<&'a [u8]> {
        self.low
    }

    /// Returns the 16-bit points of `smpl` (§6.1).
    ///
    /// With `sm24` these are the upper 16 bits of each point. See [`SampleData`] for an example.
    pub fn points(&self) -> impl ExactSizeIterator<Item = i16> + 'a {
        self.high.iter().map(|&point| i16::from_le_bytes(point))
    }

    /// Returns the 24-bit points, or `None` when `sm24` does not count (§6.2).
    pub fn wide_points(&self) -> Option<impl ExactSizeIterator<Item = I24> + 'a> {
        let pairs = self.high.iter().zip(self.low?);
        Some(pairs.map(|(&[mid, high], &low)| I24::from_le_bytes([low, mid, high])))
    }
}

/// What [`SampleData`] says of chunks of these sizes: how many points there are, and whether
/// `sm24` counts.
pub(crate) fn measure(
    smpl: Option<u64>,
    sm24: Option<u64>,
    version: Version,
    log: &mut Log,
) -> Result<(usize, bool), ParseError> {
    let size = usize::try_from(smpl.unwrap_or_default()).unwrap_or(usize::MAX);
    if version.major == 2 && !size.is_multiple_of(2) {
        return Err(ParseError::OddSampleData { size });
    }
    let points = size / 2;
    let counts = sm24.is_some_and(|low| {
        let fault = if smpl.is_none() {
            LowBytesFault::NoSampleData
        } else if version.minor < WIDE_MINOR {
            LowBytesFault::Version
        } else if low != points.next_multiple_of(2) as u64 {
            LowBytesFault::Size
        } else {
            return true;
        };
        log.push(Place::SampleData, 0, Ignored::LowBytes { fault });
        false
    });
    Ok((points, counts))
}

/// The ids of the chunks of `sdta`, in order.
pub(crate) const CHUNKS: [ChunkId; 2] = [ChunkId(*b"smpl"), ChunkId(*b"sm24")];

pub(crate) fn read<'a>(
    list: &'a [u8],
    version: Version,
    log: &mut Log,
) -> Result<SampleData<'a>, ParseError> {
    let sdta = ChunkId(*b"sdta");
    let [smpl, sm24] = riff::ordered(&riff::chunks(list, sdta)?, CHUNKS, sdta)?;
    let size = |chunk: Option<&[u8]>| chunk.map(|chunk| chunk.len() as u64);
    let (_, counts) = measure(size(smpl), size(sm24), version, log)?;
    let bytes = smpl.unwrap_or_default();
    let (high, _) = bytes.as_chunks::<2>();
    let low = sm24
        .filter(|_| counts)
        .and_then(|low| low.get(..high.len()));
    Ok(SampleData { high, low, bytes })
}
