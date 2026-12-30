//! Plays SoundFont files: picks the recordings a note needs and turns them into audio.
//!
//! A SoundFont is one file with recorded instruments in it. This crate takes a file that
//! [`tutti_soundfont_file::parse`] has read, lets you pick a preset (a sound, such as a piano), and
//! renders the notes you play on it. It opens no device and starts no thread: you ask it for the
//! next frames. A *frame* is one time step of audio.
//!
//! # Quick start
//!
//! The steps below make a file with one square wave in it, then play a note of it.
//!
//! A real program reads its file from disk. Here [`tutti_soundfont_file`] makes one, which shows
//! what is inside: a *sample* (the recording), an *instrument* (which keys play which sample) and a
//! *preset* (what a player picks):
//!
//! ```
//! use tutti_soundfont::tutti_midi1::U7;
//! use tutti_soundfont::tutti_midi1::channel_voice::NoteNumber;
//! use tutti_soundfont::tutti_soundfont_file::{
//!     Bank as FileBank, Content, InfoText, Instrument, InstrumentZone, Name, Pcm, Preset,
//!     PresetZone, Sample, SampleGenerators, SampleMode, parse,
//! };
//!
//! let mut file = FileBank::new(InfoText::new("Squares")?);
//! let points: Vec<i16> = (0..200).map(|n| if n % 100 < 50 { 8000 } else { -8000 }).collect();
//! let square = file.push_sample(Sample {
//!     name: Name::new("square")?,
//!     content: Content::Pcm(Pcm::new(points)?.looped(50..150)?),
//!     sample_rate: 44_100.try_into()?,
//!     original_key: NoteNumber::new(69), // A4
//!     correction: 0,
//! })?;
//! // A zone says which sample plays and how. This one repeats its loop while the key is down.
//! let instrument = file.push_instrument(Instrument {
//!     name: Name::new("square")?,
//!     global: None,
//!     zones: vec![InstrumentZone {
//!         keys: None, // every key
//!         velocities: None,
//!         generators: Default::default(),
//!         sample_generators: SampleGenerators {
//!             mode: Some(SampleMode::Continuous),
//!             ..Default::default()
//!         },
//!         modulators: Vec::new(),
//!         sample: square,
//!     }],
//! })?;
//! let mut preset = Preset::new(Name::new("Square")?, 0, 0);
//! preset.zones.push(PresetZone {
//!     keys: None,
//!     velocities: None,
//!     generators: Default::default(),
//!     modulators: Vec::new(),
//!     instrument,
//! });
//! file.push_preset(preset)?;
//! let (bytes, _) = file.to_vec()?;
//!
//! // From here on, this is what a player does.
//! use tutti_soundfont::tutti_midi1::control_change::ControllerNumber;
//! use tutti_soundfont::tutti_midi_receiver::ChannelSettings;
//! use tutti_soundfont::tutti_units::{Cents, SampleRate, Semitones};
//! use tutti_soundfont::{Bank, Mix, Outputs, PresetBank, Strike, Voice, VoiceSettings, Window};
//!
//! // Load the bank, then find program 0 of bank 0.
//! let bank = Bank::new(&parse(&bytes)?)?;
//! let preset = bank.preset(PresetBank::new(0).unwrap(), U7::new(0).unwrap()).unwrap();
//!
//! // A preset may answer a key with several *regions*. Each is one sound to start.
//! let key = NoteNumber::new(69).unwrap();
//! let velocity = U7::new(100).unwrap(); // how hard the key is struck
//! let region = bank.regions(preset, key, velocity).next().unwrap();
//!
//! // The knobs of the MIDI channel, at their usual starting values.
//! let channel = ChannelSettings::DEFAULT
//!     .with_midi1(ControllerNumber::EFFECTS_1_DEPTH, U7::new(40).unwrap());
//!
//! // A voice plays one region.
//! let mut voice = Voice::new(VoiceSettings { sample_rate: SampleRate::HZ_48000 });
//! let strike = Strike { region, key, velocity, offset: Cents::new(0.0), glide: None };
//! voice.start(&bank, strike, &channel);
//!
//! // The dry sound, and what goes on to a reverb and a chorus, left and right each.
//! let mut planes = [[0.0f32; 480]; 6]; // 10 ms
//! let [dry_l, dry_r, reverb_l, reverb_r, chorus_l, chorus_r] = &mut planes;
//! let outputs = Outputs {
//!     dry: [dry_l, dry_r],
//!     reverb: [reverb_l, reverb_r],
//!     chorus: [chorus_l, chorus_r],
//! };
//! let window = Window::new(); // pages of samples, only used when playing from disk
//! voice.render(&bank, [&window; 2], &channel, Cents::new(0.0), Mix::default(), outputs);
//!
//! assert!(planes[0].iter().any(|&x| x != 0.0)); // dry left sounds
//! assert!(planes[2].iter().any(|&x| x != 0.0)); // some goes to the reverb
//! assert!(planes[4].iter().all(|&x| x == 0.0)); // none goes to the chorus
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! # Which type should you use?
//!
//! To load a file:
//!
//! - [`Bank::new`] does it in one call.
//! - [`BankLoader`] does it a step at a time, to show progress or give up midway. With `std` it can
//!   also leave the samples on disk.
//!
//! To choose what to play:
//!
//! - [`Bank::presets`] lists them, and [`Bank::preset`] finds one by bank and program number.
//! - [`Bank::regions`] says which [`Region`]s a key and velocity start.
//!
//! To play:
//!
//! - [`Voice`] sounds one region: start it, release it and [render](Voice::render) it.
//! - [`Mix`] adds your own gain, pan and effect sends to what the bank says.
//! - [`Layer::value`] tells you a setting of a note, if you write your own voice.
//!
//! Choosing how many voices sound at once, and which one to take when they run out, is yours.
//!
//! # Settings and modulators
//!
//! A *generator* is one setting of a sound, such as its filter cutoff. A *modulator* lets something
//! played, such as velocity or a knob, move one. The voice applies both, along with the default
//! modulators every SoundFont has (§8.4). See [`Layer::value`] for how the numbers add up.
//!
//! One default is left to you: the pitch wheel (§8.4.10). Pass [`Voice::render`] the note's pitch
//! as `tutti-midi-receiver` gives it, less the key struck. It has the wheel in it already, at its
//! sensitivity in cents, with the tunings and the note's own pitch, so the voice does not apply
//! that default. A modulator of the bank's own whose source is the wheel still reads it, through
//! [`ChannelInputs`].
//!
//! # Playing from disk
//!
//! With `std`, `BankLoader::streamed` keeps only the start of each sample in memory, enough for a
//! note to begin at once. A short loop stays whole. The rest is read a *page* (a piece of a sample)
//! at a time, into a [`Window`] for each sample a voice plays. `Bank::upcoming` shows how.
//!
//! Nothing here starts a thread, and nothing a voice calls allocates, locks or waits.
//!
//! How much of a sample stays in memory depends on the highest pitch a note can reach. The crate
//! works that out from the bank's tuning, envelopes, LFOs (slow wobbles) and modulators, and two
//! semitones of pitch wheel. If you bend further, say how far with
//! `BankLoader::with_pitch_bend_sensitivity`. If you bend or tune higher than the bank was loaded
//! for, pages arrive late, and [`Voice::missing`] counts the frames.
//!
//! # Compressed banks
//!
//! A version 3 (SF3) file may store samples as Ogg Vorbis streams. With the `sf3` feature they are
//! decoded when the [`Bank`] is made. Without it such a bank is refused with
//! [`BankError::CompressedSample`].
//!
//! Several streams chained in one sample's bytes (RFC 3533 §4) are decoded one after another. A
//! later one that is not mono, or has another rate than the first, makes the sample unusable
//! (`SampleFault`). A damaged stream is unusable too, even where `tutti-soundfont-file` counts a
//! length for it.
//!
//! # Saving a preset
//!
//! With the `serde` feature, save a preset as its [`PresetBank`] and program number. A [`PresetId`]
//! belongs to one loaded bank.
//!
//! # Readings of the specification
//!
//! Sections cited as § are those of the *SoundFont Technical Specification* 2.04. Where its text is
//! unclear or contradicts itself, the item concerned states the reading taken: [`Layer::layout`],
//! [`Layer::is_instant`], [`Layer::value`], [`Voice`] and [`Bank::new`].
//!
//! # Crate features
//!
//! - `std` (off by default): playing from disk.
//! - `sf3` (off by default): decoding compressed samples.
//! - `serde` (off by default): `Serialize` and `Deserialize` for [`PresetBank`], for
//!   [`StreamSettings`] and for the MIDI values of `tutti-midi1`.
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
pub use tutti_audio_paging::{
    Lead, LeadError, PagedSample, SampleId, StreamSettings, Window, WindowFilling,
};
pub use tutti_dsp_sample::{ReadRate, ReaderState, TouchedSpans};
pub use voice::{Glide, Mix, Outputs, Playhead, Strike, Voice, VoiceSettings};

/// The sample formats and float types this crate takes and returns, re-exported.
pub use tutti_buffers;

/// The pages and windows that playing from disk uses, re-exported.
pub use tutti_audio_paging;

/// The sample layouts and read positions of a voice, re-exported.
pub use tutti_dsp_sample;

/// The crate whose [`ChannelSettings`](tutti_midi_receiver::ChannelSettings) is a
/// [`ChannelInputs`], re-exported.
pub use tutti_midi_receiver;

/// The MIDI key numbers and values this crate takes, re-exported.
pub use tutti_midi1;

/// The crate that reads a SoundFont file into the value a [`Bank`] is made from, re-exported.
pub use tutti_soundfont_file;

/// The state of a MIDI channel's controllers that a voice reads, re-exported.
pub use tutti_ump;

/// The units this crate's settings and methods take and return, re-exported.
pub use tutti_units;

/// The Vorbis decoder whose errors this crate reports, re-exported.
#[cfg(feature = "sf3")]
pub use tutti_vorbis;

// The README's examples are compiled as tests.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct ReadmeDoctests;
