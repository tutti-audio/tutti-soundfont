//! Generators (§8.1) and the values a zone states.

use core::fmt;
use core::iter::FusedIterator;
use core::ops::{Bound, RangeBounds, RangeInclusive};
use core::slice;
use tutti_midi1::U7;
use tutti_midi1::channel_voice::NoteNumber;
use tutti_units::Unit;

/// The generators whose value drives the signal path (the value generators of §8.1.1):
/// legal in preset and instrument zones, and the destinations of modulators. Each
/// one's number is its operator in the file.
///
/// ```
/// use tutti_soundfont_file::ValueGenerator;
///
/// assert_eq!(ValueGenerator::InitialFilterFc as u16, 8);
/// assert_eq!(ValueGenerator::InitialFilterFc.default_amount(), 13_500);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[non_exhaustive]
pub enum ValueGenerator {
    /// `modLfoToPitch`, cents.
    ModLfoToPitch = 5,
    /// `vibLfoToPitch`, cents.
    VibLfoToPitch = 6,
    /// `modEnvToPitch`, cents.
    ModEnvToPitch = 7,
    /// `initialFilterFc`, absolute cents.
    InitialFilterFc = 8,
    /// `initialFilterQ`, centibels.
    InitialFilterQ = 9,
    /// `modLfoToFilterFc`, cents.
    ModLfoToFilterFc = 10,
    /// `modEnvToFilterFc`, cents.
    ModEnvToFilterFc = 11,
    /// `modLfoToVolume`, centibels.
    ModLfoToVolume = 13,
    /// `chorusEffectsSend`, 0.1%.
    ChorusEffectsSend = 15,
    /// `reverbEffectsSend`, 0.1%.
    ReverbEffectsSend = 16,
    /// `pan`, 0.1%.
    Pan = 17,
    /// `delayModLFO`, timecents.
    DelayModLfo = 21,
    /// `freqModLFO`, absolute cents.
    FreqModLfo = 22,
    /// `delayVibLFO`, timecents.
    DelayVibLfo = 23,
    /// `freqVibLFO`, absolute cents.
    FreqVibLfo = 24,
    /// `delayModEnv`, timecents.
    DelayModEnv = 25,
    /// `attackModEnv`, timecents.
    AttackModEnv = 26,
    /// `holdModEnv`, timecents.
    HoldModEnv = 27,
    /// `decayModEnv`, timecents.
    DecayModEnv = 28,
    /// `sustainModEnv`, 0.1% below the peak.
    SustainModEnv = 29,
    /// `releaseModEnv`, timecents.
    ReleaseModEnv = 30,
    /// `keynumToModEnvHold`, timecents per key.
    KeynumToModEnvHold = 31,
    /// `keynumToModEnvDecay`, timecents per key.
    KeynumToModEnvDecay = 32,
    /// `delayVolEnv`, timecents.
    DelayVolEnv = 33,
    /// `attackVolEnv`, timecents.
    AttackVolEnv = 34,
    /// `holdVolEnv`, timecents.
    HoldVolEnv = 35,
    /// `decayVolEnv`, timecents.
    DecayVolEnv = 36,
    /// `sustainVolEnv`, centibels of attenuation.
    SustainVolEnv = 37,
    /// `releaseVolEnv`, timecents.
    ReleaseVolEnv = 38,
    /// `keynumToVolEnvHold`, timecents per key.
    KeynumToVolEnvHold = 39,
    /// `keynumToVolEnvDecay`, timecents per key.
    KeynumToVolEnvDecay = 40,
    /// `initialAttenuation`, centibels.
    InitialAttenuation = 48,
    /// `coarseTune`, semitones.
    CoarseTune = 51,
    /// `fineTune`, cents.
    FineTune = 52,
    /// `scaleTuning`, cents per key.
    ScaleTuning = 56,
}

impl ValueGenerator {
    /// Every value generator, by ascending operator.
    pub const ALL: &'static [ValueGenerator] = &[
        Self::ModLfoToPitch,
        Self::VibLfoToPitch,
        Self::ModEnvToPitch,
        Self::InitialFilterFc,
        Self::InitialFilterQ,
        Self::ModLfoToFilterFc,
        Self::ModEnvToFilterFc,
        Self::ModLfoToVolume,
        Self::ChorusEffectsSend,
        Self::ReverbEffectsSend,
        Self::Pan,
        Self::DelayModLfo,
        Self::FreqModLfo,
        Self::DelayVibLfo,
        Self::FreqVibLfo,
        Self::DelayModEnv,
        Self::AttackModEnv,
        Self::HoldModEnv,
        Self::DecayModEnv,
        Self::SustainModEnv,
        Self::ReleaseModEnv,
        Self::KeynumToModEnvHold,
        Self::KeynumToModEnvDecay,
        Self::DelayVolEnv,
        Self::AttackVolEnv,
        Self::HoldVolEnv,
        Self::DecayVolEnv,
        Self::SustainVolEnv,
        Self::ReleaseVolEnv,
        Self::KeynumToVolEnvHold,
        Self::KeynumToVolEnvDecay,
        Self::InitialAttenuation,
        Self::CoarseTune,
        Self::FineTune,
        Self::ScaleTuning,
    ];

    /// The default amount, the lowest and the highest (§8.1.3).
    const fn summary(self) -> (i16, i16, i16) {
        match self {
            Self::ModLfoToPitch => (0, -12_000, 12_000),
            Self::VibLfoToPitch => (0, -12_000, 12_000),
            Self::ModEnvToPitch => (0, -12_000, 12_000),
            Self::InitialFilterFc => (13_500, 1_500, 13_500),
            Self::InitialFilterQ => (0, 0, 960),
            Self::ModLfoToFilterFc => (0, -12_000, 12_000),
            Self::ModEnvToFilterFc => (0, -12_000, 12_000),
            Self::ModLfoToVolume => (0, -960, 960),
            Self::ChorusEffectsSend => (0, 0, 1_000),
            Self::ReverbEffectsSend => (0, 0, 1_000),
            Self::Pan => (0, -500, 500),
            Self::DelayModLfo => (-12_000, -12_000, 5_000),
            Self::FreqModLfo => (0, -16_000, 4_500),
            Self::DelayVibLfo => (-12_000, -12_000, 5_000),
            Self::FreqVibLfo => (0, -16_000, 4_500),
            Self::DelayModEnv => (-12_000, -12_000, 5_000),
            Self::AttackModEnv => (-12_000, -12_000, 8_000),
            Self::HoldModEnv => (-12_000, -12_000, 5_000),
            Self::DecayModEnv => (-12_000, -12_000, 8_000),
            Self::SustainModEnv => (0, 0, 1_000),
            Self::ReleaseModEnv => (-12_000, -12_000, 8_000),
            Self::KeynumToModEnvHold => (0, -1_200, 1_200),
            Self::KeynumToModEnvDecay => (0, -1_200, 1_200),
            Self::DelayVolEnv => (-12_000, -12_000, 5_000),
            Self::AttackVolEnv => (-12_000, -12_000, 8_000),
            Self::HoldVolEnv => (-12_000, -12_000, 5_000),
            Self::DecayVolEnv => (-12_000, -12_000, 8_000),
            Self::SustainVolEnv => (0, 0, 1_440),
            Self::ReleaseVolEnv => (-12_000, -12_000, 8_000),
            Self::KeynumToVolEnvHold => (0, -1_200, 1_200),
            Self::KeynumToVolEnvDecay => (0, -1_200, 1_200),
            Self::InitialAttenuation => (0, 0, 1_440),
            Self::CoarseTune => (0, -120, 120),
            Self::FineTune => (0, -99, 99),
            Self::ScaleTuning => (100, 0, 1_200),
        }
    }

    /// The amount an instrument zone has when neither it nor its global zone states
    /// one (§8.1.3).
    #[must_use]
    pub const fn default_amount(self) -> i16 {
        self.summary().0
    }

    /// The range §8.1.3 gives. An amount outside it is kept as written: the nearest
    /// value is substituted once preset and instrument amounts are summed (§10.5).
    #[must_use]
    pub const fn range(self) -> RangeInclusive<i16> {
        let (_, low, high) = self.summary();
        low..=high
    }

    pub(crate) fn from_operator(operator: u16) -> Option<Self> {
        Self::ALL.iter().copied().find(|&g| g as u16 == operator)
    }
}

/// One more than the highest value generator's operator.
const OPERATORS: usize = ValueGenerator::ScaleTuning as usize + 1;

/// The amounts a zone states, each in the specification's unit for its generator: timecents,
/// cents, centibels, 0.1% or semitones. They are the file's values, not clamped and not summed.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct ValueGenerators {
    amounts: [Option<i16>; OPERATORS],
}

impl ValueGenerators {
    /// The amount the zone states for `generator`.
    #[must_use]
    pub fn get(&self, generator: ValueGenerator) -> Option<i16> {
        self.amounts[generator as usize]
    }

    /// The generators the zone states and their amounts, by ascending operator.
    #[must_use]
    pub fn iter(&self) -> ValueGeneratorsIter<'_> {
        ValueGeneratorsIter {
            amounts: self,
            rest: ValueGenerator::ALL.iter(),
        }
    }

    /// States `amount` for `generator`, as it is: §10.5 substitutes the nearest useful value
    /// only once preset and instrument amounts are summed.
    pub fn set(&mut self, generator: ValueGenerator, amount: i16) {
        self.amounts[generator as usize] = Some(amount);
    }

    /// States nothing for `generator`.
    pub fn clear(&mut self, generator: ValueGenerator) {
        self.amounts[generator as usize] = None;
    }
}

impl<'a> IntoIterator for &'a ValueGenerators {
    type Item = (ValueGenerator, i16);
    type IntoIter = ValueGeneratorsIter<'a>;

    fn into_iter(self) -> ValueGeneratorsIter<'a> {
        self.iter()
    }
}

/// The iterator of [`ValueGenerators::iter`].
#[derive(Debug, Clone)]
pub struct ValueGeneratorsIter<'a> {
    amounts: &'a ValueGenerators,
    rest: slice::Iter<'static, ValueGenerator>,
}

impl Iterator for ValueGeneratorsIter<'_> {
    type Item = (ValueGenerator, i16);

    fn next(&mut self) -> Option<Self::Item> {
        let amounts = self.amounts;
        self.rest.find_map(|&g| Some((g, amounts.get(g)?)))
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        (0, Some(self.rest.len()))
    }
}

impl FusedIterator for ValueGeneratorsIter<'_> {}

impl Default for ValueGenerators {
    /// No generator stated.
    fn default() -> Self {
        Self {
            amounts: [None; OPERATORS],
        }
    }
}

impl fmt::Debug for ValueGenerators {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_map().entries(self.iter()).finish()
    }
}

/// How `sampleModes` loops a sample (§8.1.2, §9.1.2). The value's two low bits are read: 0, and
/// the unused 2, are no loop.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SampleMode {
    /// The sample plays once.
    NoLoop,
    /// The loop repeats until the note ends.
    Continuous,
    /// The loop repeats while the key is down, then the sample plays to its end.
    UntilRelease,
}

/// A non-zero exclusive class (§8.1.2, `exclusiveClass`): starting a note of the class ends the
/// other notes of the class in the preset.
///
/// ```
/// use tutti_soundfont_file::ExclusiveClass;
///
/// assert_eq!(ExclusiveClass::new(1).map(ExclusiveClass::get), Some(1));
/// assert_eq!(ExclusiveClass::new(0), None);
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Unit)]
#[unit(range(min = 1, max = 127))]
pub struct ExclusiveClass(u8);

/// The generators only an instrument zone may state (§8.5): the sample and substitution
/// generators. A field is `None` when the zone does not state it.
///
/// The last four have an amount that stands for no value, which a local zone may state to replace what
/// its global zone states; that is `Some(None)`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct SampleGenerators {
    /// `startAddrsOffset`, in sample data points.
    pub start: Option<i16>,
    /// `endAddrsOffset`, in points.
    pub end: Option<i16>,
    /// `startloopAddrsOffset`, in points.
    pub loop_start: Option<i16>,
    /// `endloopAddrsOffset`, in points.
    pub loop_end: Option<i16>,
    /// `startAddrsCoarseOffset`, in units of 32768 points.
    pub start_coarse: Option<i16>,
    /// `endAddrsCoarseOffset`, in units of 32768 points.
    pub end_coarse: Option<i16>,
    /// `startloopAddrsCoarseOffset`, in units of 32768 points.
    pub loop_start_coarse: Option<i16>,
    /// `endloopAddrsCoarseOffset`, in units of 32768 points.
    pub loop_end_coarse: Option<i16>,
    /// `keynum`: the key the note is taken to have. A stated -1 is none.
    pub key: Option<Option<NoteNumber>>,
    /// `velocity`: the velocity the note is taken to have. A stated -1 is none.
    pub velocity: Option<Option<U7>>,
    /// `sampleModes`.
    pub mode: Option<SampleMode>,
    /// `exclusiveClass`. A stated 0 is no class.
    pub exclusive_class: Option<Option<ExclusiveClass>>,
    /// `overridingRootKey`. A stated -1 is the sample header's original key.
    pub root_key: Option<Option<NoteNumber>>,
}

/// The keys or the velocities a zone is for, both ends included. It is never empty.
///
/// The bank's zones state a [`KeyRange`] or a [`VelocityRange`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ZoneRange<T> {
    /// Not above `end`.
    start: T,
    end: T,
}

/// The keys a zone is for (`keyRange`, §8.1.2).
///
/// The amount's first byte in the file is the lowest key and its second the highest, the
/// order of `rangesType`'s `byLo` and `byHi` (§4.5). The descriptions of `keyRange` and
/// `velRange` in §8.1.2 put the high end in the least significant byte and the low end in
/// the most significant one, which in a little-endian file is the opposite order. The two
/// cannot both hold; the type definition is followed.
pub type KeyRange = ZoneRange<NoteNumber>;

/// The velocities a zone is for (`velRange`, §8.1.2). The byte order is [`KeyRange`]'s.
pub type VelocityRange = ZoneRange<U7>;

impl ZoneRange<NoteNumber> {
    /// Every key, 0 to 127.
    pub const FULL: Self = Self {
        start: NoteNumber::new(0).unwrap(),
        end: NoteNumber::new(127).unwrap(),
    };
}

impl ZoneRange<U7> {
    /// Every velocity, 0 to 127.
    pub const FULL: Self = Self {
        start: U7::new(0).unwrap(),
        end: U7::new(127).unwrap(),
    };
}

impl<T: Copy + Ord> ZoneRange<T> {
    /// The values from `start` to `end`, both included, or `None` if `start` is above `end`.
    #[must_use]
    pub fn new(start: T, end: T) -> Option<Self> {
        (start <= end).then_some(Self { start, end })
    }

    /// The lowest value.
    #[must_use]
    pub fn start(self) -> T {
        self.start
    }

    /// The highest value.
    #[must_use]
    pub fn end(self) -> T {
        self.end
    }

    /// Whether `value` is in the range.
    #[must_use]
    pub fn contains(self, value: T) -> bool {
        self.start <= value && value <= self.end
    }

    /// The values in both ranges, if any are (§9.4).
    #[must_use]
    pub fn intersect(self, other: Self) -> Option<Self> {
        Self::new(self.start.max(other.start), self.end.min(other.end))
    }
}

impl<T> RangeBounds<T> for ZoneRange<T> {
    fn start_bound(&self) -> Bound<&T> {
        Bound::Included(&self.start)
    }

    fn end_bound(&self) -> Bound<&T> {
        Bound::Included(&self.end)
    }
}

impl From<KeyRange> for RangeInclusive<NoteNumber> {
    fn from(range: KeyRange) -> Self {
        range.start..=range.end
    }
}

impl From<VelocityRange> for RangeInclusive<U7> {
    fn from(range: VelocityRange) -> Self {
        range.start..=range.end
    }
}
