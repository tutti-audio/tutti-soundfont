//! Sample headers (§7.10).

use crate::error::ParseError;
use crate::ignored::{Ignored, Log, Place};
use crate::records::SampleRecord;
use crate::text::Text;
use crate::zone::SampleIndex;
use alloc::vec::Vec;
use core::fmt;
use tutti_midi1::channel_voice::NoteNumber;
use tutti_units::{Cents, SampleRate, Samples};

/// The rate a stated 0 reads as.
const LEAST_PRACTICAL_RATE: u32 = 400;
/// The original key of an unpitched sound (§7.10).
const UNPITCHED: u8 = 255;
/// What an unpitched or illegal original key reads as (§7.10).
const MIDDLE_C: NoteNumber = NoteNumber::new(60).unwrap();

/// The bit of `sfSampleType` that marks a ROM sample, and the four types below it (§4.5).
const ROM: u16 = 0x8000;
const MONO: u16 = 1;
const RIGHT: u16 = 2;
const LEFT: u16 = 4;
const LINKED: u16 = 8;

/// The name of a preset, an instrument or a sample: 20 bytes of ASCII, padded at the end with
/// zero bytes (§7.2). Names are case-sensitive and need not be unique.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Name([u8; 20]);

impl Name {
    pub(crate) fn new(bytes: [u8; 20]) -> Self {
        Self(bytes)
    }

    /// The name's bytes before the first zero byte, or all 20.
    #[must_use]
    pub fn as_text(&self) -> Text<'_> {
        Text::until_zero(&self.0)
    }
}

impl fmt::Debug for Name {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("Name").field(&self.as_text()).finish()
    }
}

/// Where a sample's channel stands, and the header its link names (§7.10).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SampleChannel {
    /// A mono sample. Its link field is not read.
    Mono,
    /// The left half of a pair; the index is the right half's header.
    Left(SampleIndex),
    /// The right half of a pair; the index is the left half's header.
    Right(SampleIndex),
    /// A sample linked to another, a type the specification does not yet define fully.
    Linked(SampleIndex),
}

/// `sfSampleType` with its link (§4.5, §7.10).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SampleKind {
    /// The channel.
    pub channel: SampleChannel,
    /// Whether the points are in the ROM `irom` names, and not in the file.
    pub rom: bool,
}

/// A sample header (`sfSample`, §7.10). The four points count from the start of the sample data,
/// or of the ROM, and are as written: a point outside the data is listed as
/// [`Ignored::SampleBounds`] and kept.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SampleHeader {
    /// The name.
    pub name: Name,
    /// The first point.
    pub start: u32,
    /// The point past the last: the first of the zero points that follow the sample.
    pub end: u32,
    /// The first point of the loop.
    pub loop_start: u32,
    /// The point past the loop, which sounds the same as the one at `loop_start`.
    pub loop_end: u32,
    /// The rate the points were taken at. A stated 0 reads as 400 Hz.
    ///
    /// §7.10 makes 0 illegal and has a reader use the closest practical rate in place of an
    /// illegal or impractical one. It names 400 to 50,000 Hz as what some hardware can
    /// reproduce. Every other rate is practical in software and is kept, and 0 takes the low end
    /// of that span.
    pub rate: SampleRate,
    /// The key the sample sounds at its own pitch. 255 (unpitched) and 128 to 254 (illegal)
    /// read as 60.
    pub original_key: NoteNumber,
    /// The tuning correction to apply on playback.
    pub correction: Cents,
    /// The channel and where the points are, or `None` for a type the specification does not
    /// define.
    pub kind: Option<SampleKind>,
}

/// The channel type of `kind`, without the ROM flag.
fn channel_type(kind: u16) -> Option<u16> {
    let channel = kind & !ROM;
    matches!(channel, MONO | RIGHT | LEFT | LINKED).then_some(channel)
}

/// The headers, without the terminal record.
pub(crate) fn read(
    records: &[SampleRecord],
    frames: Samples,
    has_irom: bool,
    log: &mut Log,
) -> Result<Vec<SampleHeader>, ParseError> {
    let records = &records[..records.len().saturating_sub(1)];
    let mut out = Vec::with_capacity(records.len());
    for (record, sample) in records.iter().enumerate() {
        let rom = sample.kind & ROM != 0;
        if rom && !has_irom {
            return Err(ParseError::RomWithoutIrom { sample: record });
        }
        let mut ignore = |what| log.push(Place::Shdr, record, what);

        let points = [sample.end, sample.loop_start, sample.loop_end, sample.start];
        let outside = |point: u32| usize::try_from(point).map_or(true, |p| p > frames.get());
        if !rom && (points.into_iter().any(outside) || sample.start > sample.end) {
            ignore(Ignored::SampleBounds { record });
        }

        let rate = if sample.rate == 0 {
            ignore(Ignored::SampleRate { record });
            LEAST_PRACTICAL_RATE
        } else {
            sample.rate
        };
        let key = NoteNumber::new(sample.original_key).unwrap_or_else(|| {
            if sample.original_key != UNPITCHED {
                ignore(Ignored::OriginalKey { record });
            }
            MIDDLE_C
        });

        let channel = channel_type(sample.kind).map(|channel| {
            let linked = || {
                let other = usize::from(sample.link);
                let target = records.get(other).filter(|_| other != record)?;
                let side = channel_type(target.kind);
                let fits = match channel {
                    LEFT => side == Some(RIGHT),
                    RIGHT => side == Some(LEFT),
                    _ => true,
                };
                fits.then_some(SampleIndex::new(sample.link))
            };
            if channel == MONO {
                return SampleChannel::Mono;
            }
            let Some(other) = linked() else {
                ignore(Ignored::SampleLink { record });
                return SampleChannel::Mono;
            };
            match channel {
                LEFT => SampleChannel::Left(other),
                RIGHT => SampleChannel::Right(other),
                _ => SampleChannel::Linked(other),
            }
        });
        if channel.is_none() {
            ignore(Ignored::SampleType { record });
        }

        out.push(SampleHeader {
            name: Name::new(sample.name),
            start: sample.start,
            end: sample.end,
            loop_start: sample.loop_start,
            loop_end: sample.loop_end,
            rate: SampleRate::from_hz(rate).unwrap_or(SampleRate::DEFAULT),
            original_key: key,
            correction: Cents::new(f64::from(sample.correction)),
            kind: channel.map(|channel| SampleKind { channel, rom }),
        });
    }
    Ok(out)
}
