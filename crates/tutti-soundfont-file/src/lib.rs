//! Reads, makes and writes SoundFont files: recorded instruments and the rules for playing them.
//!
//! A SoundFont is one file that holds recordings and says which key plays which one. Use this crate
//! to list what is in such a file, change it, or make a new one. To *hear* it, use
//! `tutti-soundfont`.
//!
//! It reads `.sf2` files (version 2.04 of the format) and `.sf3` files, the variant whose
//! recordings are compressed. It works on bytes in memory and does no synthesis.
//!
//! # Quick start
//!
//! Listing the sounds in a file:
//!
//! ```no_run
//! let bytes = std::fs::read("piano.sf2")?;
//! let bank = tutti_soundfont_file::parse(&bytes)?;
//! for preset in bank.presets() {
//!     println!("{}", preset.name.as_text().to_str()?);
//! }
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! # What is in a file
//!
//! - A *sample* is one recording: a list of numbers called *points*, the rate they were taken at,
//!   and the key it sounds at its own pitch. A *loop* is the stretch repeated while a key stays
//!   down.
//! - An *instrument* spreads samples over the keyboard. It is a list of zones.
//! - A *zone* is one rule: for these keys and *velocities* (how hard a key is struck, 0 to 127),
//!   use this, with these settings.
//! - A *generator* is one setting in a zone, such as loudness, pan or filter cutoff.
//! - A *modulator* lets something played, such as velocity or a knob, move a generator.
//! - A *preset* is what a player picks, by bank number and program number. Its zones choose
//!   instruments.
//!
//! # Making a file
//!
//! The steps below build a bank of one square wave, write it as a file and read it back.
//!
//! First the sample. A cycle of 100 points at 44100 Hz sounds at 441 Hz, next to A4 (key 69):
//!
//! ```
//! use tutti_midi1::U7;
//! use tutti_midi1::channel_voice::NoteNumber;
//! use tutti_soundfont_file::{
//!     Bank, Content, Controller, Curve, Destination, Direction, InfoText, Instrument,
//!     InstrumentZone, Modulator, Name, Pcm, Polarity, Preset, PresetZone, Sample, SampleGenerators,
//!     SampleMode, Source, SourceController, Transform, ValueGenerator, ValueGenerators, parse,
//! };
//!
//! let mut bank = Bank::new(InfoText::new("Squares")?);
//! let points: Vec<i16> = (0..200).map(|n| if n % 100 < 50 { 8000 } else { -8000 }).collect();
//! let square = bank.push_sample(Sample {
//!     name: Name::new("square")?,
//!     content: Content::Pcm(Pcm::new(points)?.looped(50..150)?), // one whole cycle
//!     sample_rate: 44_100.try_into()?,
//!     original_key: NoteNumber::new(69),
//!     correction: 0,
//! })?;
//!
//! // A generator: 60 centibels (6 dB) quieter.
//! let mut generators = ValueGenerators::default();
//! generators.set(ValueGenerator::InitialAttenuation, 60);
//!
//! // A modulator: turning controller 74 down closes the low-pass filter.
//! let knob = SourceController::new(U7::new(74).unwrap()).unwrap();
//! let brightness = Modulator {
//!     source: Source {
//!         controller: Controller::ControlChange(knob),
//!         direction: Direction::Negative, // full effect with the knob at zero
//!         polarity: Polarity::Unipolar,
//!         curve: Curve::Linear,
//!     },
//!     destination: Destination::Generator(ValueGenerator::InitialFilterFc),
//!     amount: -6000, // five octaves down
//!     amount_source: Source {
//!         controller: Controller::None, // nothing scales the amount
//!         direction: Direction::Positive,
//!         polarity: Polarity::Unipolar,
//!         curve: Curve::Linear,
//!     },
//!     transform: Transform::Linear,
//! };
//!
//! // An instrument of one zone, for every key, looping the sample.
//! let instrument = bank.push_instrument(Instrument {
//!     name: Name::new("square")?,
//!     global: None,
//!     zones: vec![InstrumentZone {
//!         keys: None,
//!         velocities: None,
//!         generators,
//!         sample_generators: SampleGenerators {
//!             mode: Some(SampleMode::Continuous),
//!             ..Default::default()
//!         },
//!         modulators: vec![brightness],
//!         sample: square,
//!     }],
//! })?;
//!
//! // A preset, bank 0 and program 0, that plays the instrument.
//! let mut preset = Preset::new(Name::new("Square")?, 0, 0);
//! preset.zones.push(PresetZone {
//!     keys: None,
//!     velocities: None,
//!     generators: Default::default(),
//!     modulators: Vec::new(),
//!     instrument,
//! });
//! bank.push_preset(preset)?;
//!
//! // Write the file, read it, and list its presets.
//! let (file, changes) = bank.to_vec()?;
//! assert!(changes.is_empty());
//! let read = parse(&file)?;
//! assert_eq!(read.presets()[0].name.as_text().to_str()?, "Square");
//! assert_eq!(read.samples().len(), 1);
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! # Which type should you use?
//!
//! To look inside a file:
//!
//! - [`parse`] reads the bytes of a whole file into an [`Sf2`].
//! - `Records` (with `std`) reads everything but the sample points, for a player that reads those
//!   from disk.
//!
//! To make or change a file:
//!
//! - [`Bank`] owns everything and checks each change. [`Bank::from_sf2`] starts from a file that
//!   was read.
//! - [`Pcm`] is a sample's points, and `Pcm::compress` (with `sf3`) packs them for an `.sf3` file.
//!
//! # Faults in a file
//!
//! A file whose structure is broken is refused with a [`ParseError`] that names the part at fault.
//!
//! A smaller fault that the specification allows a reader to skip is skipped, and listed by
//! [`Sf2::ignored`]. Where it allows either refusing the file or skipping (§10.4, §10.6, §10.7),
//! the fault is skipped.
//!
//! # What is kept as written
//!
//! The model holds the file's presets, instruments, zones and sample headers. Generator amounts are
//! in the specification's units, not clamped and not added up.
//!
//! Adding a preset's settings to its instrument's (§9.4), the default modulators (§8.4) and moving
//! a sum into its legal range (§10.5) are the work of whatever plays the bank.
//!
//! # Compressed files (SF3)
//!
//! Version 3 of the format stores samples as Ogg Vorbis streams. It has no official specification.
//! This crate follows the [description FluidSynth keeps], the
//! [converter that defines it in practice] and what FluidSynth and Polyphone load.
//!
//! Reading decodes nothing. A sample's [`SampleSource`] says whether it is stored as points or as a
//! stream, and [`SampleData::stream`] gives the bytes. The channel count, the true length and
//! damage inside a stream show only when it is decoded.
//!
//! The length counted for a damaged stream is not proof that a decoder accepts it. A page with a
//! wrong checksum or sequence number is counted here all the same.
//!
//! Where the sources disagree, this crate reads the following:
//!
//! - A stream's end is one past its last byte ([`CompressedSpan`]).
//! - A sample without the compressed flag is read as in version 2, though Polyphone takes its
//!   points for byte offsets.
//! - The `sm24` chunk keeps the size rule of version 2 ([`SampleData`]).
//!
//! [description FluidSynth keeps]: https://github.com/FluidSynth/fluidsynth/blob/master/doc/wiki/SoundFont3Format.md
//! [converter that defines it in practice]: https://github.com/musescore/sftools
//!
//! # Readings of the specification
//!
//! Sections cited as § are those of the *SoundFont Technical Specification* 2.04. Where its text is
//! unclear or contradicts itself, the item concerned states the reading taken: [`KeyRange`],
//! [`Curve`], [`Ignored::UnlinkedSource`], [`PresetZone`], [`Info::engine`], [`SampleData`] and
//! [`SampleHeader::sample_rate`].
//!
//! # Crate features
//!
//! - `std` (off by default): `Bank::read` and `Bank::write` over `std::io`, and `Records`.
//! - `sf3` (off by default): `Pcm::compress`. Reading and rewriting compressed files needs no
//!   feature.
//!
//! The other crates whose types appear here are re-exported, such as [`tutti_units`], so your
//! `Cargo.toml` does not have to list them.
//!
//! The crate is `no_std` with `alloc`.
//!
//! "SoundFont" is a trademark registered to E-mu Systems, Inc. This crate is not affiliated with or
//! endorsed by E-mu Systems or Creative Technology.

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

/// The 24-bit sample point this crate reads and writes, re-exported.
pub use tutti_buffers;

/// The MIDI key numbers and seven-bit values this crate takes and returns, re-exported.
pub use tutti_midi1;

/// The sample rates, cents and frame counts this crate takes and returns, re-exported.
pub use tutti_units;

/// The Vorbis encoder whose [`Quality`] compressing a bank takes,
/// re-exported.
#[cfg(feature = "sf3")]
pub use tutti_vorbis;

// The README's examples are compiled as tests.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct ReadmeDoctests;
