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

/// A bank read from a file. Its records are owned; its sample data and INFO strings borrow from
/// the file's bytes.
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
    /// The INFO list (§5).
    #[must_use]
    pub fn info(&self) -> &Info<'a> {
        &self.info
    }

    /// The sample data (§6).
    #[must_use]
    pub fn sample_data(&self) -> SampleData<'a> {
        self.sample_data
    }

    /// The presets that have a zone, in file order, without the terminal header (§7.2).
    #[must_use]
    pub fn presets(&self) -> &[Preset] {
        &self.presets
    }

    /// The instruments, in file order, without the terminal one (§7.6).
    #[must_use]
    pub fn instruments(&self) -> &[Instrument] {
        &self.instruments
    }

    /// The sample headers, in file order, without the terminal one (§7.10).
    #[must_use]
    pub fn samples(&self) -> &[SampleHeader] {
        &self.samples
    }

    /// What was skipped or replaced, in file order.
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
/// of another bank that is within the list answers this bank's instrument at that position.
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
/// of another bank that is within the list answers this bank's header at that position.
impl Index<SampleIndex> for Sf2<'_> {
    type Output = SampleHeader;

    fn index(&self, index: SampleIndex) -> &SampleHeader {
        &self.samples[index.get()]
    }
}

/// Reads a bank from the bytes of a whole file.
///
/// # Errors
///
/// A [`ParseError`] for a file that is structurally unsound (§3.3, §10.1, §10.2) or that is not
/// a version 2 or 3 file.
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
