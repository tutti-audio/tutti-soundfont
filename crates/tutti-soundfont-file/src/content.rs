//! The samples of a [`Bank`](crate::Bank): sample points and ROM addresses that meet the
//! minimum lengths of §7.10.

use crate::sample::{Name, PcmSpan};
use alloc::vec::Vec;
use core::num::NonZeroU32;
use core::ops::Range;
use tutti_buffers::I24;
use tutti_midi1::channel_voice::NoteNumber;

/// The fewest points of a sample (§7.10).
const LEAST_POINTS: i64 = 48;
/// The fewest points of a loop (§7.10).
const LEAST_LOOP: i64 = 32;
/// The fewest points of the sample before a loop and after it (§6.3, §7.10).
const LEAST_MARGIN: i64 = 8;
/// The points on each side of the two ends of a loop that are to be identical (§6.3, §7.10).
const MATCHED: usize = 4;

/// Why a sample, or a loop of one, is not one a bank holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, thiserror::Error)]
#[non_exhaustive]
pub enum SampleFault {
    /// Fewer than 48 points (§7.10).
    #[error("the sample has fewer than 48 points")]
    Short,
    /// More points than the file's 32-bit positions count.
    #[error("the sample is longer than a file can hold")]
    Long,
    /// Fewer than 8 points of the sample before the loop (§6.3, §7.10).
    #[error("fewer than 8 points come before the loop")]
    LoopStart,
    /// A loop of fewer than 32 points (§7.10).
    #[error("the loop has fewer than 32 points")]
    LoopLength,
    /// Fewer than 8 points of the sample after the loop (§6.3, §7.10).
    #[error("fewer than 8 points follow the loop")]
    LoopEnd,
    /// A compressed sample: this crate writes none.
    #[error("the sample is compressed")]
    Compressed,
    /// A sample type the specification does not define.
    #[error("the sample's type is undefined")]
    UndefinedType,
    /// Points outside the sample data, or an end before the start (§7.10).
    #[error("the sample's points are not in the sample data")]
    Bounds,
    /// A ROM sample of a bank that cannot say which ROM (§5.4, §5.5).
    #[error("a ROM sample needs irom and iver")]
    NoRom,
}

/// Whether a sample of `length` points may loop from `start` to `end`, counted from its first
/// point.
pub(crate) fn check_loop(length: i64, start: i64, end: i64) -> Result<(), SampleFault> {
    if start < LEAST_MARGIN {
        Err(SampleFault::LoopStart)
    } else if end - start < LEAST_LOOP {
        Err(SampleFault::LoopLength)
    } else if length - end < LEAST_MARGIN {
        Err(SampleFault::LoopEnd)
    } else {
        Ok(())
    }
}

/// The length of a sample of `points` points.
pub(crate) fn check_length(points: usize) -> Result<u32, SampleFault> {
    let length = u32::try_from(points).map_err(|_| SampleFault::Long)?;
    if i64::from(length) < LEAST_POINTS {
        return Err(SampleFault::Short);
    }
    Ok(length)
}

/// The points of a sample, 16 or 24 bits each.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Points {
    /// 16-bit points, as `smpl` holds them (§6.1).
    Short(Vec<i16>),
    /// 24-bit points, which the file splits into `smpl` and `sm24` (§6.2).
    Wide(Vec<I24>),
}

impl Points {
    /// How many points there are.
    #[must_use]
    pub fn len(&self) -> usize {
        match self {
            Self::Short(points) => points.len(),
            Self::Wide(points) => points.len(),
        }
    }

    /// Whether there is none.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

impl From<Vec<i16>> for Points {
    fn from(points: Vec<i16>) -> Self {
        Self::Short(points)
    }
}

impl From<Vec<I24>> for Points {
    fn from(points: Vec<I24>) -> Self {
        Self::Wide(points)
    }
}

/// The offsets from each end of a loop of the points that are to be identical: four on each
/// side, and the two equivalent points themselves.
fn around(range: &Range<u32>) -> Range<usize> {
    let start = range.start as usize;
    start - MATCHED..start + MATCHED + 1
}

fn matched<T: PartialEq>(points: &[T], range: &Range<u32>) -> bool {
    let from = around(range);
    let to = range.end as usize - MATCHED;
    let length = from.len();
    points[from] == points[to..to + length]
}

/// The points of a sample that the file holds, and its loop: at least 48 points, a loop of at
/// least 32, and at least 8 points before the loop and after it (§6.3, §7.10).
///
/// The loop's two ends are counted from the first point, and the end is the point past the
/// loop, which sounds the same as the one at its start. The zero points that follow a sample in
/// a file are not among these: the writer adds them (§6.1).
///
/// ```
/// use tutti_soundfont_file::{Pcm, SampleFault};
///
/// let pcm = Pcm::new((0..100_i16).collect::<Vec<_>>())?;
/// assert_eq!(pcm.loop_range(), 8..92);
/// let pcm = pcm.looped(20..60)?;
/// assert!(pcm.is_matched());
/// assert_eq!(Pcm::new(vec![0_i16; 47]), Err(SampleFault::Short));
/// # Ok::<(), SampleFault>(())
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pcm {
    points: Points,
    range: Range<u32>,
}

impl Pcm {
    /// A sample with no loop set: its header states the widest loop it may have, 8 points in
    /// from each end, and the points are kept as they are. A zone cannot loop it until
    /// [`looped`](Self::looped) has set a loop, unless its points already match.
    ///
    /// # Errors
    ///
    /// [`SampleFault::Short`] for fewer than 48 points, [`SampleFault::Long`] for more than 32
    /// bits count.
    pub fn new(points: impl Into<Points>) -> Result<Self, SampleFault> {
        let points = points.into();
        let length = check_length(points.len())?;
        let margin = LEAST_MARGIN as u32;
        Ok(Self {
            points,
            range: margin..length - margin,
        })
    }

    /// The sample with the loop `range`, and its points made to match: the four on each side of
    /// the loop's end, and the point at it, become copies of those at its start, as §6.3 and
    /// §7.10 have them forced.
    ///
    /// # Errors
    ///
    /// The [`SampleFault`] of a loop of under 32 points, or with under 8 points before or after
    /// it.
    pub fn looped(mut self, range: Range<u32>) -> Result<Self, SampleFault> {
        self.set_range(range)?;
        self.force();
        Ok(self)
    }

    /// The loop points a file states for a sample that nothing loops: checked against the minimum
    /// lengths, the points left as they are.
    pub(crate) fn with_range(mut self, range: Range<u32>) -> Result<Self, SampleFault> {
        self.set_range(range)?;
        Ok(self)
    }

    fn set_range(&mut self, range: Range<u32>) -> Result<(), SampleFault> {
        let length = self.points.len() as i64;
        check_loop(length, range.start.into(), range.end.into())?;
        self.range = range;
        Ok(())
    }

    /// Makes the points around the loop's end copies of those around its start.
    pub(crate) fn force(&mut self) {
        let from = around(&self.range);
        let to = self.range.end as usize - MATCHED;
        match &mut self.points {
            Points::Short(points) => points.copy_within(from, to),
            Points::Wide(points) => points.copy_within(from, to),
        }
    }

    /// The points.
    #[must_use]
    pub fn points(&self) -> &Points {
        &self.points
    }

    /// The loop, from its first point to the point past its last.
    #[must_use]
    pub fn loop_range(&self) -> Range<u32> {
        self.range.clone()
    }

    /// Whether the points around the loop's two ends are identical (§6.3).
    #[must_use]
    pub fn is_matched(&self) -> bool {
        match &self.points {
            Points::Short(points) => matched(points, &self.range),
            Points::Wide(points) => matched(points, &self.range),
        }
    }
}

/// The addresses of a sample in the ROM that `irom` names, with at least the minimum lengths of
/// §7.10. What the ROM holds there is not known.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct RomSpan(PcmSpan);

impl RomSpan {
    /// The sample at `span`.
    ///
    /// # Errors
    ///
    /// The [`SampleFault`] of a span or a loop under the minimum lengths, and
    /// [`SampleFault::Bounds`] for an end before the start.
    pub fn new(span: PcmSpan) -> Result<Self, SampleFault> {
        let length = span
            .end
            .checked_sub(span.start)
            .ok_or(SampleFault::Bounds)?;
        check_length(length as usize)?;
        let from_start = |point: u32| i64::from(point) - i64::from(span.start);
        check_loop(
            length.into(),
            from_start(span.loop_start),
            from_start(span.loop_end),
        )?;
        Ok(Self(span))
    }

    /// The four addresses.
    #[must_use]
    pub fn span(self) -> PcmSpan {
        self.0
    }
}

/// Where a sample's points are.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Content {
    /// In the file.
    Pcm(Pcm),
    /// In the ROM.
    Rom(RomSpan),
}

/// A sample of a [`Bank`](crate::Bank). Its channel and link are the bank's to state: see
/// [`Bank::push_pair`](crate::Bank::push_pair).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sample {
    /// The name.
    pub name: Name,
    /// The points, or where they are.
    pub content: Content,
    /// The rate the points were taken at, in hertz. 0 is illegal (§7.10).
    pub rate: NonZeroU32,
    /// The key the sample sounds at its own pitch, or `None` for an unpitched sound, written as
    /// 255 (§7.10).
    pub original_key: Option<NoteNumber>,
    /// The pitch correction to apply on playback, in cents.
    pub correction: i8,
}

impl Sample {
    /// The length and the loop of the sample, counted from its first point.
    pub(crate) fn length_and_loop(&self) -> (i64, i64, i64) {
        match &self.content {
            Content::Pcm(pcm) => (
                pcm.points.len() as i64,
                pcm.range.start.into(),
                pcm.range.end.into(),
            ),
            Content::Rom(rom) => {
                let span = rom.0;
                let from_start = |point: u32| i64::from(point) - i64::from(span.start);
                (
                    from_start(span.end),
                    from_start(span.loop_start),
                    from_start(span.loop_end),
                )
            }
        }
    }
}
