//! Reads SoundFont 2 compatible banks (*SoundFont Technical Specification* 2.04), and the
//! compressed version 3 banks that extend them, into a validated model, and makes and writes banks.
//!
//! [`parse`] takes the bytes of a whole file and answers an [`Sf2`] or a [`ParseError`]. The
//! crate opens no file and does no synthesis. It is `no_std` with `alloc`; the `std` feature, off
//! by default, adds `Bank::read` and `Bank::write` over `std::io`, and the `sf3` feature the
//! encoding of samples.
//!
//! "SoundFont" is a trademark registered to E-mu Systems, Inc.
//!
//! # Refused, or read with each fault listed
//!
//! A file whose structure is unsound (§10.1) is refused with a [`ParseError`] that names the
//! chunk. A fault the specification says to ignore, or lets a reader ignore, is skipped and
//! listed by [`Sf2::ignored`]; where the specification allows either rejecting the file or
//! ignoring the fault (§10.4, §10.6, §10.7), it is ignored.
//!
//! # Version 3
//!
//! Version 3 stores samples as compressed streams, Ogg Vorbis in practice. It has no official
//! specification; the reading here follows the [description FluidSynth keeps] of it, the
//! [converter that defines it in practice] and what FluidSynth and Polyphone load. A
//! sample's [`SampleSource`] says whether its four points are PCM ([`PcmSpan`]) or a byte
//! range with its own loop ([`CompressedSpan`]), and [`SampleData::stream`] gives the bytes.
//! Nothing is decoded: what only decoding shows (the channel count, the true length, a broken
//! stream) is the decoder's to find.
//!
//! Where those sources disagree: the end of a byte range is one past its last byte
//! ([`CompressedSpan`]); a sample without the flag keeps the version 2 reading, though
//! Polyphone takes its points for byte offsets; and `sm24` keeps the version 2 size rule
//! ([`SampleData`]).
//!
//! [description FluidSynth keeps]: https://github.com/FluidSynth/fluidsynth/blob/master/doc/wiki/SoundFont3Format.md
//! [converter that defines it in practice]: https://github.com/musescore/sftools
//!
//! # Making a bank
//!
//! A [`Bank`] owns its samples and records, and every change to it is checked, so it states
//! nothing a file may not. [`Bank::to_vec`] writes it as a file, the same bank
//! giving the same bytes; what only the whole bank shows is an [`EncodeError`]. [`Bank::from_sf2`] makes one of a bank that was read, repairing
//! nothing: what a bank cannot hold is left out and listed by [`Change`]. A sample that breaks
//! a minimum length of §7.10 is kept as read and listed; see [`Sample::fault`]. [`Bank::repair`]
//! adds the points such a sample lacks, when the caller asks.
//!
//! A compressed sample is a [`Stream`], the Ogg Vorbis bytes of it. One that was read is kept
//! as it is and written byte for byte, never encoded again. The `sf3` feature, off by default, adds
//! `Pcm::compress`, which encodes a sample's points at a quality the caller chooses. A bank with such a sample is written
//! as a version 3.4 file, and one with none as version 2.04.
//!
//! Where the specification words a rule of a file being written as a requirement, a written
//! file holds to it: the minimum lengths of §7.10 and the eight points around a loop of §6.3
//! (refused by name, or rewritten for a loop no zone plays), and the ROM identification of §5.4
//! and §5.5. Where it words one as advice, the items say what is done:
//! [`Pcm::looped`] and [`Bank::match_loop_points`] (matching points around a loop, which
//! reading leaves as they are), [`InfoText::date`] and [`InfoText::tools`].
//! A rate is a [`SampleHz`], any but 0: the span §7.10 advises keeping to is for hardware.
//!
//! Three pieces of advice can be met only by changing what a bank sounds: matched points around
//! a loop (§6.3, §7.10), and a stereo pair that is in one instrument, once for each note
//! (§7.10). A bank that breaks one is written as it is and each case listed as a [`Change`].
//! This follows what the specification says of a bank read with two presets, instruments or
//! samples of one name (§7.2, §7.6, §7.10): none is to be dropped, and each may stay as it was
//! read. A requirement is different: [`Bank::to_vec`] refuses what breaks one, or rewrites it
//! where that changes nothing sounded. Unique names and preset numbers (§7.2, §7.6, §7.10) are
//! met that way, by stating others for the later of two, listed as a [`Change`].
//!
//! # What the model holds
//!
//! Presets, instruments, their zones and sample headers, as the file states them: a zone's
//! generator amounts are in the specification's units, unclamped and unsummed. Layering a
//! preset over its instruments (§9.4), the default modulators (§8.4) and the substitution of
//! the nearest value for one out of range (§10.5), which is a rule about sums, are a
//! synthesizer's.
//!
//! # Readings of the specification
//!
//! Where the text is unclear or disagrees with itself, the item concerned states the reading
//! and cites the section: [`KeyRange`] (the order of a range's two bytes), [`Curve`]
//! (which source types exist), [`Ignored::UnlinkedSource`] (a slip in §7.4),
//! [`PresetZone`] (which zone is global), [`Info::engine`], [`SampleData`] and
//! [`SampleHeader::sample_rate`].
//!
//! # Example
//!
//! ```
//! use tutti_soundfont_file::{ParseError, parse};
//!
//! assert_eq!(parse(b"RIFF\x04\0\0\0WAVE").unwrap_err(), ParseError::NotSoundFont);
//! ```

#![cfg_attr(not(test), no_std)]
#![cfg_attr(docsrs, feature(doc_cfg))]
#![forbid(unsafe_code)]

extern crate alloc;
#[cfg(feature = "std")]
extern crate std;

mod bank;
mod bank_info;
#[cfg(feature = "sf3")]
mod compress;
mod content;
mod convert;
mod error;
mod generator;
mod ignored;
mod info;
#[cfg(feature = "std")]
mod io;
mod modulator;
mod ogg;
#[cfg(feature = "std")]
mod outline;
mod owned;
mod records;
mod repair;
mod rewrite;
mod riff;
mod sample;
mod sample_data;
mod stream;
mod text;
mod write;
mod zone;

pub use bank::{Sf2, parse};
pub use bank_info::BankInfo;
pub use content::{Content, Pcm, Points, RomSpan, Sample, SampleFault, SampleHz};
pub use convert::Change;
pub use error::{ChunkId, ParseError};
pub use generator::{
    ExclusiveClass, KeyRange, SampleGenerators, SampleMode, ValueGenerator, ValueGenerators,
    ValueGeneratorsIter, VelocityRange, ZoneRange,
};
pub use ignored::{Ignored, Level, LowBytesFault};
pub use info::{Info, Version};
#[cfg(feature = "std")]
#[cfg_attr(docsrs, doc(cfg(feature = "std")))]
pub use io::{ReadError, WriteError};
pub use modulator::{
    Controller, Curve, Destination, Direction, Modulator, ModulatorIndex, Polarity, Source,
    SourceController, Transform,
};
#[cfg(feature = "std")]
#[cfg_attr(docsrs, doc(cfg(feature = "std")))]
pub use outline::{Records, SampleDataAt};
pub use owned::{Bank, BankError, PresetIndex};
pub use repair::RepairError;
pub use sample::{
    CompressedSpan, Name, PcmSpan, SampleChannel, SampleHeader, SampleKind, SampleSource,
};
pub use sample_data::SampleData;
pub use stream::Stream;
pub use text::{InfoText, Text, TextError};
#[cfg(feature = "sf3")]
#[cfg_attr(docsrs, doc(cfg(feature = "sf3")))]
pub use tutti_vorbis::Quality;
pub use write::EncodeError;
pub use zone::{
    Instrument, InstrumentGlobal, InstrumentIndex, InstrumentZone, Preset, PresetGlobal,
    PresetZone, SampleIndex,
};
