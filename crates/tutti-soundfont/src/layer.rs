//! One sample with everything its zones say about it.

use crate::channel::ChannelInputs;
use crate::modulator::{self, Node};
use alloc::boxed::Box;
use core::ops::Range;
use tutti_dsp_sample::SampleLayout;
use tutti_midi1::U7;
use tutti_midi1::channel_voice::NoteNumber;
use tutti_soundfont_file::{SampleIndex, ValueGenerator};
use tutti_ump::soundfont_nrpn;
use tutti_units::{Cents, SampleRate};

/// One past the highest value generator's operator.
pub(crate) const GENERATORS: usize = ValueGenerator::ScaleTuning as usize + 1;

/// The key, velocity and pressure of a note, which a modulator may read (§8.2.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct NoteSources {
    /// The key of the note-on.
    pub key: NoteNumber,
    /// The velocity of the note-on.
    pub velocity: U7,
    /// The note's polyphonic key pressure.
    pub pressure: U7,
}

/// One sample of a [`Region`](crate::Region), with all its settings put together.
///
/// The preset's settings are laid over the instrument's (§9.4). A [`Voice`](crate::Voice) does this
/// for you; read a layer if you write your own.
///
/// # Examples
///
/// A note struck softly is quieter. That is a modulator every SoundFont has, from velocity to
/// attenuation:
///
/// ```
/// # use tutti_midi1::U7;
/// # use tutti_midi1::channel_voice::NoteNumber;
/// # use tutti_soundfont::{Bank, PresetBank};
/// # let mut file = tutti_soundfont_file_testing::Bank::default();
/// # // Loop the one sample, so that a note lasts while the key is down.
/// # file.instruments[0].zones[0].generators.insert(0, tutti_soundfont_file_testing::amount(54, 1));
/// # let bytes = file.bytes();
/// // `bytes` is a file with one preset, whose sample loops.
/// let bank = Bank::new(&tutti_soundfont_file::parse(&bytes)?)?;
/// # let preset = bank.preset(PresetBank::new(0).unwrap(), U7::new(0).unwrap()).unwrap();
/// # let key = NoteNumber::new(60).unwrap();
/// # let velocity = U7::new(127).unwrap();
/// # let region = bank.regions(preset, key, velocity).next().unwrap();
/// # use tutti_ump::controller_state::{ControllerState, InitialValues};
/// # use tutti_units::{Cents, SampleRate, Semitones};
/// # let channel = ControllerState::new(InitialValues {
/// #     volume: U7::new(127).unwrap(),
/// #     pan: U7::new(64).unwrap(),
/// #     expression: U7::new(127).unwrap(),
/// #     reverb_send: U7::new(0).unwrap(),
/// #     chorus_send: U7::new(0).unwrap(),
/// #     bend_range: Semitones::new(2.0),
/// #     modulation_range: Cents::new(50.0),
/// # });
/// use tutti_soundfont::NoteSources;
/// use tutti_soundfont_file::ValueGenerator;
///
/// let layer = &bank.region(region).layers()[0];
/// let note = |velocity| NoteSources {
///     key,
///     velocity: U7::new(velocity).unwrap(),
///     pressure: U7::MIN,
/// };
/// // The bank states no attenuation...
/// assert_eq!(layer.sum(ValueGenerator::InitialAttenuation), 0);
/// // ...and a full strike adds none, while a soft one does.
/// let quiet = ValueGenerator::InitialAttenuation;
/// assert_eq!(layer.value(quiet, note(127), &channel), 0.0);
/// assert!(layer.value(quiet, note(40), &channel) > 0.0);
///
/// assert!(!layer.is_instant(ValueGenerator::AttackVolEnv));
/// assert_eq!(layer.root_key(), key);
/// assert_eq!(bank.points(layer).map(|_| ()), Some(()));
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Debug, Clone)]
pub struct Layer {
    pub(crate) sample: SampleIndex,
    /// For each operator, the instrument's amount or the default, plus the preset's.
    pub(crate) sums: [i32; GENERATORS],
    /// Bit `n`: the instrument level states -32768 for operator `n`, a time.
    pub(crate) instant: u64,
    /// The part of the pool the sample is read from.
    pub(crate) view: Range<usize>,
    pub(crate) layout: SampleLayout,
    pub(crate) sample_rate: SampleRate,
    pub(crate) correction: Cents,
    pub(crate) root_key: NoteNumber,
    pub(crate) forced_key: Option<NoteNumber>,
    pub(crate) forced_velocity: Option<U7>,
    /// The merged modulators, each after the ones that feed it.
    pub(crate) modulators: Box<[Node]>,
}

impl Layer {
    /// Returns the sample's place in the file's list of samples.
    #[must_use]
    pub fn sample(&self) -> SampleIndex {
        self.sample
    }

    /// Returns the generator's amount from the zones alone, in the specification's unit.
    ///
    /// It is what the local instrument zone states, else its global zone, else the default, plus
    /// what the local preset zone states, else its global zone (§8.5, §9.4). It is not clamped to
    /// the legal range: that happens after modulators are added (§10.5).
    ///
    /// # Examples
    ///
    /// See [`Layer`] for an example.
    #[must_use]
    pub fn sum(&self, generator: ValueGenerator) -> i32 {
        self.sums[generator as usize]
    }

    /// Returns the value of `generator` for `note` played on `channel`.
    ///
    /// It is [`sum`](Self::sum), plus what each modulator of that destination gives, plus the
    /// channel's NRPN offset, moved into the legal range (§9.5.1, §10.5). A forced key or velocity
    /// replaces the note's. For a time that [`is_instant`](Self::is_instant) marks, there is no
    /// time, whatever this returns.
    ///
    /// # How a modulator adds up
    ///
    /// A modulator gives `transform(amount * map(source) * map(amount source))` (§9.5.1). `map`
    /// turns what was read into 0 to 1 (or -1 to 1) along a curve, as follows:
    ///
    /// - **Linear** (§8.2.4, §9.5.3): a value `v` of 0 to 127 maps to `v / 128`, or
    ///   `(127 - v) / 128` when falling. Bipolar, it maps to `v / 64 - 1`, or its negation, so the
    ///   centre is 0 either way. A 14-bit value does the same on 16383 and 16384ths.
    /// - **Concave and convex**: the equation of §8.2.4 as printed does not run from 0 to 1. The
    ///   glossary gives the concave shape as that of the squared amplitude, and §8.4.1 its full
    ///   scale as 96 dB. So concave is `min(1, -(40 / 96) * log10(1 - p))` and convex is
    ///   `1 - concave(1 - p)`, with `p = v / 127`, or `(127 - v) / 127` when falling. Bipolar, each
    ///   is the sign of `v / 64 - 1` times the curve of its magnitude.
    /// - **Switch**: 1 from the middle of the travel up (64, or 8192), else 0, or -1 bipolar.
    /// - **No controller** is 1, whatever its direction, polarity and type (§8.2.1).
    /// - **A source of type above 3** is unknown. §8.2.4 also calls bit 11 reserved, which would
    ///   outlaw the convex and switch types it defines.
    /// - **Link**: the sum of the outputs linked to the modulator is its source's value as it is,
    ///   with no direction, polarity or type applied (§9.5.4).
    ///
    /// Among the default modulators (§8.4), the source word printed for controller 7 names
    /// controller 2 and is read as controller 7. The destination printed for controller 10 is
    /// initial attenuation and is read as pan. Its amount of 1000 is as printed.
    ///
    /// # The NRPN offset
    ///
    /// It is one unit of the generator per step of data entry from 2000H (§9.6.3). Where a range is
    /// wider than 8192 units, §9.6.3 halves the range that NRPN controls until it is not; this is
    /// read as the largest offset either way. `scaleTuning`, which is not a real-time parameter
    /// (§8.1.3), takes none.
    ///
    /// # Examples
    ///
    /// See [`Layer`] for an example.
    #[must_use]
    pub fn value(
        &self,
        generator: ValueGenerator,
        note: NoteSources,
        channel: &impl ChannelInputs,
    ) -> f64 {
        self.values(note, channel)[generator as usize]
    }

    /// [`value`](Self::value) of every generator, by operator.
    pub(crate) fn values(
        &self,
        note: NoteSources,
        channel: &impl ChannelInputs,
    ) -> [f64; GENERATORS] {
        let note = NoteSources {
            key: self.forced_key.unwrap_or(note.key),
            velocity: self.forced_velocity.unwrap_or(note.velocity),
            pressure: note.pressure,
        };
        let mut values = self.sums.map(f64::from);
        modulator::evaluate(&self.modulators, note, channel, &mut values);
        for &generator in ValueGenerator::ALL {
            let (low, high) = generator.range().into_inner();
            let value = &mut values[generator as usize];
            if generator != ValueGenerator::ScaleTuning {
                // A range is at most 28000 units wide, and its halves fit an `i32`.
                let width = i32::from(high) - i32::from(low);
                let reach = soundfont_nrpn::control_range(width.unsigned_abs()) as i32;
                let offset = i32::from(channel.nrpn_offset(generator));
                *value += f64::from(offset.clamp(-reach, reach));
            }
            *value = value.clamp(f64::from(low), f64::from(high));
        }
        values
    }

    /// Returns whether the instrument level states -32768 for the time `generator`, meaning no time
    /// at all.
    ///
    /// A delay or hold then does not happen, and an attack is instant. §8.1.2 gives -32768 this
    /// meaning for the delays, holds and attacks of the envelopes and the delays of the LFOs; this
    /// is `false` for every other generator.
    ///
    /// It is read at the instrument level only, where amounts are absolute: no time stays no time
    /// whatever a preset adds to it. A preset zone's -32768 is a relative amount like any other.
    ///
    /// # Examples
    ///
    /// See [`Layer`] for an example.
    #[must_use]
    pub fn is_instant(&self, generator: ValueGenerator) -> bool {
        self.instant & (1 << generator as u64) != 0
    }

    /// Returns which points of the sample play and how they loop, counted from the header's start.
    ///
    /// These are the header's points moved by the address offsets, and the loop `sampleModes` gives
    /// (§8.1.2).
    ///
    /// The end is the point past the last one played, as §7.10 defines `dwEnd`; `endAddrsOffset`
    /// moves that point. (The example in §8.1.2 reads as if the end were played; the header's
    /// definition is followed.) A start or end that an offset takes out of the sample moves to its
    /// nearest edge, the edges being the header's start and the 46th point past its end (§10.5).
    ///
    /// The loop plays when its points, as the offsets leave them, lie within what plays, start
    /// first and at least one point long; otherwise the sample plays unlooped (§10.4). A loop point
    /// is not moved to an edge, which would make a loop the bank does not state. The smaller
    /// lengths §7.10 lets hardware refuse are played.
    #[must_use]
    pub fn layout(&self) -> SampleLayout {
        self.layout
    }

    /// Returns the rate the points were taken at.
    #[must_use]
    pub fn sample_rate(&self) -> SampleRate {
        self.sample_rate
    }

    /// Returns the sample header's pitch correction.
    #[must_use]
    pub fn correction(&self) -> Cents {
        self.correction
    }

    /// Returns the key at which the sample sounds at its own pitch.
    ///
    /// It is `overridingRootKey`, else the header's original key.
    #[must_use]
    pub fn root_key(&self) -> NoteNumber {
        self.root_key
    }

    /// Returns the key every note of this layer is taken to have (`keynum`), if any.
    #[must_use]
    pub fn forced_key(&self) -> Option<NoteNumber> {
        self.forced_key
    }

    /// Returns the velocity every note of this layer is taken to have (`velocity`), if any.
    #[must_use]
    pub fn forced_velocity(&self) -> Option<U7> {
        self.forced_velocity
    }
}
