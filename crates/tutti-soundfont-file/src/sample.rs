//! Sample headers (§7.10).

use crate::error::ParseError;
use crate::ignored::{Ignored, Log, Place};
use crate::info::Version;
use crate::ogg;
use crate::records::SampleRecord;
use crate::sample_data::SampleData;
use crate::text::{Text, TextError};
use crate::zone::SampleIndex;
use alloc::vec::Vec;
use core::fmt;
use core::ops::Range;
use tutti_midi1::channel_voice::NoteNumber;
use tutti_units::{Cents, SampleRate};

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
/// The bit of `sfSampleType` that marks a compressed sample in a version 3 file.
const COMPRESSED: u16 = 0x10;

/// The name of a preset, an instrument or a sample: up to 20 bytes of ASCII (§7.2).
///
/// Names are case-sensitive and need not be unique. The file pads a short one with zero bytes.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Name([u8; 20]);

impl Name {
    /// Creates a name from `text`.
    ///
    /// # Errors
    ///
    /// Returns a [`TextError`] if `text` is over 20 bytes, is not ASCII or has a zero byte (§7.2,
    /// §7.6, §7.10).
    ///
    /// # Examples
    ///
    /// ```
    /// use tutti_soundfont_file::{Name, TextError};
    ///
    /// assert_eq!(Name::new("Grand Piano")?.as_text().to_str(), Ok("Grand Piano"));
    /// assert_eq!(Name::new("a name much too long to fit"), Err(TextError::TooLong { limit: 20 }));
    /// # Ok::<(), TextError>(())
    /// ```
    pub fn new(text: &str) -> Result<Self, TextError> {
        let bytes = TextError::check(text, 20)?;
        let mut field = [0; 20];
        field[..bytes.len()].copy_from_slice(bytes);
        Ok(Self(field))
    }

    /// The name a record's field states. The bytes after the first zero byte are no part of it
    /// and are zeroed, so that two names that read alike are equal (§7.2 fills the unused bytes
    /// with zeros).
    pub(crate) fn from_field(mut field: [u8; 20]) -> Self {
        let end = field.iter().position(|&b| b == 0).unwrap_or(field.len());
        field[end..].fill(0);
        Self(field)
    }

    /// The 20 bytes of the field.
    pub(crate) fn field(&self) -> [u8; 20] {
        self.0
    }

    /// Returns the name's bytes before the first zero byte, or all 20.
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

/// Which side of a stereo recording a sample is, and the sample it is linked to (§7.10).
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

/// The type a sample header states: its channel, and whether it is in ROM (§4.5, §7.10).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SampleKind {
    /// The channel.
    pub channel: SampleChannel,
    /// Whether the points are in the ROM `irom` names, and not in the file.
    pub rom: bool,
}

/// Where a sample stored as points begins and ends, and its loop.
///
/// All four count points from the start of the sample data, or of the ROM. They are as written: a
/// point outside the data is kept and listed as [`Ignored::SampleBounds`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PcmSpan {
    /// The first point.
    pub start: u32,
    /// The point past the last: the first of the zero points that follow the sample.
    pub end: u32,
    /// The first point of the loop.
    pub loop_start: u32,
    /// The point past the loop, which sounds the same as the one at `loop_start`.
    pub loop_end: u32,
}

/// Where a compressed sample of a version 3 file is, and its loop.
///
/// `first_byte` and `end_byte` count bytes from the start of `smpl`. The loop counts points from
/// the start of the sample once decoded.
///
/// The end is read as one past the last byte. The description of the format says it names the last
/// byte, but the converter that defines the format in practice, and the readers of it, take one
/// past. The file does not state the encoding; Ogg Vorbis is the one in use.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct CompressedSpan {
    /// The stream's first byte.
    pub first_byte: u32,
    /// The byte past its last.
    pub end_byte: u32,
    /// The first sample of the loop, in the decoded sample.
    pub decoded_loop_start: u32,
    /// The sample past the loop, in the decoded sample.
    pub decoded_loop_end: u32,
}

impl CompressedSpan {
    /// Returns the stream's bytes, counted from the start of `smpl`.
    ///
    /// # Examples
    ///
    /// ```
    /// use tutti_soundfont_file::CompressedSpan;
    ///
    /// let span = CompressedSpan {
    ///     first_byte: 100,
    ///     end_byte: 250,
    ///     decoded_loop_start: 8,
    ///     decoded_loop_end: 40,
    /// };
    /// assert_eq!(span.byte_range(), 100..250);
    /// ```
    #[must_use]
    pub fn byte_range(self) -> Range<usize> {
        let index = |byte| usize::try_from(byte).unwrap_or(usize::MAX);
        index(self.first_byte)..index(self.end_byte)
    }
}

/// Where a sample is in its file, which decides what its header's four numbers mean.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SampleSource {
    /// Points of the sample data or of the ROM.
    Pcm(PcmSpan),
    /// A compressed stream in the sample data. Only a version 3 file has one.
    Compressed(CompressedSpan),
}

/// What a file says of one sample (§7.10).
///
/// The converter that defines version 3 writes 0 as every sample's link. So the two sides of a
/// stereo pair it wrote are listed as [`Ignored::SampleLink`] and read as mono.
///
/// # Examples
///
/// Find where a sample's points are:
///
/// ```
/// use tutti_soundfont_file::{SampleSource, parse};
///
/// # let bytes = tutti_soundfont_file_testing::Bank::default().bytes();
/// let bank = parse(&bytes)?;
/// let header = &bank.samples()[0];
/// let SampleSource::Pcm(span) = header.source else {
///     panic!("an .sf2 file stores points");
/// };
/// assert_eq!((span.start, span.end), (0, 48));
/// assert_eq!((span.loop_start, span.loop_end), (8, 40));
/// assert_eq!(u8::from(header.original_key), 60);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SampleHeader {
    /// The name.
    pub name: Name,
    /// Where the sample is.
    pub source: SampleSource,
    /// The rate the points were taken at. A stated 0 reads as 400 Hz.
    ///
    /// §7.10 makes 0 illegal and has a reader use the closest practical rate in place of an
    /// illegal or impractical one. It names 400 to 50,000 Hz as what some hardware can
    /// reproduce. Every other rate is practical in software and is kept, and 0 takes the low end
    /// of that span.
    pub sample_rate: SampleRate,
    /// The key the sample sounds at its own pitch. 255 (unpitched) and 128 to 254 (illegal)
    /// read as 60.
    pub original_key: NoteNumber,
    /// Whether the header states 255, an unpitched sound.
    pub unpitched: bool,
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
    version: Version,
    frames: usize,
    data: Option<SampleData<'_>>,
    has_irom: bool,
    log: &mut Log,
) -> Result<Vec<SampleHeader>, ParseError> {
    let records = &records[..records.len().saturating_sub(1)];
    // The flag is no part of the type in a version 3 file; in version 2 it makes it undefined.
    let flag = if version.major == 3 { COMPRESSED } else { 0 };
    let mut out = Vec::with_capacity(records.len());
    for (record, sample) in records.iter().enumerate() {
        let rom = sample.kind & ROM != 0;
        if rom && !has_irom {
            return Err(ParseError::RomWithoutIrom { sample: record });
        }
        let mut ignore = |what| log.push(Place::Shdr, record, what);
        let flagged = sample.kind & COMPRESSED != 0;
        let compressed = flagged && version.major == 3;

        let source = if compressed {
            let span = CompressedSpan {
                first_byte: sample.start,
                end_byte: sample.end,
                decoded_loop_start: sample.loop_start,
                decoded_loop_end: sample.loop_end,
            };
            // A compressed ROM sample has no bytes here to look at.
            if let (false, Some(data)) = (rom, data) {
                match data.stream(span) {
                    None => ignore(Ignored::StreamBounds { record }),
                    Some(stream) => {
                        let last = span.decoded_loop_start.max(span.decoded_loop_end);
                        if ogg::vorbis_frames(stream).is_some_and(|n| u64::from(last) > n) {
                            ignore(Ignored::StreamLoop { record });
                        }
                    }
                }
            }
            SampleSource::Compressed(span)
        } else {
            let points = [sample.end, sample.loop_start, sample.loop_end, sample.start];
            let outside = |point: u32| usize::try_from(point).map_or(true, |p| p > frames);
            let wrong = points.into_iter().any(outside) || sample.start > sample.end;
            if !rom && !flagged && wrong {
                ignore(Ignored::SampleBounds { record });
            }
            SampleSource::Pcm(PcmSpan {
                start: sample.start,
                end: sample.end,
                loop_start: sample.loop_start,
                loop_end: sample.loop_end,
            })
        };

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

        let channel = channel_type(sample.kind & !flag).map(|channel| {
            let linked = || {
                let other = usize::from(sample.link);
                let target = records.get(other).filter(|_| other != record)?;
                let side = channel_type(target.kind & !flag);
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
        if flagged && !compressed {
            ignore(Ignored::CompressedInVersion2 { record });
        } else if channel.is_none() || (compressed && rom) {
            ignore(Ignored::SampleType { record });
        }
        // No source describes a compressed sample in a ROM.
        let usable = channel.filter(|_| !(compressed && rom));

        out.push(SampleHeader {
            name: Name::from_field(sample.name),
            source,
            sample_rate: SampleRate::from_hz(rate).unwrap_or(SampleRate::DEFAULT),
            original_key: key,
            unpitched: sample.original_key == UNPITCHED,
            correction: Cents::new(f64::from(sample.correction)),
            kind: usable.map(|channel| SampleKind { channel, rom }),
        });
    }
    Ok(out)
}
