//! The samples of a [`Bank`](crate::Bank): sample points, compressed streams and ROM addresses,
//! and the minimum lengths of §7.10, which a written file's samples meet.

use crate::sample::{Name, PcmSpan};
use crate::stream::Stream;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::fmt;
use core::ops::Range;
use tutti_buffers::I24;
use tutti_midi1::channel_voice::NoteNumber;
use tutti_units::Unit;

/// The fewest points of a sample (§7.10).
pub(crate) const LEAST_POINTS: i64 = 48;
/// The fewest points of a loop (§7.10).
pub(crate) const LEAST_LOOP: i64 = 32;
/// The fewest points of the sample before a loop and after it (§6.3, §7.10).
pub(crate) const LEAST_MARGIN: i64 = 8;
/// The points on each side of the two ends of a loop that are to be identical (§6.3, §7.10).
pub(crate) const MATCHED: usize = 4;

/// What is wrong with a sample, or with its loop.
///
/// A sample that was read may break a minimum of §7.10 ([`Sample::fault`]). The other faults are of
/// samples that are not kept.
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
    /// A compressed sample whose bytes are not an Ogg Vorbis stream that states how many points
    /// it decodes to.
    #[error("the compressed sample is not an Ogg Vorbis stream of a known length")]
    Stream,
    /// A compressed sample of other than one channel.
    #[error("the compressed sample is not mono")]
    Channels,
    /// A compressed sample of chained streams, a later one at another sample rate than the first.
    #[error("the compressed sample's chained streams differ in sample rate")]
    PartRate,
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
///
/// # Examples
///
/// A vector of either width converts into it:
///
/// ```
/// use tutti_soundfont_file::Points;
///
/// let points = Points::from(vec![0_i16; 48]);
/// assert_eq!(points.len(), 48);
/// assert!(!points.is_empty());
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Points {
    /// 16-bit points, as `smpl` holds them (§6.1).
    Short(Vec<i16>),
    /// 24-bit points, which the file splits into `smpl` and `sm24` (§6.2).
    Wide(Vec<I24>),
}

impl Points {
    /// Returns how many points there are.
    #[must_use]
    pub fn len(&self) -> usize {
        match self {
            Self::Short(points) => points.len(),
            Self::Wide(points) => points.len(),
        }
    }

    /// Returns whether there is none.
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
/// side, and the two equivalent points themselves. The loop meets the minimum lengths.
fn around(range: &Range<i64>) -> Range<usize> {
    let start = range.start as usize;
    start - MATCHED..start + MATCHED + 1
}

/// A sample's points as they are read: its own, in three runs, the middle one standing in for
/// the points around the loop's end when those are forced to copy the ones around its start.
fn runs<'a, T>(own: &'a [T], range: &Range<i64>, forced: bool) -> [&'a [T]; 3] {
    if !forced {
        return [own, &[], &[]];
    }
    let from = around(range);
    let to = range.end as usize - MATCHED;
    let after = to + from.len();
    [&own[..to], &own[from], &own[after..]]
}

fn matched<T: PartialEq>(points: &[T], range: &Range<i64>) -> bool {
    // A loop this near an edge has no four points on each side to compare.
    let reach = MATCHED as i64;
    if range.start < reach || range.end < reach || range.end > points.len() as i64 - reach - 1 {
        return false;
    }
    if range.start > points.len() as i64 - reach - 1 {
        return false;
    }
    let from = around(range);
    let to = range.end as usize - MATCHED;
    let length = from.len();
    points[from] == points[to..to + length]
}

/// A block of sample points, which several samples may view.
#[derive(Clone)]
pub(crate) enum Block {
    Short(Arc<[i16]>),
    Wide(Arc<[I24]>),
}

impl Block {
    /// How many points the block has.
    pub(crate) fn len(&self) -> usize {
        match self {
            Self::Short(points) => points.len(),
            Self::Wide(points) => points.len(),
        }
    }

    /// Where the block is in memory, which tells one block from another.
    pub(crate) fn address(&self) -> usize {
        match self {
            Self::Short(points) => points.as_ptr() as usize,
            Self::Wide(points) => points.as_ptr() as usize,
        }
    }
}

impl From<Points> for Block {
    fn from(points: Points) -> Self {
        match points {
            Points::Short(points) => Self::Short(points.into()),
            Points::Wide(points) => Self::Wide(points.into()),
        }
    }
}

/// The points of one sample, in the runs they are read in.
pub(crate) enum Runs<'a> {
    Short([&'a [i16]; 3]),
    Wide([&'a [I24]; 3]),
}

/// The points of a sample that is stored in the file, and its loop.
///
/// [`new`](Self::new) takes the points; [`looped`](Self::looped) sets where they repeat.
///
/// # Examples
///
/// ```
/// use tutti_soundfont_file::{Pcm, SampleFault};
///
/// let pcm = Pcm::new((0..100_i16).collect::<Vec<_>>())?;
/// assert_eq!(pcm.loop_range(), 8..92); // the widest loop allowed
/// let pcm = pcm.looped(20..60)?;
/// assert!(pcm.is_matched());
/// assert_eq!(Pcm::new(vec![0_i16; 47]), Err(SampleFault::Short));
/// # Ok::<(), SampleFault>(())
/// ```
///
/// # The minimum lengths
///
/// A sample made here has at least 48 points, a loop of at least 32, and at least 8 points before
/// the loop and after it (§6.3, §7.10). A sample that was read may break these and is kept as read:
/// [`Sample::fault`] says which, and a written file never states it (see
/// [`Bank::to_vec`](crate::Bank::to_vec)).
///
/// The loop's ends count from the first point, and the end is the point past the loop, which sounds
/// the same as the one at its start. The zero points that follow a sample in a file are not part of
/// it; the writer adds them (§6.1). A loop that was read may lie outside the sample.
///
/// # Memory
///
/// Samples of one bank that were read from the same points share them, and a clone copies none.
/// Matching the points around a loop changes what this sample reads there and nothing else.
#[derive(Clone)]
pub struct Pcm {
    block: Block,
    /// The sample's first point in the block, and how many it has.
    first: usize,
    length: u32,
    range: Range<i64>,
    /// Whether the points around the loop's end read as copies of those around its start.
    forced: bool,
}

impl PartialEq for Pcm {
    /// Two samples are equal when they read the same points at the same width and have the same
    /// loop, however they keep them.
    fn eq(&self, other: &Self) -> bool {
        self.range == other.range
            && self.length == other.length
            && match (self.runs(), other.runs()) {
                (Runs::Short(a), Runs::Short(b)) => {
                    a.iter().copied().flatten().eq(b.iter().copied().flatten())
                }
                (Runs::Wide(a), Runs::Wide(b)) => {
                    a.iter().copied().flatten().eq(b.iter().copied().flatten())
                }
                _ => false,
            }
    }
}

impl Eq for Pcm {}

impl fmt::Debug for Pcm {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Pcm")
            .field("length", &self.length)
            .field("loop_range", &self.range)
            .finish_non_exhaustive()
    }
}

impl Pcm {
    /// The sample of the `length` points at `first` of `block`, with the loop `range`, its points
    /// read as they are. The caller has checked that the points are in the block; the length and
    /// the loop are those of a file read, or meet the minimum lengths.
    pub(crate) fn view(block: Block, first: usize, length: u32, range: Range<i64>) -> Self {
        Self {
            block,
            first,
            length,
            range,
            forced: false,
        }
    }

    /// Creates a sample of `points`, with no loop chosen.
    ///
    /// Its header then states the widest loop allowed, 8 points in from each end, and the points
    /// are kept as they are. [`looped`](Self::looped) chooses a loop.
    ///
    /// # Errors
    ///
    /// Returns [`SampleFault::Short`] for fewer than 48 points, and [`SampleFault::Long`] for more
    /// than 32 bits count.
    ///
    /// # Examples
    ///
    /// See [`Pcm`] for an example.
    pub fn new(points: impl Into<Points>) -> Result<Self, SampleFault> {
        let points = points.into();
        let length = check_length(points.len())?;
        let margin = LEAST_MARGIN as u32;
        Ok(Self::view(
            points.into(),
            0,
            length,
            margin.into()..(length - margin).into(),
        ))
    }

    /// Sets the loop to `range` and makes the points around it match.
    ///
    /// The four points on each side of the loop's end, and the point at it, then read as copies of
    /// those at its start, as §6.3 and §7.10 ask.
    ///
    /// # Errors
    ///
    /// Returns a [`SampleFault`] for a loop under 32 points, or with under 8 points before or after
    /// it.
    ///
    /// # Examples
    ///
    /// ```
    /// use tutti_soundfont_file::{Pcm, SampleFault};
    ///
    /// let pcm = Pcm::new(vec![0_i16; 100])?;
    /// assert_eq!(pcm.clone().looped(4..60), Err(SampleFault::LoopStart));
    /// assert_eq!(pcm.clone().looped(20..40), Err(SampleFault::LoopLength));
    /// assert_eq!(pcm.looped(20..96), Err(SampleFault::LoopEnd));
    /// # Ok::<(), SampleFault>(())
    /// ```
    pub fn looped(mut self, range: Range<u32>) -> Result<Self, SampleFault> {
        self.set_range(range)?;
        self.force();
        Ok(self)
    }

    fn set_range(&mut self, range: Range<u32>) -> Result<(), SampleFault> {
        check_loop(self.length.into(), range.start.into(), range.end.into())?;
        self.range = range.start.into()..range.end.into();
        Ok(())
    }

    /// Makes the points around the loop's end read as copies of those around its start. The
    /// loop meets the minimum lengths.
    pub(crate) fn force(&mut self) {
        self.forced = true;
    }

    /// The points kept for this sample, before any are forced.
    fn own(&self) -> Range<usize> {
        self.first..self.first + self.length as usize
    }

    /// The points as they are read, without copying them.
    pub(crate) fn runs(&self) -> Runs<'_> {
        match &self.block {
            Block::Short(points) => {
                Runs::Short(runs(&points[self.own()], &self.range, self.forced))
            }
            Block::Wide(points) => Runs::Wide(runs(&points[self.own()], &self.range, self.forced)),
        }
    }

    /// The block the points are a part of.
    pub(crate) fn block(&self) -> &Block {
        &self.block
    }

    /// Returns how many points the sample has.
    #[must_use]
    pub fn length(&self) -> u32 {
        self.length
    }

    /// Returns a copy of the points, as a file of this sample holds them.
    #[must_use]
    pub fn points(&self) -> Points {
        match self.runs() {
            Runs::Short(runs) => Points::Short(runs.concat()),
            Runs::Wide(runs) => Points::Wide(runs.concat()),
        }
    }

    /// Returns the loop, from its first point to the point past its last.
    ///
    /// Both count from the sample's first point.
    #[must_use]
    pub fn loop_range(&self) -> Range<i64> {
        self.range.clone()
    }

    /// Returns whether the points around the two ends of the loop are identical (§6.3).
    #[must_use]
    pub fn is_matched(&self) -> bool {
        self.forced
            || match &self.block {
                Block::Short(points) => matched(&points[self.own()], &self.range),
                Block::Wide(points) => matched(&points[self.own()], &self.range),
            }
    }
}

/// Where a sample is in the ROM of a sound card, which `irom` names.
///
/// What the ROM holds there is not known.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct RomSpan(PcmSpan);

impl RomSpan {
    /// Creates the sample at `span`.
    ///
    /// # Errors
    ///
    /// Returns [`SampleFault::Bounds`] for an end before the start, or the [`SampleFault`] of a
    /// span or loop under the minimum lengths.
    ///
    /// # Examples
    ///
    /// ```
    /// use tutti_soundfont_file::{PcmSpan, RomSpan, SampleFault};
    ///
    /// let span = PcmSpan { start: 0, end: 1000, loop_start: 100, loop_end: 900 };
    /// assert_eq!(RomSpan::new(span)?.span(), span);
    /// assert_eq!(RomSpan::new(PcmSpan { end: 40, ..span }), Err(SampleFault::Short));
    /// # Ok::<(), SampleFault>(())
    /// ```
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

    /// The sample at `span` as a file states it, whose minimum lengths are not checked.
    pub(crate) fn read(span: PcmSpan) -> Result<Self, SampleFault> {
        if span.end < span.start {
            return Err(SampleFault::Bounds);
        }
        Ok(Self(span))
    }

    /// Returns the four addresses.
    ///
    /// See [`RomSpan::new`](Self::new) for an example.
    #[must_use]
    pub fn span(self) -> PcmSpan {
        self.0
    }
}

/// A sample rate in hertz: any but 0, which §7.10 makes illegal.
///
/// §7.10 advises against a rate under 400 Hz or over 50,000 Hz, which some hardware cannot
/// reproduce. Such a rate is kept and written as it is, and one that was read is listed as
/// [`Change::ImpracticalRate`](crate::Change::ImpracticalRate).
///
/// # Examples
///
/// ```
/// use tutti_soundfont_file::SampleHz;
///
/// assert_eq!(SampleHz::new(44_100).map(SampleHz::get), Some(44_100));
/// assert_eq!(SampleHz::new(96_000).map(SampleHz::get), Some(96_000));
/// assert_eq!(SampleHz::new(0), None);
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Unit)]
#[unit(range(min = 1, max = 4_294_967_295))]
pub struct SampleHz(u32);

/// Where a sample's points are.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Content {
    /// In the file.
    Pcm(Pcm),
    /// In the file, compressed. A bank with such a sample is written as a version 3 file.
    Stream(Stream),
    /// In the ROM.
    Rom(RomSpan),
}

/// One recording of a [`Bank`](crate::Bank).
///
/// Which side of a stereo pair it is, the bank records: see
/// [`Bank::push_pair`](crate::Bank::push_pair).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sample {
    /// The name.
    pub name: Name,
    /// The points, or where they are.
    pub content: Content,
    /// The rate the points were taken at.
    pub sample_rate: SampleHz,
    /// The key the sample sounds at its own pitch, or `None` for an unpitched sound, written as
    /// 255 (§7.10).
    pub original_key: Option<NoteNumber>,
    /// The pitch correction to apply on playback, in cents.
    pub correction: i8,
}

impl Sample {
    /// Returns the minimum length of §7.10 the sample or its header's loop breaks, if any.
    ///
    /// It is under 48 points, else a loop under 32, or with under 8 points before or after it. Only
    /// a sample that was read can break one.
    ///
    /// # Examples
    ///
    /// A file whose loop starts at the very first point is kept, and flagged:
    ///
    /// ```
    /// use tutti_soundfont_file::{Bank, InfoText, SampleFault, parse};
    /// # let mut file = tutti_soundfont_file_testing::Bank::default();
    /// # file.samples[0].points = [0, 48, 0, 40];
    /// # let bytes = file.bytes();
    ///
    /// let (bank, _) = Bank::from_sf2(&parse(&bytes)?, InfoText::new("test")?);
    /// let (_, sample) = bank.samples().next().unwrap();
    /// assert_eq!(sample.fault(), Some(SampleFault::LoopStart));
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    #[must_use]
    pub fn fault(&self) -> Option<SampleFault> {
        let (length, start, end) = self.length_and_loop();
        if length < LEAST_POINTS {
            return Some(SampleFault::Short);
        }
        check_loop(length, start, end).err()
    }

    /// The length and the loop of the sample, counted from its first point.
    pub(crate) fn length_and_loop(&self) -> (i64, i64, i64) {
        match &self.content {
            Content::Pcm(pcm) => (pcm.length.into(), pcm.range.start, pcm.range.end),
            Content::Stream(stream) => {
                let range = stream.loop_range();
                (stream.length().into(), range.start, range.end)
            }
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
