//! The bank.

use crate::layer::Layer;
use crate::modulator;
use crate::pool::{Pool, SamplePoints, Stored};
use crate::resolve::{self, Model};
#[cfg(feature = "sf3")]
use crate::sf3::{self, UnusableSample};
use crate::store::Store;
#[cfg(feature = "std")]
use crate::streamed::{Frames, Streamed};
use alloc::boxed::Box;
use alloc::vec::Vec;
use core::hash::{Hash, Hasher};
use core::ops::Range;
use core::sync::atomic::{AtomicUsize, Ordering};
#[cfg(feature = "std")]
use tutti_audio_paging::SampleId;
use tutti_midi1::U7;
use tutti_midi1::channel_voice::NoteNumber;
use tutti_soundfont_file::{ExclusiveClass, KeyRange, Name, Sf2, VelocityRange};
use tutti_units::Unit;

/// A preset's bank number: one a MIDI message can name, or 128 for percussion (§7.2).
///
/// With the `serde` feature it reads and writes as its number, and one past 128 is refused. Save it
/// with the program number, and [`Bank::preset`] finds the preset again.
///
/// # Examples
///
/// ```
/// use tutti_soundfont::PresetBank;
///
/// assert_eq!(PresetBank::new(128), Some(PresetBank::PERCUSSION));
/// assert_eq!(PresetBank::new(129), None);
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Unit)]
#[unit(range(min = 0, max = 128), Serde(feature = "serde"))]
pub struct PresetBank(u8);

impl PresetBank {
    /// The bank percussion presets are in.
    // The number is 128, which the range holds.
    pub const PERCUSSION: Self =
        Self::new(tutti_soundfont_file::Preset::PERCUSSION_BANK as u8).unwrap();
}

/// A preset of one [`Bank`].
///
/// It means nothing to another bank, so do not save it: see [`PresetBank`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PresetId(u32);

/// A region of one [`Bank`].
///
/// It turns into a `u32` with `u32::from`, and [`Bank::region_id`] turns that back, for a host that
/// keeps a note's region as a number.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RegionId(u32);

impl From<RegionId> for u32 {
    fn from(id: RegionId) -> Self {
        id.0
    }
}

/// Why a [`Bank`] cannot be made.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum BankError {
    /// A sample is compressed, as a version 3 bank may have it, and the `sf3` feature, which
    /// decodes it, is off. It is not returned with the feature on.
    #[error("sample {sample} is compressed, which is not decoded without the `sf3` feature")]
    CompressedSample {
        /// The sample's position in the model's samples.
        sample: usize,
    },
    /// A chain of linked modulators (§9.5.4) is longer than a voice follows,
    /// [`Bank::LONGEST_CHAIN`].
    #[error(
        "a chain of linked modulators is longer than {} of them",
        Bank::LONGEST_CHAIN
    )]
    LinkChain,
}

/// A preset's name and numbers, from [`Bank::presets`].
#[derive(Debug, Clone, Copy)]
#[non_exhaustive]
pub struct PresetInfo<'a> {
    /// The preset.
    pub id: PresetId,
    /// Its name.
    pub name: &'a Name,
    /// `wBank`, as the file states it.
    pub bank: u16,
    /// `wPreset`, as the file states it.
    pub number: u16,
}

#[derive(Debug, Clone)]
pub(crate) struct Preset {
    name: Name,
    bank: u16,
    number: u16,
    regions: Range<u32>,
}

/// One sound a preset starts for a note.
///
/// It is one instrument zone under one preset zone, or two for a stereo pair (§7.10). Its
/// [`layers`](Self::layers) are the samples that play.
#[derive(Debug, Clone)]
pub struct Region {
    pub(crate) keys: KeyRange,
    pub(crate) velocities: VelocityRange,
    pub(crate) class: Option<ExclusiveClass>,
    pub(crate) layers: Box<[Layer]>,
}

impl Region {
    /// Returns the keys it sounds for: the instrument zone's within the preset zone's (§9.4).
    #[must_use]
    pub fn keys(&self) -> KeyRange {
        self.keys
    }

    /// Returns the velocities it sounds for.
    #[must_use]
    pub fn velocities(&self) -> VelocityRange {
        self.velocities
    }

    /// Returns the class whose other notes a note of this region cuts off, such as hi-hats
    /// (§8.1.2).
    ///
    /// The class counts within one preset. Cutting them off is yours, with
    /// [`Voice::damp`](crate::Voice::damp).
    #[must_use]
    pub fn exclusive_class(&self) -> Option<ExclusiveClass> {
        self.class
    }

    /// Returns one layer, or two for a stereo pair: the left, then the right.
    #[must_use]
    pub fn layers(&self) -> &[Layer] {
        &self.layers
    }
}

/// A SoundFont loaded and ready to play.
///
/// Loading does all the work that depends only on the file. A bank owns its data, so you can drop
/// the file's bytes, and it can be shared between threads as it is.
///
/// Two banks are equal, and hash the same, by identity: a bank equals only itself, not another
/// bank made of the same file.
///
/// # Examples
///
/// Find a preset and the regions a key starts:
///
/// ```
/// use tutti_midi1::U7;
/// use tutti_midi1::channel_voice::NoteNumber;
/// use tutti_soundfont::{Bank, PresetBank};
///
/// # let bytes = tutti_soundfont_file_testing::Bank::default().bytes();
/// let bank = Bank::new(&tutti_soundfont_file::parse(&bytes)?)?;
/// for preset in bank.presets() {
///     println!("{}/{} {}", preset.bank, preset.number, preset.name.as_text());
/// }
///
/// let preset = bank.preset(PresetBank::new(0).unwrap(), U7::new(0).unwrap()).unwrap();
/// let key = NoteNumber::new(60).unwrap();
/// let region = bank.regions(preset, key, U7::new(100).unwrap()).next().unwrap();
/// assert!(bank.region(region).keys().contains(key));
/// assert_eq!(bank.region(region).layers().len(), 1); // a mono sound
///
/// // A region's id goes to a number and back.
/// assert_eq!(bank.region_id(u32::from(region)), Some(region));
/// assert_eq!(bank.region_id(99), None);
///
/// // No preset at program 5.
/// assert_eq!(bank.preset(PresetBank::new(0).unwrap(), U7::new(5).unwrap()), None);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Debug)]
pub struct Bank {
    pub(crate) data: Data,
    /// Which bank this is, of all that were made.
    instrument: u64,
    presets: Vec<Preset>,
    pub(crate) regions: Vec<Region>,
    #[cfg(feature = "sf3")]
    unusable: Vec<UnusableSample>,
}

impl PartialEq for Bank {
    fn eq(&self, other: &Self) -> bool {
        self.instrument == other.instrument
    }
}

impl Eq for Bank {}

impl Hash for Bank {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.instrument.hash(state);
    }
}

/// Where a bank's points are.
#[derive(Debug)]
pub(crate) enum Data {
    /// All in one allocation.
    Pool(Pool),
    /// The starts of the samples in memory and the rest in the file.
    #[cfg(feature = "std")]
    Streamed(Box<Streamed>),
}

/// What a voice reads a layer's sample from.
pub(crate) enum Source<'a> {
    /// All of it is in memory.
    Points(SamplePoints<'a>),
    /// Parts of it are, and the rest comes through a window.
    #[cfg(feature = "std")]
    Paged(SampleId, &'a Frames),
}

/// The presets and regions of a bank.
pub(crate) type Laid = (Vec<Preset>, Vec<Region>);

/// A number no other bank has.
fn number() -> u64 {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    NEXT.try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_add(1))
        .unwrap_or(usize::MAX) as u64
}

impl Bank {
    /// The most modulators a chain of links may have, its last included (§9.5.4).
    ///
    /// The specification sets no limit; a voice follows a chain in storage of a fixed size.
    pub const LONGEST_CHAIN: usize = modulator::LONGEST_CHAIN;

    /// Loads the bank that [`parse`](tutti_soundfont_file::parse) read.
    ///
    /// It does everything in one call. To load a step at a time, showing progress or giving up
    /// midway, use a [`BankLoader`](crate::BankLoader).
    ///
    /// # What gets a region
    ///
    /// A zone whose sample cannot play makes none: a sample of an unknown type or in ROM, or one
    /// whose offsets leave no point.
    ///
    /// The two sides of a linked pair (§7.10) under one preset zone make one region when each links
    /// to the other and their zones cover the same keys and velocities. A side with no such partner
    /// is a region of its own. A sample of the `linked` type, which the specification does not
    /// fully define, is read as mono.
    ///
    /// # Modulators
    ///
    /// Modulators are merged as §9.5.1 says. Two are identical when they have the same source,
    /// destination, amount source and transform. At the instrument level, a local one replaces an
    /// identical global or default one.
    ///
    /// A preset modulator adds its amount to an identical instrument one only when both are also
    /// fed by the same linked modulators, since otherwise one amount would not be the sum of the
    /// two. Else it is added beside it.
    ///
    /// # Compressed samples
    ///
    /// With the `sf3` feature, each compressed sample is decoded here, once, and two headers that
    /// name the same bytes share the points. Each value becomes a 16-bit or 24-bit point, as the
    /// bank's other samples are, by [`tutti_buffers::Sample::convert_to`]: scaled by full scale,
    /// rounded half to even and clipped, with no dither. The loop points count from the first
    /// decoded point.
    ///
    /// A sample that cannot be decoded, or has more than one channel, is listed by
    /// `Bank::unusable_samples`. Every preset that uses it through an instrument has no region, as
    /// the description of the format encourages. The rest of the bank loads as usual.
    ///
    /// # Errors
    ///
    /// Without the `sf3` feature, returns [`BankError::CompressedSample`] for the first compressed
    /// sample of the file, whether or not a zone plays it. Returns [`BankError::LinkChain`] for a
    /// chain of links longer than [`LONGEST_CHAIN`](Self::LONGEST_CHAIN).
    ///
    /// # Examples
    ///
    /// See [`Bank`] for an example.
    pub fn new(sf2: &Sf2<'_>) -> Result<Self, BankError> {
        let mut store = Store::new(sf2)?;
        for (sample, header) in sf2.samples().iter().enumerate() {
            #[cfg(feature = "sf3")]
            store.add(sample, header, sf3::stream(sf2, header));
            #[cfg(not(feature = "sf3"))]
            store.add(sample, header);
        }
        Self::assemble(sf2, store)
    }

    /// The bank of `sf2`, once `store` holds each of its samples: lays the presets over their
    /// instruments.
    pub(crate) fn assemble(
        sf2: &Sf2<'_>,
        #[cfg_attr(not(feature = "sf3"), allow(unused_mut))] mut store: Store,
    ) -> Result<Self, BankError> {
        #[cfg(feature = "sf3")]
        store.pool.shrink();
        let model = Model {
            instruments: sf2.instruments(),
            samples: sf2.samples(),
        };
        let laid = Self::lay(model, sf2.presets(), &store.stored)?;
        Ok(Self::from_laid(
            Data::Pool(store.pool),
            laid,
            #[cfg(feature = "sf3")]
            store.unusable,
        ))
    }

    /// Lays `presets` over their instruments, on samples that are where `stored` says.
    pub(crate) fn lay(
        model: Model<'_>,
        presets: &[tutti_soundfont_file::Preset],
        stored: &[Option<Stored>],
    ) -> Result<Laid, BankError> {
        let mut regions = Vec::new();
        let defaults = modulator::defaults();
        let presets = presets
            .iter()
            .map(|preset| {
                // The parser's 16-bit zone indices bound the regions below 2^32.
                let first = regions.len() as u32;
                resolve::preset(model, stored, &defaults, preset, &mut regions)?;
                Ok(Preset {
                    name: preset.name,
                    bank: preset.bank,
                    number: preset.number,
                    regions: first..regions.len() as u32,
                })
            })
            .collect::<Result<_, BankError>>()?;
        Ok((presets, regions))
    }

    /// The bank of what was laid, over `data`.
    pub(crate) fn from_laid(
        data: Data,
        (presets, regions): Laid,
        #[cfg(feature = "sf3")] unusable: Vec<UnusableSample>,
    ) -> Self {
        Self {
            data,
            instrument: number(),
            presets,
            regions,
            #[cfg(feature = "sf3")]
            unusable,
        }
    }

    /// Returns a number that tells this bank apart from every other bank made in the program.
    ///
    /// It is the `instrument` of the `SampleId`s of its samples, and has nothing
    /// to do with the instruments of the file.
    #[must_use]
    pub fn instrument(&self) -> u64 {
        self.instrument
    }

    /// What `layer`'s sample is read from.
    #[inline]
    pub(crate) fn source(&self, layer: &Layer) -> Source<'_> {
        match &self.data {
            Data::Pool(pool) => Source::Points(pool.get(layer.view.clone())),
            #[cfg(feature = "std")]
            Data::Streamed(streamed) => {
                let sample = SampleId {
                    instrument: self.instrument,
                    // A sample index is 16 bits.
                    sample: layer.sample.get() as u32,
                };
                streamed.source(sample)
            }
        }
    }

    /// Returns the compressed samples that could not be decoded, in file order.
    ///
    /// A preset that uses one has no region. A sample of an unknown type or in ROM plays nothing
    /// anyway, is not decoded, and so is not listed.
    #[cfg(feature = "sf3")]
    #[cfg_attr(docsrs, doc(cfg(feature = "sf3")))]
    #[must_use]
    pub fn unusable_samples(&self) -> &[UnusableSample] {
        &self.unusable
    }

    /// Returns the presets, in file order.
    ///
    /// See [`Bank`] for an example.
    pub fn presets(&self) -> impl ExactSizeIterator<Item = PresetInfo<'_>> {
        self.presets
            .iter()
            .enumerate()
            .map(|(id, preset)| PresetInfo {
                id: PresetId(id as u32),
                name: &preset.name,
                bank: preset.bank,
                number: preset.number,
            })
    }

    /// Returns the preset numbered `program` in `bank`, or `None`.
    ///
    /// Of two with one number, the first is the active one (§7.2). A preset whose bank or number no
    /// MIDI message can name is never returned. See [`Bank`] for an example.
    #[must_use]
    pub fn preset(&self, bank: PresetBank, program: U7) -> Option<PresetId> {
        self.presets()
            .find(|preset| {
                preset.bank == u16::from(bank.get()) && preset.number == u16::from(program.get())
            })
            .map(|preset| preset.id)
    }

    /// Returns the regions of `preset` that sound for `key` at `velocity`, in file order.
    ///
    /// See [`Bank`] for an example.
    ///
    /// # Panics
    ///
    /// Panics if `preset` is past the list, which means it came from another bank.
    pub fn regions(
        &self,
        preset: PresetId,
        key: NoteNumber,
        velocity: U7,
    ) -> impl Iterator<Item = RegionId> + '_ {
        self.presets[preset.0 as usize]
            .regions
            .clone()
            .filter(move |&id| {
                let region = &self.regions[id as usize];
                region.keys.contains(key) && region.velocities.contains(velocity)
            })
            .map(RegionId)
    }

    /// Returns the region `id` names. See [`Bank`] for an example.
    ///
    /// # Panics
    ///
    /// Panics if `id` is past the list, which means it came from another bank.
    #[must_use]
    pub fn region(&self, id: RegionId) -> &Region {
        &self.regions[id.0 as usize]
    }

    /// Returns the region whose id is the number `id`, if the bank has one.
    ///
    /// See [`Bank`] for an example.
    #[must_use]
    pub fn region_id(&self, id: u32) -> Option<RegionId> {
        (usize::try_from(id).is_ok_and(|id| id < self.regions.len())).then_some(RegionId(id))
    }

    /// Returns the points `layer` plays, or `None` when a streamed bank has only parts of them in
    /// memory.
    ///
    /// The layer's [`layout`](Layer::layout) counts over exactly these points.
    ///
    /// # Examples
    ///
    /// See [`Layer`] for an example.
    #[must_use]
    pub fn points(&self, layer: &Layer) -> Option<SamplePoints<'_>> {
        match self.source(layer) {
            Source::Points(points) => Some(points),
            #[cfg(feature = "std")]
            Source::Paged(..) => None,
        }
    }
}
