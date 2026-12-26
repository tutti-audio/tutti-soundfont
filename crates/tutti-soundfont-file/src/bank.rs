//! The bank.

use crate::error::ParseError;
use crate::ignored::{Ignored, Log};
use crate::info::{self, Info};
use crate::sample::{self, SampleHeader};
use crate::sample_data::{self, SampleData};
use crate::zone::{self, Instrument, InstrumentIndex, Preset, SampleIndex};
use crate::{records, riff};
use alloc::vec::Vec;
use core::ops::Index;

/// A bank as [`parse`] read it from a file.
///
/// Its presets, instruments and sample headers are copied out of the file. Its sample data and text
/// borrow from the file's bytes. To change a bank or write one, turn this into a
/// [`Bank`](crate::Bank) with [`Bank::from_sf2`](crate::Bank::from_sf2).
///
/// # Examples
///
/// Follow a preset down to the recording it plays. Each list is indexed by what the level above
/// names:
///
/// ```
/// use tutti_soundfont_file::parse;
///
/// # let bytes = tutti_soundfont_file_testing::Bank::default().bytes();
/// let bank = parse(&bytes)?;
/// let preset = &bank.presets()[0];
/// let instrument = &bank[preset.zones[0].instrument];
/// let header = &bank[instrument.zones[0].sample];
///
/// assert_eq!(preset.name.as_text().to_str()?, "preset");
/// assert_eq!(instrument.name.as_text().to_str()?, "instrument");
/// assert_eq!(header.sample_rate.get(), 44_100.0);
/// assert_eq!(bank.instruments().len(), 1);
/// assert!(bank.ignored().is_empty()); // nothing wrong with this file
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Debug, Clone)]
pub struct Sf2<'a> {
    info: Info<'a>,
    sample_data: SampleData<'a>,
    presets: Vec<Preset>,
    instruments: Vec<Instrument>,
    samples: Vec<SampleHeader>,
    ignored: Vec<Ignored>,
}

impl<'a> Sf2<'a> {
    /// Returns the text about the bank: its name, author and so on (§5).
    #[must_use]
    pub fn info(&self) -> &Info<'a> {
        &self.info
    }

    /// Returns the sample points of all samples, borrowed from the file (§6).
    #[must_use]
    pub fn sample_data(&self) -> SampleData<'a> {
        self.sample_data
    }

    /// Returns the presets that have a zone, in file order (§7.2).
    ///
    /// The record that ends the list in the file is left out.
    #[must_use]
    pub fn presets(&self) -> &[Preset] {
        &self.presets
    }

    /// Returns the instruments, in file order (§7.6).
    ///
    /// The record that ends the list in the file is left out.
    #[must_use]
    pub fn instruments(&self) -> &[Instrument] {
        &self.instruments
    }

    /// Returns the sample headers, in file order (§7.10).
    ///
    /// The record that ends the list in the file is left out.
    #[must_use]
    pub fn samples(&self) -> &[SampleHeader] {
        &self.samples
    }

    /// Returns what was skipped or replaced while reading, in file order.
    #[must_use]
    pub fn ignored(&self) -> &[Ignored] {
        &self.ignored
    }
}

/// The instrument a [`PresetZone`](crate::PresetZone) names.
///
/// # Panics
///
/// As a slice does, when the index is past the list: it was taken from another bank. An index
/// of another bank that is within the list returns this bank's instrument at that position.
impl Index<InstrumentIndex> for Sf2<'_> {
    type Output = Instrument;

    fn index(&self, index: InstrumentIndex) -> &Instrument {
        &self.instruments[index.get()]
    }
}

/// The sample header an [`InstrumentZone`](crate::InstrumentZone) or a
/// [`SampleChannel`](crate::SampleChannel) names.
///
/// # Panics
///
/// As a slice does, when the index is past the list: it was taken from another bank. An index
/// of another bank that is within the list returns this bank's header at that position.
impl Index<SampleIndex> for Sf2<'_> {
    type Output = SampleHeader;

    fn index(&self, index: SampleIndex) -> &SampleHeader {
        &self.samples[index.get()]
    }
}

/// Reads a bank from the bytes of a whole file.
///
/// Faults that can be skipped are skipped and listed by [`Sf2::ignored`].
///
/// # Errors
///
/// Returns a [`ParseError`] if the file's structure is broken (§3.3, §10.1, §10.2), or if it is not
/// a version 2 or 3 SoundFont.
///
/// # Examples
///
/// List the presets of a file:
///
/// ```
/// # let bytes = tutti_soundfont_file_testing::Bank::default().bytes();
/// let bank = tutti_soundfont_file::parse(&bytes)?;
/// for preset in bank.presets() {
///     println!("{} {}: {}", preset.bank, preset.number, preset.name.as_text());
/// }
/// assert_eq!(bank.presets().len(), 1);
/// # Ok::<(), tutti_soundfont_file::ParseError>(())
/// ```
///
/// A file that is not a SoundFont is refused:
///
/// ```
/// use tutti_soundfont_file::{ParseError, parse};
///
/// assert_eq!(parse(b"ID3\x04").unwrap_err(), ParseError::NotRiff);
/// // A RIFF file, but of another kind.
/// assert_eq!(parse(b"RIFF\x04\0\0\0WAVE").unwrap_err(), ParseError::NotSoundFont);
/// ```
pub fn parse(bytes: &[u8]) -> Result<Sf2<'_>, ParseError> {
    let [info, sdta, pdta] = riff::lists(bytes)?;
    let mut log = Log::default();
    let info = info::read(info, &mut log)?;
    let sample_data = sample_data::read(sdta, info.info.version, &mut log)?;
    let hydra = records::read(pdta)?;
    zone::check(&hydra)?;
    let version = info.info.version;
    let samples = sample::read(
        &hydra.shdr,
        version,
        sample_data.frames().get(),
        Some(sample_data),
        info.has_irom,
        &mut log,
    )?;
    let instruments = zone::instruments(&hydra, samples.len(), &mut log)?;
    let presets = zone::presets(&hydra, instruments.len(), &mut log)?;
    Ok(Sf2 {
        info: info.info,
        sample_data,
        presets,
        instruments,
        samples,
        ignored: log.into_file_order(),
    })
}
