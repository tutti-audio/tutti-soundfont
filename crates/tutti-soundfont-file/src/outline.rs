//! [`Records`]: a bank read from a source that keeps its sample data.

use crate::error::ChunkId;
use crate::ignored::{Ignored, Log};
use crate::info::{self, Version};
use crate::io::ReadError;
use crate::records;
use crate::riff::{self, seek};
use crate::sample::{self, SampleHeader};
use crate::sample_data;
use crate::zone::{self, Instrument, InstrumentIndex, Preset, SampleIndex};
use alloc::vec::Vec;
use core::ops::Index;
use std::io::{Read, Seek};
use tutti_units::Samples;

/// Where a bank's sample data is in its file (§6).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct SampleDataAt {
    /// The number of sample data points.
    pub points: Samples,
    /// The byte of the file at which the points of `smpl` start, two bytes a point,
    /// little-endian.
    pub smpl: u64,
    /// The byte at which `sm24` starts, one byte a point, when §6.2 lets it count.
    pub sm24: Option<u64>,
}

/// The records of a bank whose sample data was left in the file: what [`parse`](crate::parse)
/// reads apart from the points themselves, for a player that reads those as it needs them.
///
/// The presets, instruments, sample headers and what was ignored are what
/// [`parse`](crate::parse) gives for the same file, with one difference: a compressed stream of
/// a version 3 bank is not looked at, so no
/// [`Ignored::StreamBounds`] or
/// [`Ignored::StreamLoop`] is listed.
#[derive(Debug, Clone)]
pub struct Records {
    version: Version,
    data: SampleDataAt,
    presets: Vec<Preset>,
    instruments: Vec<Instrument>,
    samples: Vec<SampleHeader>,
    ignored: Vec<Ignored>,
}

impl Records {
    /// Reads the bank in `source`: its chunk headers, its INFO list and its records. A `&mut`
    /// reader is a reader too.
    ///
    /// # Errors
    ///
    /// [`ReadError::Io`] for the source's error, and [`ReadError::Parse`] as
    /// [`parse`](crate::parse) gives it for the same file.
    #[cfg_attr(docsrs, doc(cfg(feature = "std")))]
    pub fn read<R: Read + Seek>(mut source: R) -> Result<Self, ReadError> {
        let source = &mut source;
        let [info_at, sdta_at, pdta_at] = seek::lists(source)?;
        let mut log = Log::default();
        let info_bytes = seek::bytes(source, info_at)?;
        let info = info::read(&info_bytes, &mut log)?;
        let version = info.info.version;
        let sdta = ChunkId(*b"sdta");
        let chunks = seek::chunks(source, sdta_at, sdta)?;
        let [smpl, sm24] = riff::ordered(&chunks, sample_data::CHUNKS, sdta)?;
        let size = |at: &Option<core::ops::Range<u64>>| at.as_ref().map(|at| at.end - at.start);
        let (points, counts) = sample_data::measure(size(&smpl), size(&sm24), version, &mut log)?;
        let data = SampleDataAt {
            points: Samples::new(points),
            smpl: smpl.map_or(0, |at| at.start),
            sm24: sm24.filter(|_| counts).map(|at| at.start),
        };
        let hydra = records::read(&seek::bytes(source, pdta_at)?)?;
        zone::check(&hydra)?;
        let samples = sample::read(&hydra.shdr, version, points, None, info.has_irom, &mut log)?;
        let instruments = zone::instruments(&hydra, samples.len(), &mut log)?;
        let presets = zone::presets(&hydra, instruments.len(), &mut log)?;
        Ok(Self {
            version,
            data,
            presets,
            instruments,
            samples,
            ignored: log.into_file_order(),
        })
    }

    /// The version of the format the file follows (§5.1).
    #[must_use]
    pub fn version(&self) -> Version {
        self.version
    }

    /// Where the sample data is in the file.
    #[must_use]
    pub fn sample_data(&self) -> SampleDataAt {
        self.data
    }

    /// The presets that have a zone, as [`Sf2::presets`](crate::Sf2::presets).
    #[must_use]
    pub fn presets(&self) -> &[Preset] {
        &self.presets
    }

    /// The instruments, as [`Sf2::instruments`](crate::Sf2::instruments).
    #[must_use]
    pub fn instruments(&self) -> &[Instrument] {
        &self.instruments
    }

    /// The sample headers, as [`Sf2::samples`](crate::Sf2::samples).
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

/// The instrument a [`PresetZone`](crate::PresetZone) names, as [`Sf2`](crate::Sf2) indexes.
///
/// # Panics
///
/// As a slice does, when the index is past the list.
impl Index<InstrumentIndex> for Records {
    type Output = Instrument;

    fn index(&self, index: InstrumentIndex) -> &Instrument {
        &self.instruments[index.get()]
    }
}

/// The sample header a zone names, as [`Sf2`](crate::Sf2) indexes.
///
/// # Panics
///
/// As a slice does, when the index is past the list.
impl Index<SampleIndex> for Records {
    type Output = SampleHeader;

    fn index(&self, index: SampleIndex) -> &SampleHeader {
        &self.samples[index.get()]
    }
}
