//! [`Bank`], a bank that owns its samples and records.

use crate::bank_info::BankInfo;
use crate::content::{Content, Sample};
use crate::generator::{SampleGenerators, SampleMode, ValueGenerators};
use crate::ignored::{Ignored, Level};
use crate::modulator::{self, Modulator};
use crate::sample::SampleChannel;
use crate::text::InfoText;
use crate::zone::{Instrument, InstrumentIndex, InstrumentZone, Preset, SampleIndex};
use alloc::collections::BTreeMap;
use alloc::vec;
use alloc::vec::Vec;

/// The most samples or instruments a bank has: the file names one with 16 bits, and counts the
/// terminal record too.
const MOST: usize = u16::MAX as usize;

/// The index of a preset in a [`Bank`]. Only a bank makes one, so it names a preset of the
/// bank it came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PresetIndex(usize);

impl PresetIndex {
    /// The preset's position in the bank.
    #[must_use]
    pub fn get(self) -> usize {
        self.0
    }
}

impl From<PresetIndex> for usize {
    fn from(index: PresetIndex) -> Self {
        index.get()
    }
}

/// Why a [`Bank`] refuses a change. Nothing is changed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum BankError {
    /// A preset or an instrument with no zone besides a global one (§7.2, §7.6).
    #[error("there is no zone")]
    NoZone,
    /// A global zone that states nothing (§7.3, §7.7).
    #[error("the global zone states nothing")]
    EmptyGlobalZone,
    /// `sampleModes` in a global zone (§8.1.2).
    #[error("a global zone states sampleModes")]
    GlobalSampleMode,
    /// Modulators a reader would not take as written (§7.4, §7.8).
    #[error("in zone {zone:?}: {fault}")]
    Modulator {
        /// The zone among the others, or `None` for the global one.
        zone: Option<usize>,
        /// What a reader would ignore, its `record` the position in the zone's list.
        fault: Ignored,
    },
    /// No sample has this index: it was removed, or is another bank's.
    #[error("there is no sample {index}")]
    NoSuchSample {
        /// The position.
        index: usize,
    },
    /// No instrument has this index.
    #[error("there is no instrument {index}")]
    NoSuchInstrument {
        /// The position.
        index: usize,
    },
    /// No preset has this index.
    #[error("there is no preset {index}")]
    NoSuchPreset {
        /// The position.
        index: usize,
    },
    /// A zone loops its sample at the header's loop, and the points around the two ends of that
    /// loop differ (§6.3): set the loop with [`Pcm::looped`](crate::Pcm::looped).
    #[error("zone {zone} of instrument {instrument:?} loops a sample whose loop is not matched")]
    UnmatchedLoop {
        /// The instrument, or `None` for the one being added or put in place.
        instrument: Option<InstrumentIndex>,
        /// The zone among those that are not global.
        zone: usize,
    },
    /// A ROM sample, and the INFO list names no ROM (§5.4, §5.5).
    #[error("a ROM sample needs irom and iver")]
    NoRom,
    /// A ring of fewer than two samples.
    #[error("linked samples come at least two together")]
    ShortRing,
    /// The bank holds as many samples or instruments as a file can name.
    #[error("the bank is full")]
    Full,
    /// A zone names the sample, or one linked with it.
    #[error("instrument {} uses the sample", instrument.get())]
    SampleInUse {
        /// One instrument that does.
        instrument: InstrumentIndex,
    },
    /// A zone names the instrument.
    #[error("preset {} uses the instrument", preset.get())]
    InstrumentInUse {
        /// One preset that does.
        preset: PresetIndex,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Slot {
    pub(crate) sample: Sample,
    pub(crate) channel: SampleChannel,
}

/// The sample a sample's link names.
pub(crate) fn linked_to(channel: SampleChannel) -> Option<SampleIndex> {
    match channel {
        SampleChannel::Mono => None,
        SampleChannel::Left(other) | SampleChannel::Right(other) | SampleChannel::Linked(other) => {
            Some(other)
        }
    }
}

/// A SoundFont bank that owns everything, to make, change and write.
///
/// Every method that adds or puts in place checks what it is given, and no constructor makes a
/// sample under the minimum lengths of §7.10. A bank made from one that was read keeps the
/// samples and loops that break them, and a written file never states one:
/// [`to_vec`](Self::to_vec) refuses or rewrites it. What only the whole bank shows is left to the writing, and refused
/// there by name (see [`EncodeError`](crate::EncodeError)): it needs a preset and an
/// instrument; a stereo pair needs both its sides in each instrument that has one, and no note
/// that sounds it twice (§7.10); presets, instruments and samples each need names of their own,
/// and presets a bank and number of their own (§7.2, §7.6, §7.10); a sample needs 48 points,
/// and a loop that a zone plays the minimum lengths around it; and the records must fit the
/// file's 16-bit counts.
///
/// A removed sample, instrument or preset leaves its place empty, so every other index keeps
/// its meaning; a written file numbers what is left.
///
/// ```
/// use tutti_soundfont_file::{
///     Bank, Content, InfoText, Instrument, InstrumentZone, Name, Pcm, Preset, PresetZone, Sample,
/// };
///
/// let mut bank = Bank::new(InfoText::new("Saws")?);
/// let points: Vec<i16> = (0..64).collect();
/// let sample = bank.push_sample(Sample {
///     name: Name::new("saw")?,
///     content: Content::Pcm(Pcm::new(points)?),
///     rate: 44_100.try_into()?,
///     original_key: None,
///     correction: 0,
/// })?;
/// let instrument = bank.push_instrument(Instrument {
///     name: Name::new("saw")?,
///     global: None,
///     zones: vec![InstrumentZone {
///         keys: None,
///         velocities: None,
///         generators: Default::default(),
///         sample_generators: Default::default(),
///         modulators: Vec::new(),
///         sample,
///     }],
/// })?;
/// let mut preset = Preset::new(Name::new("saw")?, 0, 0);
/// preset.zones.push(PresetZone {
///     keys: None,
///     velocities: None,
///     generators: Default::default(),
///     modulators: Vec::new(),
///     instrument,
/// });
/// bank.push_preset(preset)?;
///
/// let (file, _) = bank.to_vec()?;
/// assert_eq!(tutti_soundfont_file::parse(&file)?.presets().len(), 1);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Debug, Clone, PartialEq)]
pub struct Bank {
    pub(crate) info: BankInfo,
    pub(crate) presets: Vec<Option<Preset>>,
    pub(crate) instruments: Vec<Option<Instrument>>,
    pub(crate) samples: Vec<Option<Slot>>,
}

/// The items still there, with their positions.
fn present<T>(items: &[Option<T>]) -> impl Iterator<Item = (usize, &T)> {
    let numbered = items.iter().enumerate();
    numbered.filter_map(|(at, item)| Some((at, item.as_ref()?)))
}

/// A sample's place as an index. A bank has at most [`MOST`] places.
pub(crate) fn sample_index(at: usize) -> SampleIndex {
    SampleIndex::new(u16::try_from(at).unwrap_or(u16::MAX))
}

/// An instrument's place as an index.
pub(crate) fn instrument_index(at: usize) -> InstrumentIndex {
    InstrumentIndex::new(u16::try_from(at).unwrap_or(u16::MAX))
}

fn global_states_nothing(
    keys: bool,
    generators: &ValueGenerators,
    modulators: &[Modulator],
) -> bool {
    !keys && *generators == ValueGenerators::default() && modulators.is_empty()
}

fn check_modulators(
    level: Level,
    zone: Option<usize>,
    modulators: &[Modulator],
) -> Result<(), BankError> {
    modulator::check(level, modulators).map_err(|fault| BankError::Modulator { zone, fault })
}

/// The loop a zone plays, when it loops at all, and whether its address offsets move it off the
/// header's (§8.1.2). A local zone's offset stands in place of its global zone's (§9.4).
pub(crate) fn played_loop(
    global: Option<&SampleGenerators>,
    zone: &SampleGenerators,
    (start, end): (i64, i64),
) -> Option<((i64, i64), bool)> {
    if !matches!(
        zone.mode,
        Some(SampleMode::Continuous | SampleMode::UntilRelease)
    ) {
        return None;
    }
    let offset = |field: fn(&SampleGenerators) -> Option<i16>| {
        i64::from(field(zone).or_else(|| global.and_then(field)).unwrap_or(0))
    };
    let start_by = offset(|g| g.loop_start) + 32_768 * offset(|g| g.loop_start_coarse);
    let end_by = offset(|g| g.loop_end) + 32_768 * offset(|g| g.loop_end_coarse);
    let moved = start_by != 0 || end_by != 0;
    Some(((start + start_by, end + end_by), moved))
}

/// A loop an instrument zone plays.
pub(crate) struct Played<'a> {
    pub(crate) instrument: InstrumentIndex,
    /// The zone among those that are not global.
    pub(crate) zone: usize,
    pub(crate) entry: &'a InstrumentZone,
    /// The loop, the zone's offsets applied, counted from the sample's first point.
    pub(crate) range: (i64, i64),
}

impl Bank {
    /// The loop of every zone that loops, in order. Only an instrument zone states
    /// `sampleModes` and the loop offsets: a preset zone may not (§8.1.2), and a global zone's
    /// `sampleModes` is refused, so a zone's own mode is the one it has.
    pub(crate) fn played(&self) -> impl Iterator<Item = Played<'_>> {
        self.instruments().flat_map(move |(at, instrument)| {
            let global = instrument.global.as_ref().map(|g| &g.sample_generators);
            instrument
                .zones
                .iter()
                .enumerate()
                .filter_map(move |(zone, entry)| {
                    let (_, start, end) = self.sample(entry.sample)?.length_and_loop();
                    let (range, _) = played_loop(global, &entry.sample_generators, (start, end))?;
                    Some(Played {
                        instrument: at,
                        zone,
                        entry,
                        range,
                    })
                })
        })
    }

    /// An empty bank named `name`.
    #[must_use]
    pub fn new(name: InfoText<255>) -> Self {
        Self {
            info: BankInfo::new(name),
            presets: Vec::new(),
            instruments: Vec::new(),
            samples: Vec::new(),
        }
    }

    /// The INFO list.
    #[must_use]
    pub fn info(&self) -> &BankInfo {
        &self.info
    }

    /// Puts `info` in place of the INFO list.
    ///
    /// # Errors
    ///
    /// [`BankError::NoRom`] if `info` names no ROM and the bank has a ROM sample.
    pub fn set_info(&mut self, info: BankInfo) -> Result<(), BankError> {
        let rom = |slot: &Slot| matches!(slot.sample.content, Content::Rom(_));
        if info.rom.is_none() && present(&self.samples).any(|(_, slot)| rom(slot)) {
            return Err(BankError::NoRom);
        }
        self.info = info;
        Ok(())
    }

    /// The presets and their indices, in the order they are written in.
    pub fn presets(&self) -> impl Iterator<Item = (PresetIndex, &Preset)> {
        present(&self.presets).map(|(at, preset)| (PresetIndex(at), preset))
    }

    /// The instruments and their indices.
    pub fn instruments(&self) -> impl Iterator<Item = (InstrumentIndex, &Instrument)> {
        present(&self.instruments).map(|(at, instrument)| (instrument_index(at), instrument))
    }

    /// The samples and their indices.
    pub fn samples(&self) -> impl Iterator<Item = (SampleIndex, &Sample)> {
        present(&self.samples).map(|(at, slot)| (sample_index(at), &slot.sample))
    }

    /// How many sample points the bank keeps in memory: the points of its PCM samples, those
    /// that samples share counted once. A bank made by [`from_sf2`](Self::from_sf2) keeps no
    /// more than the file's sample data, however many headers name it.
    ///
    /// Compressed samples are not counted here: see
    /// [`stored_stream_bytes`](Self::stored_stream_bytes).
    #[must_use]
    pub fn stored_points(&self) -> usize {
        let blocks: BTreeMap<_, _> = present(&self.samples)
            .filter_map(|(_, slot)| match &slot.sample.content {
                Content::Pcm(pcm) => Some((pcm.block().address(), pcm.block().len())),
                Content::Stream(_) | Content::Rom(_) => None,
            })
            .collect();
        blocks.values().sum()
    }

    /// How many bytes of compressed streams the bank keeps in memory, those that samples share
    /// counted once, as [`stored_points`](Self::stored_points) counts points.
    #[must_use]
    pub fn stored_stream_bytes(&self) -> usize {
        let blocks: BTreeMap<_, _> = present(&self.samples)
            .filter_map(|(_, slot)| match &slot.sample.content {
                Content::Stream(stream) => {
                    let block = stream.block();
                    Some((block.as_ptr() as usize, block.len()))
                }
                Content::Pcm(_) | Content::Rom(_) => None,
            })
            .collect();
        blocks.values().sum()
    }

    /// The preset at `index`.
    #[must_use]
    pub fn preset(&self, index: PresetIndex) -> Option<&Preset> {
        self.presets.get(index.0)?.as_ref()
    }

    /// The instrument at `index`.
    #[must_use]
    pub fn instrument(&self, index: InstrumentIndex) -> Option<&Instrument> {
        self.instruments.get(index.get())?.as_ref()
    }

    /// The sample at `index`.
    #[must_use]
    pub fn sample(&self, index: SampleIndex) -> Option<&Sample> {
        Some(&self.slot(index)?.sample)
    }

    /// The channel of the sample at `index`, and the sample its link names.
    #[must_use]
    pub fn channel(&self, index: SampleIndex) -> Option<SampleChannel> {
        Some(self.slot(index)?.channel)
    }

    fn slot(&self, index: SampleIndex) -> Option<&Slot> {
        self.samples.get(index.get())?.as_ref()
    }

    fn check_sample(&self, sample: &Sample) -> Result<(), BankError> {
        if matches!(sample.content, Content::Rom(_)) && self.info.rom.is_none() {
            return Err(BankError::NoRom);
        }
        Ok(())
    }

    /// Adds the samples, the channel of each answered from its position and the first one's
    /// place.
    fn push_linked(
        &mut self,
        samples: Vec<Sample>,
        channel: impl Fn(usize, usize) -> SampleChannel,
    ) -> Result<usize, BankError> {
        let first = self.samples.len();
        if first + samples.len() > MOST {
            return Err(BankError::Full);
        }
        samples.iter().try_for_each(|s| self.check_sample(s))?;
        for (at, sample) in samples.into_iter().enumerate() {
            self.samples.push(Some(Slot {
                sample,
                channel: channel(at, first),
            }));
        }
        Ok(first)
    }

    /// Adds a mono sample.
    ///
    /// # Errors
    ///
    /// [`BankError::NoRom`] for a ROM sample before [`set_info`](Self::set_info) names a ROM,
    /// [`BankError::Full`].
    pub fn push_sample(&mut self, sample: Sample) -> Result<SampleIndex, BankError> {
        let at = self.push_linked(Vec::from([sample]), |_, _| SampleChannel::Mono)?;
        Ok(sample_index(at))
    }

    /// Adds the two sides of a stereo sample, each linked to the other (§7.10). Every
    /// instrument that uses one side is to use the other: see [`Bank`].
    ///
    /// # Errors
    ///
    /// As [`push_sample`](Self::push_sample).
    pub fn push_pair(
        &mut self,
        left: Sample,
        right: Sample,
    ) -> Result<[SampleIndex; 2], BankError> {
        let pair = Vec::from([left, right]);
        let first = self.push_linked(pair, |at, first| match at {
            0 => SampleChannel::Left(sample_index(first + 1)),
            _ => SampleChannel::Right(sample_index(first)),
        })?;
        Ok([sample_index(first), sample_index(first + 1)])
    }

    /// Adds samples of the linked type, each linked to the next and the last to the first: the
    /// ring §7.10 expects the type to mean once it is defined.
    ///
    /// # Errors
    ///
    /// [`BankError::ShortRing`] for fewer than two, and as [`push_sample`](Self::push_sample).
    pub fn push_ring(&mut self, samples: Vec<Sample>) -> Result<Vec<SampleIndex>, BankError> {
        let count = samples.len();
        if count < 2 {
            return Err(BankError::ShortRing);
        }
        let first = self.push_linked(samples, |at, first| {
            SampleChannel::Linked(sample_index(first + (at + 1) % count))
        })?;
        Ok((first..first + count).map(sample_index).collect())
    }

    /// Whether the bank takes `instrument`, `of` being its place when it has one.
    pub(crate) fn check_instrument(
        &self,
        instrument: &Instrument,
        of: Option<InstrumentIndex>,
    ) -> Result<(), BankError> {
        if instrument.zones.is_empty() {
            return Err(BankError::NoZone);
        }
        let global = instrument.global.as_ref();
        if let Some(global) = global {
            let ranges = global.keys.is_some() || global.velocities.is_some();
            let samples = global.sample_generators == SampleGenerators::default();
            if samples && global_states_nothing(ranges, &global.generators, &global.modulators) {
                return Err(BankError::EmptyGlobalZone);
            }
            if global.sample_generators.mode.is_some() {
                return Err(BankError::GlobalSampleMode);
            }
            check_modulators(Level::Instrument, None, &global.modulators)?;
        }
        let global = global.map(|g| &g.sample_generators);
        for (at, zone) in instrument.zones.iter().enumerate() {
            check_modulators(Level::Instrument, Some(at), &zone.modulators)?;
            let sample = self.sample(zone.sample).ok_or(BankError::NoSuchSample {
                index: zone.sample.get(),
            })?;
            let (_, start, end) = sample.length_and_loop();
            // A loop under the minimum lengths is refused when the bank is written, and has no
            // points around it to match.
            if let Content::Pcm(pcm) = &sample.content
                && let Some((_, false)) = played_loop(global, &zone.sample_generators, (start, end))
                && sample.fault().is_none()
                && !pcm.is_matched()
            {
                return Err(BankError::UnmatchedLoop {
                    instrument: of,
                    zone: at,
                });
            }
        }
        Ok(())
    }

    fn check_preset(&self, preset: &Preset) -> Result<(), BankError> {
        if preset.zones.is_empty() {
            return Err(BankError::NoZone);
        }
        if let Some(global) = &preset.global {
            let ranges = global.keys.is_some() || global.velocities.is_some();
            if global_states_nothing(ranges, &global.generators, &global.modulators) {
                return Err(BankError::EmptyGlobalZone);
            }
            check_modulators(Level::Preset, None, &global.modulators)?;
        }
        for (at, zone) in preset.zones.iter().enumerate() {
            check_modulators(Level::Preset, Some(at), &zone.modulators)?;
            if self.instrument(zone.instrument).is_none() {
                return Err(BankError::NoSuchInstrument {
                    index: zone.instrument.get(),
                });
            }
        }
        Ok(())
    }

    /// Adds an instrument.
    ///
    /// # Errors
    ///
    /// A [`BankError`] for an instrument with no zone, a zone that names no sample of this bank,
    /// loops one whose matched points are not, states `sampleModes` globally or has modulators a
    /// reader would ignore.
    pub fn push_instrument(
        &mut self,
        instrument: Instrument,
    ) -> Result<InstrumentIndex, BankError> {
        if self.instruments.len() >= MOST {
            return Err(BankError::Full);
        }
        self.check_instrument(&instrument, None)?;
        self.instruments.push(Some(instrument));
        Ok(instrument_index(self.instruments.len() - 1))
    }

    /// Adds a preset. Its number, bank and name may be another preset's, as in a bank that was
    /// read, but such a bank is not written until they differ (§7.2).
    ///
    /// # Errors
    ///
    /// A [`BankError`] for a preset with no zone, a zone that names no instrument of this bank
    /// or has modulators a reader would ignore.
    pub fn push_preset(&mut self, preset: Preset) -> Result<PresetIndex, BankError> {
        self.check_preset(&preset)?;
        self.presets.push(Some(preset));
        Ok(PresetIndex(self.presets.len() - 1))
    }

    /// Puts `sample` in place of the one at `index`, which keeps its channel and link.
    ///
    /// # Errors
    ///
    /// [`BankError::NoSuchSample`], [`BankError::NoRom`], or what a zone that uses the sample
    /// would be refused for with the new one.
    pub fn set_sample(&mut self, index: SampleIndex, sample: Sample) -> Result<(), BankError> {
        self.check_sample(&sample)?;
        let missing = BankError::NoSuchSample { index: index.get() };
        let slot = self.samples.get_mut(index.get()).and_then(Option::as_mut);
        let slot = slot.ok_or(missing)?;
        let old = core::mem::replace(&mut slot.sample, sample);
        let used = self
            .instruments()
            .filter(|(_, i)| i.zones.iter().any(|z| z.sample == index))
            .try_for_each(|(at, i)| self.check_instrument(i, Some(at)));
        if used.is_err()
            && let Some(slot) = self.samples.get_mut(index.get()).and_then(Option::as_mut)
        {
            slot.sample = old;
        }
        used
    }

    /// Puts `instrument` in place of the one at `index`.
    ///
    /// # Errors
    ///
    /// [`BankError::NoSuchInstrument`], and as [`push_instrument`](Self::push_instrument).
    pub fn set_instrument(
        &mut self,
        index: InstrumentIndex,
        instrument: Instrument,
    ) -> Result<(), BankError> {
        self.check_instrument(&instrument, Some(index))?;
        let slot = self
            .instruments
            .get_mut(index.get())
            .and_then(Option::as_mut);
        *slot.ok_or(BankError::NoSuchInstrument { index: index.get() })? = instrument;
        Ok(())
    }

    /// Puts `preset` in place of the one at `index`.
    ///
    /// # Errors
    ///
    /// [`BankError::NoSuchPreset`], and as [`push_preset`](Self::push_preset).
    pub fn set_preset(&mut self, index: PresetIndex, preset: Preset) -> Result<(), BankError> {
        self.check_preset(&preset)?;
        let slot = self.presets.get_mut(index.0).and_then(Option::as_mut);
        *slot.ok_or(BankError::NoSuchPreset { index: index.0 })? = preset;
        Ok(())
    }

    /// The samples that links join to the one at `index`, itself included, in order.
    fn joined(&self, index: SampleIndex) -> Result<Vec<SampleIndex>, BankError> {
        if self.slot(index).is_none() {
            return Err(BankError::NoSuchSample { index: index.get() });
        }
        // The links, followed both ways.
        let mut beside = vec![Vec::new(); self.samples.len()];
        for (at, slot) in present(&self.samples) {
            if let Some(to) = linked_to(slot.channel) {
                beside[at].push(to.get());
                beside[to.get()].push(at);
            }
        }
        let mut reached = vec![false; self.samples.len()];
        reached[index.get()] = true;
        let mut pending = Vec::from([index.get()]);
        while let Some(at) = pending.pop() {
            for &to in &beside[at] {
                if !core::mem::replace(&mut reached[to], true) {
                    pending.push(to);
                }
            }
        }
        let joined = reached.into_iter().enumerate();
        Ok(joined
            .filter(|&(_, reached)| reached)
            .map(|(at, _)| sample_index(at))
            .collect())
    }

    /// Makes the sample at `index`, and every sample linked with it, mono.
    ///
    /// # Errors
    ///
    /// [`BankError::NoSuchSample`].
    pub fn unlink(&mut self, index: SampleIndex) -> Result<(), BankError> {
        for at in self.joined(index)? {
            if let Some(slot) = self.samples.get_mut(at.get()).and_then(Option::as_mut) {
                slot.channel = SampleChannel::Mono;
            }
        }
        Ok(())
    }

    /// Takes out the sample at `index` with every sample linked with it, and answers them in
    /// order: a link is never left without its other end.
    ///
    /// # Errors
    ///
    /// [`BankError::NoSuchSample`], or [`BankError::SampleInUse`] if a zone names one of them.
    pub fn remove_sample(&mut self, index: SampleIndex) -> Result<Vec<Sample>, BankError> {
        let joined = self.joined(index)?;
        let user = self.instruments().find(|(_, i)| {
            i.zones
                .iter()
                .any(|z| joined.binary_search(&z.sample).is_ok())
        });
        if let Some((instrument, _)) = user {
            return Err(BankError::SampleInUse { instrument });
        }
        let taken = joined
            .into_iter()
            .filter_map(|at| self.samples.get_mut(at.get())?.take());
        Ok(taken.map(|slot| slot.sample).collect())
    }

    /// Takes out the instrument at `index`.
    ///
    /// # Errors
    ///
    /// [`BankError::NoSuchInstrument`], or [`BankError::InstrumentInUse`] if a preset zone
    /// names it.
    pub fn remove_instrument(&mut self, index: InstrumentIndex) -> Result<Instrument, BankError> {
        let user = self
            .presets()
            .find(|(_, p)| p.zones.iter().any(|z| z.instrument == index));
        if let Some((preset, _)) = user {
            return Err(BankError::InstrumentInUse { preset });
        }
        let slot = self.instruments.get_mut(index.get()).and_then(Option::take);
        slot.ok_or(BankError::NoSuchInstrument { index: index.get() })
    }

    /// Takes out the preset at `index`.
    ///
    /// # Errors
    ///
    /// [`BankError::NoSuchPreset`].
    pub fn remove_preset(&mut self, index: PresetIndex) -> Result<Preset, BankError> {
        let slot = self.presets.get_mut(index.0).and_then(Option::take);
        slot.ok_or(BankError::NoSuchPreset { index: index.0 })
    }
}
