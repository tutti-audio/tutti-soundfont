//! Generators (§8.1) and the values a zone states.

use core::fmt;
use core::ops::RangeInclusive;
use tutti_midi1::U7;
use tutti_midi1::channel_voice::NoteNumber;
use tutti_units::Unit;

macro_rules! value_generators {
    ($($name:ident = $number:literal, $default:literal, $low:literal ..= $high:literal, $doc:literal;)*) => {
        /// The generators whose value drives the signal path (the value generators of §8.1.1):
        /// legal in preset and instrument zones, and the destinations of modulators. Each
        /// one's number is its operator in the file.
        ///
        /// ```
        /// use tutti_sf2::ValueGenerator;
        ///
        /// assert_eq!(ValueGenerator::InitialFilterFc as u16, 8);
        /// assert_eq!(ValueGenerator::InitialFilterFc.default_amount(), 13_500);
        /// ```
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
        #[non_exhaustive]
        pub enum ValueGenerator {
            $(#[doc = $doc] $name = $number,)*
        }

        impl ValueGenerator {
            /// Every value generator, by ascending operator.
            pub const ALL: &'static [ValueGenerator] = &[$(ValueGenerator::$name,)*];

            /// The amount an instrument zone has when neither it nor its global zone states
            /// one (§8.1.3).
            #[must_use]
            pub const fn default_amount(self) -> i16 {
                match self {
                    $(Self::$name => $default,)*
                }
            }

            /// The range §8.1.3 gives. An amount outside it is kept as written: the nearest
            /// value is substituted once preset and instrument amounts are summed (§10.5).
            #[must_use]
            pub const fn range(self) -> RangeInclusive<i16> {
                match self {
                    $(Self::$name => $low..=$high,)*
                }
            }

            pub(crate) const fn from_operator(operator: u16) -> Option<Self> {
                match operator {
                    $($number => Some(Self::$name),)*
                    _ => None,
                }
            }
        }
    };
}

value_generators! {
    ModLfoToPitch = 5, 0, -12_000..=12_000, "`modLfoToPitch`, cents.";
    VibLfoToPitch = 6, 0, -12_000..=12_000, "`vibLfoToPitch`, cents.";
    ModEnvToPitch = 7, 0, -12_000..=12_000, "`modEnvToPitch`, cents.";
    InitialFilterFc = 8, 13_500, 1_500..=13_500, "`initialFilterFc`, absolute cents.";
    InitialFilterQ = 9, 0, 0..=960, "`initialFilterQ`, centibels.";
    ModLfoToFilterFc = 10, 0, -12_000..=12_000, "`modLfoToFilterFc`, cents.";
    ModEnvToFilterFc = 11, 0, -12_000..=12_000, "`modEnvToFilterFc`, cents.";
    ModLfoToVolume = 13, 0, -960..=960, "`modLfoToVolume`, centibels.";
    ChorusEffectsSend = 15, 0, 0..=1_000, "`chorusEffectsSend`, 0.1%.";
    ReverbEffectsSend = 16, 0, 0..=1_000, "`reverbEffectsSend`, 0.1%.";
    Pan = 17, 0, -500..=500, "`pan`, 0.1%.";
    DelayModLfo = 21, -12_000, -12_000..=5_000, "`delayModLFO`, timecents.";
    FreqModLfo = 22, 0, -16_000..=4_500, "`freqModLFO`, absolute cents.";
    DelayVibLfo = 23, -12_000, -12_000..=5_000, "`delayVibLFO`, timecents.";
    FreqVibLfo = 24, 0, -16_000..=4_500, "`freqVibLFO`, absolute cents.";
    DelayModEnv = 25, -12_000, -12_000..=5_000, "`delayModEnv`, timecents.";
    AttackModEnv = 26, -12_000, -12_000..=8_000, "`attackModEnv`, timecents.";
    HoldModEnv = 27, -12_000, -12_000..=5_000, "`holdModEnv`, timecents.";
    DecayModEnv = 28, -12_000, -12_000..=8_000, "`decayModEnv`, timecents.";
    SustainModEnv = 29, 0, 0..=1_000, "`sustainModEnv`, 0.1% below the peak.";
    ReleaseModEnv = 30, -12_000, -12_000..=8_000, "`releaseModEnv`, timecents.";
    KeynumToModEnvHold = 31, 0, -1_200..=1_200, "`keynumToModEnvHold`, timecents per key.";
    KeynumToModEnvDecay = 32, 0, -1_200..=1_200, "`keynumToModEnvDecay`, timecents per key.";
    DelayVolEnv = 33, -12_000, -12_000..=5_000, "`delayVolEnv`, timecents.";
    AttackVolEnv = 34, -12_000, -12_000..=8_000, "`attackVolEnv`, timecents.";
    HoldVolEnv = 35, -12_000, -12_000..=5_000, "`holdVolEnv`, timecents.";
    DecayVolEnv = 36, -12_000, -12_000..=8_000, "`decayVolEnv`, timecents.";
    SustainVolEnv = 37, 0, 0..=1_440, "`sustainVolEnv`, centibels of attenuation.";
    ReleaseVolEnv = 38, -12_000, -12_000..=8_000, "`releaseVolEnv`, timecents.";
    KeynumToVolEnvHold = 39, 0, -1_200..=1_200, "`keynumToVolEnvHold`, timecents per key.";
    KeynumToVolEnvDecay = 40, 0, -1_200..=1_200, "`keynumToVolEnvDecay`, timecents per key.";
    InitialAttenuation = 48, 0, 0..=1_440, "`initialAttenuation`, centibels.";
    CoarseTune = 51, 0, -120..=120, "`coarseTune`, semitones.";
    FineTune = 52, 0, -99..=99, "`fineTune`, cents.";
    ScaleTuning = 56, 100, 0..=1_200, "`scaleTuning`, cents per key.";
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
    pub fn iter(&self) -> impl Iterator<Item = (ValueGenerator, i16)> + '_ {
        ValueGenerator::ALL
            .iter()
            .filter_map(|&g| Some((g, self.get(g)?)))
    }

    pub(crate) fn set(&mut self, generator: ValueGenerator, amount: i16) {
        self.amounts[generator as usize] = Some(amount);
    }
}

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
/// use tutti_sf2::ExclusiveClass;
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

macro_rules! range {
    ($(#[$doc:meta])* $name:ident of $value:ident) => {
        $(#[$doc])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub struct $name {
            /// Not above `end`.
            start: $value,
            end: $value,
        }

        impl $name {
            /// Every value, 0 to 127.
            pub const FULL: Self = Self {
                start: $value::new(0).unwrap(),
                end: $value::new(127).unwrap(),
            };

            /// The values from `start` to `end`, both included, or `None` if `start` is above
            /// `end`.
            #[must_use]
            pub fn new(start: $value, end: $value) -> Option<Self> {
                (start <= end).then_some(Self { start, end })
            }

            /// The lowest value.
            #[must_use]
            pub fn start(self) -> $value {
                self.start
            }

            /// The highest value.
            #[must_use]
            pub fn end(self) -> $value {
                self.end
            }

            /// Whether `value` is in the range.
            #[must_use]
            pub fn contains(self, value: $value) -> bool {
                self.start <= value && value <= self.end
            }

            /// The values in both ranges, if any are (§9.4).
            #[must_use]
            pub fn intersect(self, other: Self) -> Option<Self> {
                Self::new(self.start.max(other.start), self.end.min(other.end))
            }
        }
    };
}

range! {
    /// The keys a zone is for (`keyRange`, §8.1.2).
    ///
    /// The amount's first byte in the file is the lowest key and its second the highest, the
    /// order of `rangesType`'s `byLo` and `byHi` (§4.5). The descriptions of `keyRange` and
    /// `velRange` in §8.1.2 put the high end in the least significant byte and the low end in
    /// the most significant one, which in a little-endian file is the opposite order. The two
    /// cannot both hold; the type definition is followed.
    KeyRange of NoteNumber
}

range! {
    /// The velocities a zone is for (`velRange`, §8.1.2). The byte order is [`KeyRange`]'s.
    VelocityRange of U7
}
