//! What a SoundFont 2 compatible bank sounds (*SoundFont Technical Specification* 2.04).
//!
//! A [`Bank`] is made once from a model that [`tutti_soundfont_file::parse`] read: it copies the sample data
//! into one allocation and lays every preset over its instruments (§9.4). A note is then a filter
//! over a preset's [`Region`]s by key and velocity. A [`BankLoader`] makes a [`Bank`] from a file's
//! bytes a step at a time, for a host that shows progress or gives up midway. The crate does no input or output, knows no
//! graph, and is `no_std` with `alloc`.
//!
//! "SoundFont" is a trademark registered to E-mu Systems, Inc.
//!
//! # Compressed banks
//!
//! A version 3 (SF3) bank may hold samples as Ogg Vorbis streams. The `sf3` feature, off by
//! default, decodes them when the [`Bank`] is made; without it such a bank is refused with
//! [`BankError::CompressedSample`].
//!
//! Streams chained in the bytes of one sample (RFC 3533 §4) are all decoded, one after the other.
//! A later stream that is not mono, or at another rate than the first, makes the sample
//! unusable ([`SampleFault`]).
//!
//! # Playing from disk
//!
//! A load made with `BankLoader::streamed` (with the `std` feature) keeps of each sample the
//! points a note can need within [`StreamSettings::lead`] of its start, over every region that
//! plays it, and a short loop whole. The rest comes a page at a time: the app reads where each
//! [`Voice`] is ([`Voice::playheads`]), asks what it reads next (`Bank::upcoming`), loads those
//! pages from the file (`Bank::open_sample`) and gives the voice a [`Window`] of them. The
//! [`WindowPlanner`](https://docs.rs/tutti-dsp-paging) of `tutti-dsp-paging` says which. The
//! crate starts no thread, and nothing a voice calls allocates, locks or waits.
//!
//! What the crate takes a note's highest pitch from, for how much of a sample stays in memory,
//! is in the bank: its tuning, the depths of its envelope and LFOs and of its modulators, and two
//! semitones of pitch wheel. A host that bends further or tunes higher finds the frames late,
//! and they are counted.
//!
//! # Saving a preset
//!
//! The `serde` feature, off by default, gives `Serialize` and `Deserialize` to [`PresetBank`] and
//! to the MIDI values of `tutti-midi1`, so an app saves a preset as its bank and program numbers.
//!
//! # Modulators
//!
//! [`Layer::value`] is a generator's value for one note: the amounts of the zones, the
//! modulators (§9.5) with the nine default ones of §8.4, and the channel's NRPN offset (§9.6),
//! clamped to the generator's range (§10.5). The tenth default modulator, pitch wheel to pitch
//! (§8.4.10), is the host's: it gives the channel's pitch, tuning and wheel together.
//!
//! # The voice
//!
//! A [`Voice`] sounds one region for one [`Strike`]: a host starts it, releases it and has it
//! [add its frames](Voice::render) to a dry signal and two effect sends.
//!
//! # Readings of the specification
//!
//!
//! Where the text is unclear or disagrees with itself, the item concerned states the reading and
//! cites the section: [`Layer::layout`] (where a sample ends and when it loops),
//! [`Layer::is_instant`] (the time -32768), [`Layer::value`] (how a source maps, the default
//! modulators' slips, links, and the NRPN reach), [`Voice`] (how it plays) and [`Bank::new`] (which modulators are
//! identical).

#![cfg_attr(not(test), no_std)]
#![cfg_attr(docsrs, feature(doc_cfg))]
#![forbid(unsafe_code)]

extern crate alloc;
#[cfg(feature = "std")]
extern crate std;

mod bank;
mod channel;
mod layer;
mod loader;
mod modulator;
mod pool;
#[cfg(feature = "std")]
mod resident;
mod resolve;
#[cfg(feature = "sf3")]
mod sf3;
mod store;
#[cfg(feature = "std")]
mod streamed;
mod voice;

pub use bank::{Bank, BankError, PresetBank, PresetId, PresetInfo, Region, RegionId};
pub use channel::ChannelInputs;
pub use layer::{Layer, NoteSources};
pub use loader::{BankLoader, LoadError};
pub use pool::SamplePoints;
#[cfg(feature = "sf3")]
#[cfg_attr(docsrs, doc(cfg(feature = "sf3")))]
pub use sf3::{SampleFault, UnusableSample};
#[cfg(feature = "std")]
#[cfg_attr(docsrs, doc(cfg(feature = "std")))]
pub use streamed::{OpenSampleError, ReadSeek, SampleFile, SourceError};
pub use tutti_dsp_paging::{
    Lead, LeadError, PagedSample, SampleId, StreamSettings, Window, WindowFilling,
};
pub use tutti_dsp_sample::{ReadRate, ReaderState, TouchedSpans};
pub use voice::{Glide, Mix, Outputs, Playhead, Strike, Voice, VoiceSettings};
