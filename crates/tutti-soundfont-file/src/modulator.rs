//! Modulators (§7.4, §8.2, §8.3, §9.5).

use crate::generator::ValueGenerator;
use crate::ignored::{Ignored, Level, Log, Place};
use crate::records::ModulatorRecord;
use alloc::collections::BTreeMap;
use alloc::vec;
use alloc::vec::Vec;
use tutti_midi1::U7;

/// The destination bit that marks a link to another modulator (§7.4).
const LINK_DESTINATION: u16 = 0x8000;

/// The number of a MIDI Control Change that a modulator may read.
///
/// Some numbers have other jobs and are refused: 0, 6, 32 to 63, 98 to 101 and 120 to 127 (§8.2.1).
///
/// # Examples
///
/// ```
/// use tutti_midi1::U7;
/// use tutti_soundfont_file::SourceController;
///
/// let volume = SourceController::new(U7::new(7).unwrap()).unwrap();
/// assert_eq!(volume.get().get(), 7);
/// assert!(SourceController::new(U7::new(6).unwrap()).is_none()); // Data Entry
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SourceController(U7);

impl SourceController {
    /// Creates the source controller `number`, or `None` if it may not be a source.
    ///
    /// See [`SourceController`] for an example.
    #[must_use]
    pub fn new(number: U7) -> Option<Self> {
        (!matches!(number.get(), 0 | 6 | 32..=63 | 98..=101 | 120..=127)).then_some(Self(number))
    }

    /// Returns the controller number.
    ///
    /// See [`SourceController`](SourceController#examples) for an example.
    #[must_use]
    pub fn get(self) -> U7 {
        self.0
    }
}

/// What a modulator source reads, such as the velocity or a knob (§8.2.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Controller {
    /// No controller: its output is 1.
    None,
    /// The velocity of the note.
    NoteOnVelocity,
    /// The key number of the note.
    NoteOnKey,
    /// Polyphonic key pressure.
    PolyPressure,
    /// Channel pressure.
    ChannelPressure,
    /// The pitch wheel.
    PitchWheel,
    /// The pitch wheel sensitivity, RPN 0.
    PitchWheelSensitivity,
    /// The outputs of the modulators linked to this one.
    Link,
    /// A MIDI Control Change.
    ControlChange(SourceController),
}

/// Which way a source runs (§8.2.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Direction {
    /// From the controller's minimum to its maximum.
    Positive,
    /// From the controller's maximum to its minimum.
    Negative,
}

/// What a source maps onto (§8.2.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Polarity {
    /// 0 to 1.
    Unipolar,
    /// -1 to 1.
    Bipolar,
}

/// The shape of the curve from a source's value to its effect (§8.2.4).
///
/// §8.2.4 puts the type in bits 10 to 15 and has a modulator ignored when any of bits 11 to 15 is
/// set, yet it then defines types 2 and 3, which set bit 11. The list of types is followed: a type
/// above 3 is unknown, and the modulator is ignored.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Curve {
    /// Type 0.
    Linear,
    /// Type 1.
    Concave,
    /// Type 2.
    Convex,
    /// Type 3.
    Switch,
}

/// One input of a modulator: what to read, and how to shape it (§8.2).
///
/// See [the crate page](crate#making-a-file) for an example.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Source {
    /// What is read.
    pub controller: Controller,
    /// Which way it runs.
    pub direction: Direction,
    /// What it maps onto.
    pub polarity: Polarity,
    /// The shape of the mapping.
    pub curve: Curve,
}

impl Source {
    /// The source a word states, or `None` if the word is reserved or illegal.
    fn from_word(word: u16) -> Option<Self> {
        let index = U7::masked(word.to_le_bytes()[0]);
        let controller = if word & 0x0080 != 0 {
            Controller::ControlChange(SourceController::new(index)?)
        } else {
            match index.get() {
                0 => Controller::None,
                2 => Controller::NoteOnVelocity,
                3 => Controller::NoteOnKey,
                10 => Controller::PolyPressure,
                13 => Controller::ChannelPressure,
                14 => Controller::PitchWheel,
                16 => Controller::PitchWheelSensitivity,
                127 => Controller::Link,
                _ => return None,
            }
        };
        Some(Self {
            controller,
            direction: if word & 0x0100 == 0 {
                Direction::Positive
            } else {
                Direction::Negative
            },
            polarity: if word & 0x0200 == 0 {
                Polarity::Unipolar
            } else {
                Polarity::Bipolar
            },
            curve: match word >> 10 {
                0 => Curve::Linear,
                1 => Curve::Concave,
                2 => Curve::Convex,
                3 => Curve::Switch,
                _ => return None,
            },
        })
    }
}

/// The place of a modulator in its zone's list.
///
/// One modulator can feed another, which then names it by this.
///
/// # Examples
///
/// ```
/// use tutti_soundfont_file::{Destination, ModulatorIndex};
///
/// let into_second = Destination::Link(ModulatorIndex::new(1));
/// assert_eq!(ModulatorIndex::new(1).get(), 1);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ModulatorIndex(usize);

impl ModulatorIndex {
    /// Creates the index of the modulator at `position` of the zone's `modulators`.
    ///
    /// A [`Bank`](crate::Bank) refuses a zone with a link past its list. See [`ModulatorIndex`] for
    /// an example.
    #[must_use]
    pub fn new(position: usize) -> Self {
        Self(position)
    }

    /// Returns the position in the zone's `modulators`.
    ///
    /// See [`ModulatorIndex`](ModulatorIndex#examples) for an example.
    #[must_use]
    pub fn get(self) -> usize {
        self.0
    }
}

impl From<ModulatorIndex> for usize {
    fn from(index: ModulatorIndex) -> Self {
        index.get()
    }
}

/// Where a modulator's output goes (§7.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Destination {
    /// Added to the sum of a generator.
    Generator(ValueGenerator),
    /// Into the source of a modulator of the same zone, whose source is [`Controller::Link`].
    Link(ModulatorIndex),
}

/// What is done to a modulator's output (`SFTransform`, §8.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Transform {
    /// Nothing (0).
    Linear,
    /// Its absolute value (2).
    Absolute,
}

/// A rule that lets something played move a setting (§7.4, §7.8).
///
/// Its output is `amount`, scaled by what [`source`](Self::source) and
/// [`amount_source`](Self::amount_source) read, and added to the destination. See
/// [the crate page](crate#making-a-file) for an example.
///
/// # Rules within a zone
///
/// A file and a [`Bank`](crate::Bank) keep these:
///
/// - No two modulators have the same source, destination and amount source.
/// - A link leads to a modulator whose source is [`Controller::Link`].
/// - Every modulator with that source has something linked to it.
/// - Links make no circle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Modulator {
    /// The source.
    pub source: Source,
    /// The destination.
    pub destination: Destination,
    /// The amount, in the destination's unit.
    pub amount: i16,
    /// The source that scales the amount. Its controller is never [`Controller::Link`].
    pub amount_source: Source,
    /// The transform.
    pub transform: Transform,
}

impl Source {
    /// The word that states the source.
    fn word(self) -> u16 {
        let controller = match self.controller {
            Controller::None => 0,
            Controller::NoteOnVelocity => 2,
            Controller::NoteOnKey => 3,
            Controller::PolyPressure => 10,
            Controller::ChannelPressure => 13,
            Controller::PitchWheel => 14,
            Controller::PitchWheelSensitivity => 16,
            Controller::Link => 127,
            Controller::ControlChange(number) => 0x80 | u16::from(number.get().get()),
        };
        let direction = u16::from(self.direction == Direction::Negative) << 8;
        let polarity = u16::from(self.polarity == Polarity::Bipolar) << 9;
        let curve = match self.curve {
            Curve::Linear => 0,
            Curve::Concave => 1,
            Curve::Convex => 2,
            Curve::Switch => 3,
        };
        controller | direction | polarity | curve << 10
    }
}

/// The highest modulator a destination's 15 bits can name.
const LAST_LINK: usize = (LINK_DESTINATION - 1) as usize;

impl Modulator {
    /// The record that states the modulator. A link past [`LAST_LINK`] is written as that one.
    pub(crate) fn record(&self) -> ModulatorRecord {
        ModulatorRecord {
            source: self.source.word(),
            destination: match self.destination {
                Destination::Generator(generator) => generator as u16,
                Destination::Link(to) => {
                    let to = u16::try_from(to.get().min(LAST_LINK)).unwrap_or_default();
                    LINK_DESTINATION | to
                }
            },
            amount: self.amount,
            amount_source: self.amount_source.word(),
            transform: match self.transform {
                Transform::Linear => 0,
                Transform::Absolute => 2,
            },
        }
    }
}

/// Whether the modulators of one zone would all be read back: the reader's own checks, over
/// the records they would be written as. The error is the first thing the reader would ignore.
pub(crate) fn check(level: Level, modulators: &[Modulator]) -> Result<(), Ignored> {
    let past =
        |m: &Modulator| matches!(m.destination, Destination::Link(to) if to.get() > LAST_LINK);
    if let Some(record) = modulators.iter().position(past) {
        return Err(Ignored::DanglingLink { level, record });
    }
    let records: Vec<_> = modulators.iter().map(Modulator::record).collect();
    let mut log = Log::default();
    zone(level, &records, 0, &mut log);
    log.into_file_order()
        .first()
        .map_or(Ok(()), |&what| Err(what))
}

/// Where a record's destination points, before the zone's ignored records are taken out.
#[derive(Debug, Clone, Copy)]
enum Target {
    Generator(ValueGenerator),
    Record(usize),
}

#[derive(Debug, Clone, Copy)]
struct Candidate {
    source: Source,
    target: Target,
    amount: i16,
    amount_source: Source,
    transform: Transform,
}

/// The chunk a level's modulators are in.
pub(crate) fn place(level: Level) -> Place {
    match level {
        Level::Preset => Place::Pmod,
        Level::Instrument => Place::Imod,
    }
}

/// The fields of one record that are defined, or why not.
fn decode(level: Level, record: usize, raw: ModulatorRecord) -> Result<Candidate, Ignored> {
    let unknown_source = Ignored::UnknownSource { level, record };
    let source = Source::from_word(raw.source).ok_or(unknown_source)?;
    let amount_source = Source::from_word(raw.amount_source).ok_or(unknown_source)?;
    if amount_source.controller == Controller::Link {
        return Err(Ignored::LinkedAmountSource { level, record });
    }
    let transform = match raw.transform {
        0 => Transform::Linear,
        2 => Transform::Absolute,
        _ => return Err(Ignored::UnknownTransform { level, record }),
    };
    let target = if raw.destination & LINK_DESTINATION != 0 {
        Target::Record(usize::from(raw.destination & !LINK_DESTINATION))
    } else {
        let generator = ValueGenerator::from_operator(raw.destination);
        Target::Generator(generator.ok_or(Ignored::UnknownDestination { level, record })?)
    };
    Ok(Candidate {
        source,
        target,
        amount: raw.amount,
        amount_source,
        transform,
    })
}

/// The records that are part of a circle of links. A record links to at most one other, so each
/// chain of links is followed once.
fn circular(candidates: &[Option<Candidate>]) -> Vec<usize> {
    #[derive(Clone, Copy, PartialEq)]
    enum Seen {
        No,
        OnPath,
        Done,
    }
    let next = |at: usize| match candidates[at]?.target {
        Target::Record(to) => candidates.get(to)?.map(|_| to),
        Target::Generator(_) => None,
    };
    let mut seen = vec![Seen::No; candidates.len()];
    let mut circular = Vec::new();
    let mut path = Vec::new();
    for start in 0..candidates.len() {
        let mut at = Some(start);
        while let Some(here) = at.filter(|&here| seen[here] == Seen::No) {
            seen[here] = Seen::OnPath;
            path.push(here);
            at = next(here);
        }
        if let Some(back) = at.filter(|&at| seen[at] == Seen::OnPath) {
            circular.extend(path.iter().copied().skip_while(|&member| member != back));
        }
        for member in path.drain(..) {
            seen[member] = Seen::Done;
        }
    }
    circular
}

/// The modulators of one zone: `records` of the level's modulator chunk, the first of them at
/// `base`.
pub(crate) fn zone(
    level: Level,
    records: &[ModulatorRecord],
    base: usize,
    log: &mut Log,
) -> Vec<Modulator> {
    let mut ignore = |at: usize, what| log.push(place(level), base + at, what);

    // The later of two with one identity stands.
    let identity = |m: &ModulatorRecord| (m.source, m.destination, m.amount_source);
    let last: BTreeMap<_, _> = records
        .iter()
        .enumerate()
        .map(|(at, raw)| (identity(raw), at))
        .collect();
    let mut candidates: Vec<Option<Candidate>> = records
        .iter()
        .enumerate()
        .map(|(at, raw)| {
            let record = base + at;
            if last.get(&identity(raw)) != Some(&at) {
                ignore(at, Ignored::RepeatedModulator { level, record });
                return None;
            }
            decode(level, record, *raw)
                .map_err(|what| ignore(at, what))
                .ok()
        })
        .collect();

    // Circles first, whole: every member sees the circle before any is taken out.
    for at in circular(&candidates) {
        candidates[at] = None;
        let record = base + at;
        ignore(at, Ignored::CircularLink { level, record });
    }

    // Who links to each record.
    let mut linkers = vec![Vec::new(); records.len()];
    let mut linked = vec![0_usize; records.len()];
    for (at, candidate) in candidates.iter().enumerate() {
        if let Some(Target::Record(to)) = candidate.map(|c| c.target)
            && to < records.len()
        {
            linkers[to].push(at);
            linked[to] += 1;
        }
    }
    // Ignoring one can leave another with nowhere to send, or nothing sent to it: each is
    // looked at again when a neighbour goes.
    let mut pending: Vec<usize> = (0..records.len()).rev().collect();
    while let Some(at) = pending.pop() {
        let Some(candidate) = candidates[at] else {
            continue;
        };
        let record = base + at;
        let dangling = match candidate.target {
            Target::Generator(_) => false,
            Target::Record(to) => !candidates
                .get(to)
                .copied()
                .flatten()
                .is_some_and(|c| c.source.controller == Controller::Link),
        };
        let what = if dangling {
            Ignored::DanglingLink { level, record }
        } else if candidate.source.controller == Controller::Link && linked[at] == 0 {
            Ignored::UnlinkedSource { level, record }
        } else {
            continue;
        };
        candidates[at] = None;
        ignore(at, what);
        if let Target::Record(to) = candidate.target
            && to < records.len()
        {
            linked[to] -= 1;
            pending.push(to);
        }
        pending.extend_from_slice(&linkers[at]);
    }

    // Each record's position among those that stand.
    let positions: Vec<usize> = candidates
        .iter()
        .scan(0, |standing, candidate| {
            let position = *standing;
            *standing += usize::from(candidate.is_some());
            Some(position)
        })
        .collect();
    candidates
        .iter()
        .flatten()
        .map(|c| Modulator {
            source: c.source,
            destination: match c.target {
                Target::Generator(generator) => Destination::Generator(generator),
                // A link that stands names a record that stands.
                Target::Record(to) => Destination::Link(ModulatorIndex(positions[to])),
            },
            amount: c.amount,
            amount_source: c.amount_source,
            transform: c.transform,
        })
        .collect()
}
