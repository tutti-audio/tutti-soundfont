//! Reads SoundFont 2 compatible banks (*SoundFont Technical Specification* 2.04), and the
//! compressed version 3 banks that extend them, into a validated model.
//!
//! [`parse`] takes the bytes of a whole file and answers an [`Sf2`] or a [`ParseError`]. The
//! crate does no input or output and no synthesis. It is `no_std` with `alloc`.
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
//! [`SampleHeader::rate`].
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

mod bank;
mod error;
mod generator;
mod ignored;
mod info;
mod modulator;
mod ogg;
mod records;
mod riff;
mod sample;
mod sample_data;
mod text;
mod zone;

pub use bank::{Sf2, parse};
pub use error::{ChunkId, ParseError};
pub use generator::{
    ExclusiveClass, KeyRange, SampleGenerators, SampleMode, ValueGenerator, ValueGenerators,
    ValueGeneratorsIter, VelocityRange, ZoneRange,
};
pub use ignored::{Ignored, Level, LowBytesFault};
pub use info::{Info, Version};
pub use modulator::{
    Controller, Curve, Destination, Direction, Modulator, ModulatorIndex, Polarity, Source,
    SourceController, Transform,
};
pub use sample::{
    CompressedSpan, Name, PcmSpan, SampleChannel, SampleHeader, SampleKind, SampleSource,
};
pub use sample_data::SampleData;
pub use text::Text;
pub use zone::{
    Instrument, InstrumentGlobal, InstrumentIndex, InstrumentZone, Preset, PresetGlobal,
    PresetZone, SampleIndex,
};
