//! What was skipped or substituted in reading a file.

use crate::error::ChunkId;
use alloc::vec::Vec;
use core::fmt;

/// The preset level (`pbag`, `pmod`, `pgen`) or the instrument level (`ibag`, `imod`, `igen`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Level {
    /// Preset zones.
    Preset,
    /// Instrument zones.
    Instrument,
}

impl fmt::Display for Level {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Preset => "preset",
            Self::Instrument => "instrument",
        })
    }
}

/// Why `sm24` does not count (§6.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum LowBytesFault {
    /// There is no `smpl` for it to extend.
    NoSampleData,
    /// The file's version is below 2.04.
    Version,
    /// Its size is not half that of `smpl`, rounded up to even.
    Size,
}

impl fmt::Display for LowBytesFault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NoSampleData => "there is no smpl chunk to extend",
            Self::Version => "the file's version is below 2.04",
            Self::Size => "its size is not half that of smpl, rounded up to even",
        })
    }
}

/// One thing that was skipped or replaced while reading (§10.2 to §10.7).
///
/// [`Sf2::ignored`](crate::Sf2::ignored) lists them. Each prints as a sentence you can show a user.
///
/// A `record` is the index of a record in the chunk the variant concerns: the generator chunk
/// (`pgen`, `igen`) for a generator, the modulator chunk (`pmod`, `imod`) for a modulator, the bag
/// chunk (`pbag`, `ibag`) for a zone, and `phdr`, `inst` or `shdr` otherwise.
///
/// # Examples
///
/// A file whose sample states a rate of 0 still loads, and says so:
///
/// ```
/// use tutti_soundfont_file::{Ignored, parse};
/// # let mut file = tutti_soundfont_file_testing::Bank::default();
/// # file.samples[0].rate = 0;
/// # let bytes = file.bytes();
///
/// let bank = parse(&bytes)?;
/// assert_eq!(bank.ignored(), [Ignored::SampleRate { record: 0 }]);
/// assert_eq!(bank.samples()[0].sample_rate.get(), 400.0);
/// assert_eq!(bank.ignored()[0].to_string(), "shdr record 0 has a rate of 0, read as 400 Hz");
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Ignored {
    /// An INFO sub-chunk that is unknown (§3.2, §10.2), or a second copy of a known one.
    InfoChunk {
        /// The sub-chunk.
        chunk: ChunkId,
    },
    /// An INFO string that is not terminated by a zero byte, is over its length limit or, for
    /// `ICRD` to `ISFT`, is not ASCII (§5.2 to §5.11).
    InfoString {
        /// The sub-chunk.
        chunk: ChunkId,
    },
    /// The mandatory `isng` or `INAM` is absent (§5.2, §5.3).
    MissingInfo {
        /// The sub-chunk.
        chunk: ChunkId,
    },
    /// `irom` or `iver` is unusable, or one is there without the other, so the file's ROM
    /// cannot be identified (§5.4, §5.5).
    Rom {
        /// The sub-chunk at fault, or the one that is absent.
        chunk: ChunkId,
    },
    /// `sm24` does not count: the samples have 16 bits (§6.2).
    LowBytes {
        /// Why.
        fault: LowBytesFault,
    },
    /// Bag, generator or modulator records before the first one any header reaches. The
    /// specification does not speak of them; nothing can reach them.
    Unreferenced {
        /// The chunk that holds them.
        chunk: ChunkId,
        /// How many records, counted from the start of the chunk.
        records: usize,
    },
    /// A preset with no zone; it is not in [`Sf2::presets`](crate::Sf2::presets) (§7.2).
    ZonelessPreset {
        /// Its `phdr` record.
        record: usize,
    },
    /// An instrument with no zone (§7.6). It stays in
    /// [`Sf2::instruments`](crate::Sf2::instruments), so that indices stand, with no zone.
    ///
    /// The clause in §7.6 that calls for this names a preset, in a section about instruments;
    /// it is read as meaning an instrument.
    ZonelessInstrument {
        /// Its `inst` record.
        record: usize,
    },
    /// A zone that lacks its `instrument` or `sampleID` generator and is not a global zone
    /// (§7.3, §7.7).
    ZoneWithoutTerminal {
        /// The level.
        level: Level,
        /// The bag record.
        record: usize,
    },
    /// A global zone left with no generator and no modulator (§7.3, §7.7).
    EmptyGlobalZone {
        /// The level.
        level: Level,
        /// The bag record.
        record: usize,
    },
    /// A generator after the zone's `instrument` or `sampleID` generator (§7.5, §7.9).
    GeneratorAfterTerminal {
        /// The level.
        level: Level,
        /// The generator record.
        record: usize,
    },
    /// A `keyRange` that is not first, or a `velRange` preceded by something other than a
    /// `keyRange` (§7.5, §7.9).
    MisplacedRange {
        /// The level.
        level: Level,
        /// The generator record.
        record: usize,
    },
    /// A generator that a later one with the same operator replaces (§7.5, §7.9).
    RepeatedGenerator {
        /// The level.
        level: Level,
        /// The earlier generator record.
        record: usize,
    },
    /// A generator whose operator is unused, reserved or not defined (§8.1.2, §10.3).
    UnknownGenerator {
        /// The level.
        level: Level,
        /// The generator record.
        record: usize,
    },
    /// A generator that may not appear where it does: a sample or substitution generator in a
    /// preset zone, `instrument` in an instrument zone, `sampleID` in a preset zone, or
    /// `sampleModes` in a global zone (§8.1.2, §8.5, §10.7).
    WrongLevelGenerator {
        /// The level.
        level: Level,
        /// The generator record.
        record: usize,
    },
    /// A range, key, velocity or exclusive class outside its legal values (§10.4).
    IllegalAmount {
        /// The level.
        level: Level,
        /// The generator record.
        record: usize,
    },
    /// A modulator whose source or amount source is not defined (§7.4, §8.2, §10.3).
    UnknownSource {
        /// The level.
        level: Level,
        /// The modulator record.
        record: usize,
    },
    /// A modulator whose transform is not defined (§7.4, §8.3).
    UnknownTransform {
        /// The level.
        level: Level,
        /// The modulator record.
        record: usize,
    },
    /// A modulator whose destination is not a value generator (§7.4, §8.1.1).
    UnknownDestination {
        /// The level.
        level: Level,
        /// The modulator record.
        record: usize,
    },
    /// A modulator that a later one of the zone with the same source, destination and amount
    /// source replaces (§7.4, §7.8).
    RepeatedModulator {
        /// The level.
        level: Level,
        /// The earlier modulator record.
        record: usize,
    },
    /// A modulator that names `link` as its amount source (§7.4, §8.2.1).
    LinkedAmountSource {
        /// The level.
        level: Level,
        /// The modulator record.
        record: usize,
    },
    /// A modulator whose link destination is past its zone, or names a modulator that is
    /// ignored or whose source is not `link` (§7.4, §9.5.4).
    DanglingLink {
        /// The level.
        level: Level,
        /// The modulator record.
        record: usize,
    },
    /// A modulator that is part of a circle of links (§7.4, §9.5.4).
    CircularLink {
        /// The level.
        level: Level,
        /// The modulator record.
        record: usize,
    },
    /// A modulator whose source is `link` and that nothing links to.
    ///
    /// The clause of §7.4 for this case names the amount source, `sfModAmtSrcOper`. The same
    /// section lets a link feed only the source, `sfModSrcOper`, of another modulator, so the
    /// clause is read as meaning `sfModSrcOper`; an amount source of `link` is ignored by a
    /// clause of its own.
    UnlinkedSource {
        /// The level.
        level: Level,
        /// The modulator record.
        record: usize,
    },
    /// A sample type that is none of the eight defined: the header's
    /// [`kind`](crate::SampleHeader::kind) is `None` (§4.5, §10.4).
    SampleType {
        /// The `shdr` record.
        record: usize,
    },
    /// A left, right or linked sample whose link names no other header, or a left or right one
    /// whose link is not the other side: the sample reads as mono (§7.10, §10.4).
    SampleLink {
        /// The `shdr` record.
        record: usize,
    },
    /// A RAM sample with a start, end or loop point outside the sample data, or a start past
    /// its end (§7.10). The header keeps the points as written.
    SampleBounds {
        /// The `shdr` record.
        record: usize,
    },
    /// A sample flagged as compressed in a version 2 file, where the flag makes an undefined
    /// type: its [`kind`](crate::SampleHeader::kind) is `None`.
    CompressedInVersion2 {
        /// The `shdr` record.
        record: usize,
    },
    /// A compressed sample whose byte range is empty or outside `smpl`:
    /// [`SampleData::stream`](crate::SampleData::stream) answers `None` for it.
    StreamBounds {
        /// The `shdr` record.
        record: usize,
    },
    /// A compressed sample with a loop point past the length its Ogg Vorbis stream decodes to.
    /// It is listed only when the stream states that length; the points are kept as written.
    StreamLoop {
        /// The `shdr` record.
        record: usize,
    },
    /// A sample rate of 0, read as 400 (§7.10).
    SampleRate {
        /// The `shdr` record.
        record: usize,
    },
    /// An original key from 128 to 254, read as 60 (§7.10).
    OriginalKey {
        /// The `shdr` record.
        record: usize,
    },
}

impl fmt::Display for Ignored {
    /// A phrase that names the record or chunk and what was wrong with it.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Self::InfoChunk { chunk } => {
                write!(f, "an unknown or repeated {chunk} chunk in the INFO list")
            }
            Self::InfoString { chunk } => write!(
                f,
                "the {chunk} string is unterminated, too long or not ASCII"
            ),
            Self::MissingInfo { chunk } => write!(f, "the mandatory {chunk} chunk is absent"),
            Self::Rom { chunk } => write!(
                f,
                "the ROM is not identified: {chunk} is absent or unusable"
            ),
            Self::LowBytes { fault } => write!(f, "the sm24 chunk does not count: {fault}"),
            Self::Unreferenced { chunk, records } => write!(
                f,
                "nothing reaches some records of {chunk} ({records} of them)"
            ),
            Self::ZonelessPreset { record } => {
                write!(f, "the preset at phdr record {record} has no zone")
            }
            Self::ZonelessInstrument { record } => {
                write!(f, "the instrument at inst record {record} has no zone")
            }
            Self::ZoneWithoutTerminal { level, record } => write!(
                f,
                "the {level} zone at bag record {record} lacks its closing generator"
            ),
            Self::EmptyGlobalZone { level, record } => {
                write!(f, "the {level} global zone at bag record {record} is empty")
            }
            Self::GeneratorAfterTerminal { level, record } => write!(
                f,
                "{level} generator record {record} follows the zone's closing generator"
            ),
            Self::MisplacedRange { level, record } => write!(
                f,
                "{level} generator record {record} is a range out of its place"
            ),
            Self::RepeatedGenerator { level, record } => write!(
                f,
                "{level} generator record {record} is replaced by a later one"
            ),
            Self::UnknownGenerator { level, record } => write!(
                f,
                "{level} generator record {record} has an unknown or unused operator"
            ),
            Self::WrongLevelGenerator { level, record } => write!(
                f,
                "{level} generator record {record} may not appear in that zone"
            ),
            Self::IllegalAmount { level, record } => {
                write!(f, "{level} generator record {record} has an illegal amount")
            }
            Self::UnknownSource { level, record } => {
                write!(f, "{level} modulator record {record} has an unknown source")
            }
            Self::UnknownTransform { level, record } => write!(
                f,
                "{level} modulator record {record} has an unknown transform"
            ),
            Self::UnknownDestination { level, record } => write!(
                f,
                "{level} modulator record {record} has an unknown destination"
            ),
            Self::RepeatedModulator { level, record } => write!(
                f,
                "{level} modulator record {record} is replaced by a later one"
            ),
            Self::LinkedAmountSource { level, record } => write!(
                f,
                "{level} modulator record {record} has a link as its amount source"
            ),
            Self::DanglingLink { level, record } => write!(
                f,
                "{level} modulator record {record} links to no modulator that takes a link"
            ),
            Self::CircularLink { level, record } => write!(
                f,
                "{level} modulator record {record} is part of a circle of links"
            ),
            Self::UnlinkedSource { level, record } => write!(
                f,
                "nothing links to {level} modulator record {record}, whose source is a link"
            ),
            Self::SampleType { record } => {
                write!(f, "shdr record {record} has an undefined sample type")
            }
            Self::SampleLink { record } => write!(
                f,
                "shdr record {record} links to no partner and reads as mono"
            ),
            Self::SampleBounds { record } => write!(
                f,
                "shdr record {record} has points outside the sample data or out of order"
            ),
            Self::CompressedInVersion2 { record } => write!(
                f,
                "shdr record {record} is flagged as compressed in a version 2 file"
            ),
            Self::StreamBounds { record } => write!(
                f,
                "shdr record {record} has a byte range that is empty or outside the sample data"
            ),
            Self::StreamLoop { record } => write!(
                f,
                "shdr record {record} has loop points past the decoded length of its stream"
            ),
            Self::SampleRate { record } => {
                write!(f, "shdr record {record} has a rate of 0, read as 400 Hz")
            }
            Self::OriginalKey { record } => write!(
                f,
                "shdr record {record} has an illegal original key, read as 60"
            ),
        }
    }
}

/// The chunks in file order, the major key of [`Log`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Place {
    Info,
    SampleData,
    Phdr,
    Pbag,
    Pmod,
    Pgen,
    Inst,
    Ibag,
    Imod,
    Igen,
    Shdr,
}

/// What was ignored, gathered in any order and answered in file order.
#[derive(Debug, Default)]
pub(crate) struct Log(Vec<(Place, usize, Ignored)>);

impl Log {
    pub(crate) fn push(&mut self, place: Place, at: usize, what: Ignored) {
        self.0.push((place, at, what));
    }

    pub(crate) fn into_file_order(mut self) -> Vec<Ignored> {
        self.0.sort_by_key(|&(place, at, _)| (place, at));
        self.0.into_iter().map(|(_, _, what)| what).collect()
    }
}
