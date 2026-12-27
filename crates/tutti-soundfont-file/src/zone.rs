//! Presets, instruments and their zones (§7.2 to §7.9, §9.4).

use crate::error::{ChunkId, ParseError};
use crate::generator::{
    ExclusiveClass, KeyRange, SampleGenerators, SampleMode, ValueGenerator, ValueGenerators,
    VelocityRange,
};
use crate::ignored::{Ignored, Level, Log, Place};
use crate::modulator::{self, Modulator};
use crate::records::{self, BagRecord, GeneratorRecord, Hydra, ModulatorRecord};
use crate::sample::Name;
use alloc::vec::Vec;
use tutti_midi1::U7;
use tutti_midi1::channel_voice::NoteNumber;

const INSTRUMENT: u16 = 41;
const KEY_RANGE: u16 = 43;
const VELOCITY_RANGE: u16 = 44;
const SAMPLE_ID: u16 = 53;

/// The place of an instrument in [`Sf2::instruments`](crate::Sf2::instruments), or in a
/// [`Bank`](crate::Bank).
///
/// Only those make one, so it names an instrument of the one it came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct InstrumentIndex(u16);

impl InstrumentIndex {
    pub(crate) fn new(index: u16) -> Self {
        Self(index)
    }

    /// The position in the bank's list.
    ///
    /// # Examples
    ///
    /// ```
    /// # use tutti_soundfont_file::{Bank, InfoText, parse};
    /// # let bytes = tutti_soundfont_file_testing::Bank::default().bytes();
    /// // A bank of one preset, one instrument and one sample.
    /// # let (bank, _) = Bank::from_sf2(&parse(&bytes)?, InfoText::new("test")?);
    /// let (index, _) = bank.instruments().next().unwrap();
    /// assert_eq!(index.get(), 0); // the first instrument
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    #[must_use]
    pub fn get(self) -> usize {
        usize::from(self.0)
    }
}

impl From<InstrumentIndex> for usize {
    fn from(index: InstrumentIndex) -> Self {
        index.get()
    }
}

/// The place of a sample in [`Sf2::samples`](crate::Sf2::samples), or in a [`Bank`](crate::Bank).
///
/// Only those make one, so it names a sample of the one it came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SampleIndex(u16);

impl SampleIndex {
    pub(crate) fn new(index: u16) -> Self {
        Self(index)
    }

    /// The position in the bank's list.
    ///
    /// # Examples
    ///
    /// ```
    /// # use tutti_soundfont_file::{Bank, InfoText, parse};
    /// # let bytes = tutti_soundfont_file_testing::Bank::default().bytes();
    /// // A bank of one preset, one instrument and one sample.
    /// # let (bank, _) = Bank::from_sf2(&parse(&bytes)?, InfoText::new("test")?);
    /// let (index, _) = bank.samples().next().unwrap();
    /// assert_eq!(index.get(), 0); // the first sample
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    #[must_use]
    pub fn get(self) -> usize {
        usize::from(self.0)
    }
}

impl From<SampleIndex> for usize {
    fn from(index: SampleIndex) -> Self {
        index.get()
    }
}

/// A sound a player picks by bank number and program number (§7.2).
///
/// It is a list of zones, each playing one instrument. See [the crate
/// page](crate#making-a-file) for an example.
#[derive(Debug, Clone, PartialEq)]
pub struct Preset {
    /// The name.
    pub name: Name,
    /// The MIDI program number.
    ///
    /// A preset numbered above 127 is kept and cannot be played.
    pub number: u16,
    /// The MIDI bank number, or 128 for percussion.
    ///
    /// A preset of a higher bank is kept and cannot be played. Of two presets with one bank and
    /// number, the first is the active one.
    pub bank: u16,
    /// `dwLibrary`, reserved, as read.
    pub library: u32,
    /// `dwGenre`, reserved, as read.
    pub genre: u32,
    /// `dwMorphology`, reserved, as read.
    pub morphology: u32,
    /// The global zone.
    pub global: Option<PresetGlobal>,
    /// The other zones, in file order.
    pub zones: Vec<PresetZone>,
}

impl Preset {
    /// The bank number of percussion presets, the highest a MIDI message can name (§7.2).
    pub const PERCUSSION_BANK: u16 = 128;

    /// Creates a preset with no zone yet, its three reserved words zero (§7.2).
    ///
    /// # Examples
    ///
    /// ```
    /// use tutti_soundfont_file::{Name, Preset};
    ///
    /// let kit = Preset::new(Name::new("Kit")?, 0, 128); // program 0 of the percussion bank
    /// assert!(kit.zones.is_empty());
    /// assert_eq!((kit.number, kit.bank), (0, 128));
    /// # Ok::<(), tutti_soundfont_file::TextError>(())
    /// ```
    #[must_use]
    pub fn new(name: Name, number: u16, bank: u16) -> Self {
        Self {
            name,
            number,
            bank,
            library: 0,
            genre: 0,
            morphology: 0,
            global: None,
            zones: Vec::new(),
        }
    }
}

/// The settings a preset shares among its zones.
///
/// A zone that states its own value uses that one in place of this.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PresetGlobal {
    /// `keyRange`.
    pub keys: Option<KeyRange>,
    /// `velRange`.
    pub velocities: Option<VelocityRange>,
    /// The value generators, which add to the instrument's (§9.4).
    pub generators: ValueGenerators,
    /// The modulators, which add to the instrument's (§9.5.1).
    pub modulators: Vec<Modulator>,
}

/// One rule of a preset: an instrument, for a range of keys and velocities.
///
/// Its settings are *added* to the instrument's.
///
/// The first zone of a preset is its global zone when the preset has other zones and the first one
/// names no instrument (§7.3). A zone that names an instrument, with other generators after it, is
/// not global: those after it are ignored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PresetZone {
    /// `keyRange`.
    pub keys: Option<KeyRange>,
    /// `velRange`.
    pub velocities: Option<VelocityRange>,
    /// The value generators.
    pub generators: ValueGenerators,
    /// The modulators.
    pub modulators: Vec<Modulator>,
    /// The instrument.
    pub instrument: InstrumentIndex,
}

/// Samples spread over the keyboard and velocities, as a list of zones (§7.6).
///
/// One with no zone is listed as [`Ignored::ZonelessInstrument`]. See [the crate
/// page](crate#making-a-file) for an example.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Instrument {
    /// The name.
    pub name: Name,
    /// The global zone.
    pub global: Option<InstrumentGlobal>,
    /// The other zones, in file order.
    pub zones: Vec<InstrumentZone>,
}

/// The settings an instrument shares among its zones.
///
/// A zone that states its own value uses that one in place of this.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstrumentGlobal {
    /// `keyRange`.
    pub keys: Option<KeyRange>,
    /// `velRange`.
    pub velocities: Option<VelocityRange>,
    /// The value generators, which replace the defaults (§9.4).
    pub generators: ValueGenerators,
    /// The sample and substitution generators.
    pub sample_generators: SampleGenerators,
    /// The modulators.
    pub modulators: Vec<Modulator>,
}

/// One rule of an instrument: a sample, for a range of keys and velocities.
///
/// Its settings *replace* the format's defaults.
///
/// # Examples
///
/// Split the keyboard between two samples. Here `low` and `high` are two of a
/// [`Bank`](crate::Bank)'s samples:
///
/// ```
/// use tutti_midi1::channel_voice::NoteNumber;
/// use tutti_soundfont_file::{InstrumentZone, KeyRange, SampleIndex};
///
/// fn split(low: SampleIndex, high: SampleIndex) -> [InstrumentZone; 2] {
///     let key = |n| NoteNumber::new(n).unwrap();
///     [(0, 59, low), (60, 127, high)].map(|(from, to, sample)| InstrumentZone {
///         keys: KeyRange::new(key(from), key(to)),
///         velocities: None,
///         generators: Default::default(),
///         sample_generators: Default::default(),
///         modulators: Vec::new(),
///         sample,
///     })
/// }
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstrumentZone {
    /// `keyRange`.
    pub keys: Option<KeyRange>,
    /// `velRange`.
    pub velocities: Option<VelocityRange>,
    /// The value generators.
    pub generators: ValueGenerators,
    /// The sample and substitution generators.
    pub sample_generators: SampleGenerators,
    /// The modulators.
    pub modulators: Vec<Modulator>,
    /// The sample.
    pub sample: SampleIndex,
}

/// Refuses indices that go down, or that do not end at the last record of `into`, the chunk
/// they point into (§7.2, §7.3, §7.6, §7.7).
fn check_indices(
    indices: impl Iterator<Item = u16>,
    records: usize,
    chunk: ChunkId,
    into: ChunkId,
) -> Result<(), ParseError> {
    let bad = ParseError::Indices { chunk, into };
    let mut last = None;
    for index in indices {
        if last.is_some_and(|last| index < last) {
            return Err(bad);
        }
        last = Some(index);
    }
    match last {
        Some(terminal) if usize::from(terminal) + 1 == records => Ok(()),
        _ => Err(bad),
    }
}

/// Checks each index chunk of the hydra against the chunk it points into.
pub(crate) fn check(hydra: &Hydra) -> Result<(), ParseError> {
    use records::{IBAG, IGEN, IMOD, INST, PBAG, PGEN, PHDR, PMOD};
    check_indices(
        hydra.phdr.iter().map(|p| p.bag),
        hydra.pbag.len(),
        PHDR,
        PBAG,
    )?;
    check_indices(
        hydra.inst.iter().map(|i| i.bag),
        hydra.ibag.len(),
        INST,
        IBAG,
    )?;
    check_indices(
        hydra.pbag.iter().map(|b| b.generator),
        hydra.pgen.len(),
        PBAG,
        PGEN,
    )?;
    check_indices(
        hydra.pbag.iter().map(|b| b.modulator),
        hydra.pmod.len(),
        PBAG,
        PMOD,
    )?;
    check_indices(
        hydra.ibag.iter().map(|b| b.generator),
        hydra.igen.len(),
        IBAG,
        IGEN,
    )?;
    check_indices(
        hydra.ibag.iter().map(|b| b.modulator),
        hydra.imod.len(),
        IBAG,
        IMOD,
    )
}

/// The three chunks of one level.
#[derive(Debug, Clone, Copy)]
struct Lists<'a> {
    level: Level,
    bags: &'a [BagRecord],
    generators: &'a [GeneratorRecord],
    modulators: &'a [ModulatorRecord],
    /// How many records the terminal generator may name.
    targets: usize,
}

/// What one zone states, with the ignored records taken out.
#[derive(Debug, Default)]
struct Zone {
    keys: Option<KeyRange>,
    velocities: Option<VelocityRange>,
    generators: ValueGenerators,
    sample_generators: SampleGenerators,
    modulators: Vec<Modulator>,
    /// The `instrument` or `sampleID` amount.
    terminal: Option<u16>,
}

impl Zone {
    fn is_empty(&self) -> bool {
        self.keys.is_none()
            && self.velocities.is_none()
            && self.generators == ValueGenerators::default()
            && self.sample_generators == SampleGenerators::default()
            && self.modulators.is_empty()
    }
}

/// Where a generator's amount goes.
#[derive(Debug, Clone, Copy)]
enum Slot {
    Value(ValueGenerator),
    Sample,
    KeyRange,
    VelocityRange,
    Unknown,
    WrongLevel,
}

/// The number of operators §8.1.3 lists, `endOper` included.
const OPERATORS: usize = 61;

fn slot(level: Level, global: bool, operator: u16) -> Slot {
    if let Some(generator) = ValueGenerator::from_operator(operator) {
        return Slot::Value(generator);
    }
    match operator {
        KEY_RANGE => Slot::KeyRange,
        VELOCITY_RANGE => Slot::VelocityRange,
        // The level's own terminal generator is taken out before this; the other's is illegal.
        INSTRUMENT | SAMPLE_ID => Slot::WrongLevel,
        // A global zone is not to state `sampleModes` (§8.1.2).
        54 if global => Slot::WrongLevel,
        0..=4 | 12 | 45..=47 | 50 | 54 | 57 | 58 => match level {
            Level::Preset => Slot::WrongLevel,
            Level::Instrument => Slot::Sample,
        },
        _ => Slot::Unknown,
    }
}

/// A substitution amount: -1 is none, 0 to 127 a value, anything else illegal.
fn substitute(amount: i16) -> Option<Option<U7>> {
    match amount {
        -1 => Some(None),
        _ => u8::try_from(amount).ok().and_then(U7::new).map(Some),
    }
}

impl Zone {
    /// Takes the amount of the generator `operator`, or answers `false` if it is illegal
    /// (§10.4).
    fn take(&mut self, slot: Slot, operator: u16, amount: [u8; 2]) -> bool {
        let signed = i16::from_le_bytes(amount);
        let ranged = |low, high| Some((U7::new(low)?, U7::new(high)?));
        let sample = &mut self.sample_generators;
        match slot {
            Slot::Value(generator) => self.generators.set(generator, signed),
            Slot::KeyRange => {
                let keys = ranged(amount[0], amount[1])
                    .and_then(|(low, high)| KeyRange::new(low.into(), high.into()));
                self.keys = keys;
                return keys.is_some();
            }
            Slot::VelocityRange => {
                let velocities = ranged(amount[0], amount[1])
                    .and_then(|(low, high)| VelocityRange::new(low, high));
                self.velocities = velocities;
                return velocities.is_some();
            }
            Slot::Sample => match operator {
                0 => sample.start = Some(signed),
                1 => sample.end = Some(signed),
                2 => sample.loop_start = Some(signed),
                3 => sample.loop_end = Some(signed),
                4 => sample.start_coarse = Some(signed),
                12 => sample.end_coarse = Some(signed),
                45 => sample.loop_start_coarse = Some(signed),
                50 => sample.loop_end_coarse = Some(signed),
                46 => {
                    sample.key = substitute(signed).map(|key| key.map(NoteNumber::from));
                    return sample.key.is_some();
                }
                47 => {
                    sample.velocity = substitute(signed);
                    return sample.velocity.is_some();
                }
                54 => {
                    sample.mode = Some(match amount[0] & 3 {
                        1 => SampleMode::Continuous,
                        3 => SampleMode::UntilRelease,
                        _ => SampleMode::NoLoop,
                    });
                }
                57 => {
                    sample.exclusive_class = match signed {
                        0 => Some(None),
                        _ => u8::try_from(signed)
                            .ok()
                            .and_then(ExclusiveClass::new)
                            .map(Some),
                    };
                    return sample.exclusive_class.is_some();
                }
                // 58, the last of `slot`'s sample operators.
                _ => {
                    sample.root_key = substitute(signed).map(|key| key.map(NoteNumber::from));
                    return sample.root_key.is_some();
                }
            },
            // Neither is stored: the caller lists them.
            Slot::Unknown | Slot::WrongLevel => {}
        }
        true
    }
}

impl Lists<'_> {
    fn places(&self) -> (Place, Place) {
        match self.level {
            Level::Preset => (Place::Pbag, Place::Pgen),
            Level::Instrument => (Place::Ibag, Place::Igen),
        }
    }

    fn terminal(&self) -> u16 {
        match self.level {
            Level::Preset => INSTRUMENT,
            Level::Instrument => SAMPLE_ID,
        }
    }

    /// The generators of one zone, `records` being its part of the chunk from `base`.
    fn zone(
        &self,
        global: bool,
        records: &[GeneratorRecord],
        base: usize,
        log: &mut Log,
    ) -> Result<Zone, ParseError> {
        let level = self.level;
        let (_, place) = self.places();
        let mut ignore = |at: usize, what| log.push(place, base + at, what);
        let mut zone = Zone::default();

        let end = records.iter().position(|g| g.operator == self.terminal());
        if let Some(end) = end {
            let index = u16::from_le_bytes(records[end].amount);
            if usize::from(index) >= self.targets {
                return Err(match level {
                    Level::Preset => ParseError::NoSuchInstrument { index },
                    Level::Instrument => ParseError::NoSuchSample { index },
                });
            }
            zone.terminal = Some(index);
            for at in end + 1..records.len() {
                let record = base + at;
                ignore(at, Ignored::GeneratorAfterTerminal { level, record });
            }
        }

        // For each operator, the last record that states it.
        let mut stated = [None; OPERATORS];
        let records = &records[..end.unwrap_or(records.len())];
        let mut after_key_ranges_only = true;
        for (at, generator) in records.iter().enumerate() {
            let record = base + at;
            let misplaced = match generator.operator {
                KEY_RANGE => at != 0,
                VELOCITY_RANGE => !after_key_ranges_only,
                _ => false,
            };
            after_key_ranges_only &= generator.operator == KEY_RANGE;
            if misplaced {
                ignore(at, Ignored::MisplacedRange { level, record });
                continue;
            }
            match slot(level, global, generator.operator) {
                Slot::Unknown => ignore(at, Ignored::UnknownGenerator { level, record }),
                Slot::WrongLevel => ignore(at, Ignored::WrongLevelGenerator { level, record }),
                slot => {
                    // Every operator with a slot is below `OPERATORS`.
                    let entry = &mut stated[usize::from(generator.operator)];
                    if let Some((earlier, ..)) = entry.replace((at, slot, *generator)) {
                        let record = base + earlier;
                        ignore(earlier, Ignored::RepeatedGenerator { level, record });
                    }
                }
            }
        }
        for (at, slot, generator) in stated.into_iter().flatten() {
            if !zone.take(slot, generator.operator, generator.amount) {
                let record = base + at;
                ignore(at, Ignored::IllegalAmount { level, record });
            }
        }
        Ok(zone)
    }

    /// The global zone and the others of the object whose bags are `first..end`, and whether it
    /// has any.
    fn zones(
        &self,
        first: u16,
        end: u16,
        log: &mut Log,
    ) -> Result<(Option<Zone>, Vec<Zone>), ParseError> {
        let level = self.level;
        let (bag_place, _) = self.places();
        let (first, end) = (usize::from(first), usize::from(end));
        let mut global = None;
        let mut zones = Vec::new();
        for record in first..end {
            // `check` has the indices monotonic and ending at the last record, and `end` is a
            // header's index, so `record + 1` is a bag and each span is in its chunk.
            let (bag, next) = (self.bags[record], self.bags[record + 1]);
            let span = usize::from(bag.generator)..usize::from(next.generator);
            let base = span.start;
            let generators = &self.generators[span];
            let terminal = generators.iter().any(|g| g.operator == self.terminal());
            let is_global = record == first && end - first > 1 && !terminal;
            if !is_global && !terminal {
                let what = Ignored::ZoneWithoutTerminal { level, record };
                log.push(bag_place, record, what);
                continue;
            }
            let mut zone = self.zone(is_global, generators, base, log)?;
            let span = usize::from(bag.modulator)..usize::from(next.modulator);
            let base = span.start;
            zone.modulators = modulator::zone(level, &self.modulators[span], base, log);
            if !is_global {
                zones.push(zone);
            } else if zone.is_empty() {
                let what = Ignored::EmptyGlobalZone { level, record };
                log.push(bag_place, record, what);
            } else {
                global = Some(zone);
            }
        }
        Ok((global, zones))
    }

    /// Lists the records before the first that a header reaches.
    fn unreferenced(&self, first_bag: u16, log: &mut Log) {
        use records::{IBAG, IGEN, IMOD, PBAG, PGEN, PMOD};
        let (chunks, gen_place) = match self.level {
            Level::Preset => ([PBAG, PGEN, PMOD], Place::Pgen),
            Level::Instrument => ([IBAG, IGEN, IMOD], Place::Igen),
        };
        let (bag_place, _) = self.places();
        let first = self.bags[usize::from(first_bag)];
        let counts = [first_bag, first.generator, first.modulator];
        let places = [bag_place, gen_place, modulator::place(self.level)];
        for ((chunk, records), place) in chunks.into_iter().zip(counts).zip(places) {
            if records > 0 {
                let records = usize::from(records);
                log.push(place, 0, Ignored::Unreferenced { chunk, records });
            }
        }
    }
}

/// The instruments, without the terminal record. `samples` is the number of sample headers.
pub(crate) fn instruments(
    hydra: &Hydra,
    samples: usize,
    log: &mut Log,
) -> Result<Vec<Instrument>, ParseError> {
    let lists = Lists {
        level: Level::Instrument,
        bags: &hydra.ibag,
        generators: &hydra.igen,
        modulators: &hydra.imod,
        targets: samples,
    };
    lists.unreferenced(hydra.inst[0].bag, log);
    let mut out = Vec::new();
    for (record, pair) in hydra.inst.windows(2).enumerate() {
        let (header, next) = (pair[0], pair[1]);
        if header.bag == next.bag {
            log.push(Place::Inst, record, Ignored::ZonelessInstrument { record });
        }
        let (global, zones) = lists.zones(header.bag, next.bag, log)?;
        out.push(Instrument {
            name: Name::from_field(header.name),
            global: global.map(|z| InstrumentGlobal {
                keys: z.keys,
                velocities: z.velocities,
                generators: z.generators,
                sample_generators: z.sample_generators,
                modulators: z.modulators,
            }),
            zones: zones
                .into_iter()
                .filter_map(|z| {
                    Some(InstrumentZone {
                        sample: SampleIndex::new(z.terminal?),
                        keys: z.keys,
                        velocities: z.velocities,
                        generators: z.generators,
                        sample_generators: z.sample_generators,
                        modulators: z.modulators,
                    })
                })
                .collect(),
        });
    }
    Ok(out)
}

/// The presets that have a zone, without the terminal record.
pub(crate) fn presets(
    hydra: &Hydra,
    instruments: usize,
    log: &mut Log,
) -> Result<Vec<Preset>, ParseError> {
    let lists = Lists {
        level: Level::Preset,
        bags: &hydra.pbag,
        generators: &hydra.pgen,
        modulators: &hydra.pmod,
        targets: instruments,
    };
    lists.unreferenced(hydra.phdr[0].bag, log);
    let mut out = Vec::new();
    for (record, pair) in hydra.phdr.windows(2).enumerate() {
        let (header, next) = (pair[0], pair[1]);
        if header.bag == next.bag {
            log.push(Place::Phdr, record, Ignored::ZonelessPreset { record });
            continue;
        }
        let (global, zones) = lists.zones(header.bag, next.bag, log)?;
        out.push(Preset {
            name: Name::from_field(header.name),
            number: header.number,
            bank: header.bank,
            library: header.library,
            genre: header.genre,
            morphology: header.morphology,
            global: global.map(|z| PresetGlobal {
                keys: z.keys,
                velocities: z.velocities,
                generators: z.generators,
                modulators: z.modulators,
            }),
            zones: zones
                .into_iter()
                .filter_map(|z| {
                    Some(PresetZone {
                        instrument: InstrumentIndex::new(z.terminal?),
                        keys: z.keys,
                        velocities: z.velocities,
                        generators: z.generators,
                        modulators: z.modulators,
                    })
                })
                .collect(),
        });
    }
    Ok(out)
}
