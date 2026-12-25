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

/// What a modulator may read of its note (§8.2.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct NoteSources {
    /// The key of the note-on.
    pub key: NoteNumber,
    /// The velocity of the note-on.
    pub velocity: U7,
    /// The note's polyphonic key pressure.
    pub pressure: U7,
}

/// One sample of a [`Region`](crate::Region), with the generators of its preset and instrument
/// zones laid over each other (§9.4).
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
    /// The sample's header in the model the bank was made from.
    #[must_use]
    pub fn sample(&self) -> SampleIndex {
        self.sample
    }

    /// The generator's amount for this layer, in the specification's unit for it: what the local
    /// instrument zone states, else its global zone, else the default, plus what the local preset
    /// zone states, else its global zone (§8.5, §9.4). It is not clamped to the generator's
    /// range: that is done after modulators are added (§10.5).
    #[must_use]
    pub fn sum(&self, generator: ValueGenerator) -> i32 {
        self.sums[generator as usize]
    }

    /// The value of `generator` for `note` on `channel`: [`sum`](Self::sum), plus what each
    /// modulator of that destination gives, plus the channel's NRPN offset, then moved into the
    /// generator's range (§9.5.1, §10.5). A forced key or velocity replaces the note's.
    ///
    /// A modulator gives `transform(amount * map(source) * map(amount source))` (§9.5.1). These
    /// are the readings behind it.
    ///
    /// - **Linear** (§8.2.4, §9.5.3): a value `v` of 0 to 127 maps to `v / 128`, falling to
    ///   `(127 - v) / 128`; bipolar, to `v / 64 - 1`, falling to its negation, so the centre is 0
    ///   either way. A 14-bit value does the same on 16383 and 16384ths.
    /// - **Concave and convex**: §8.2.4's equation as printed does not run from 0 to 1. The
    ///   glossary gives the concave shape as that of the squared amplitude, and §8.4.1 its full
    ///   scale as 96 dB, so concave is `min(1, -(40 / 96) * log10(1 - p))` and convex is
    ///   `1 - concave(1 - p)`, with `p = v / 127`, falling `(127 - v) / 127`. Bipolar, each is the
    ///   sign of `v / 64 - 1` times the curve of its magnitude.
    /// - **Switch**: 1 from the middle of the travel up (64, or 8192), else 0, or -1 bipolar.
    /// - **No controller** is 1, whatever its direction, polarity and type (§8.2.1).
    /// - **A source of type above 3** is unknown; §8.2.4 also calls bit 11 reserved, which
    ///   would outlaw the convex and switch types it defines.
    /// - **Link**: the sum of the outputs linked to the modulator is its source's value as it
    ///   is, with no direction, polarity or type applied (§9.5.4).
    ///
    /// Among the default modulators (§8.4), the source word printed for controller 7 names
    /// controller 2 and is read as controller 7; the destination printed for controller 10 is
    /// initial attenuation and is read as pan; its amount of 1000 is as printed.
    ///
    /// The NRPN offset is one unit of the generator a step of data entry from 2000H (§9.6.3).
    /// Where a range is wider than 8192 units, §9.6.3 halves the range NRPN controls until it
    /// is not: this is read as the largest offset either way. `scaleTuning`, which is not a
    /// real-time parameter (§8.1.3), takes none.
    ///
    /// A time that [`is_instant`](Self::is_instant) marks is no time, whatever this answers.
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

    /// Whether the instrument level states -32768 for the time `generator`, which means no time
    /// at all: a delay or a hold that does not happen, or an instantaneous attack (§8.1.2).
    ///
    /// §8.1.2 gives -32768 this meaning for the delays, holds and attacks of the envelopes and
    /// the delays of the LFOs. It is read at the instrument level only, where amounts are
    /// absolute: no time stays no time whatever a preset multiplies it by. A preset zone's
    /// -32768 is a relative amount like any other. This is false for every other generator.
    #[must_use]
    pub fn is_instant(&self, generator: ValueGenerator) -> bool {
        self.instant & (1 << generator as u64) != 0
    }

    /// What of the sample plays and how, in points from the sample header's start: the header's
    /// points moved by the address offsets, and the loop `sampleModes` gives (§8.1.2).
    ///
    /// The end is the point past the last one played, as §7.10 defines `dwEnd`; `endAddrsOffset`
    /// moves that point. (The example in §8.1.2 reads as if the end were played; the header's
    /// definition is followed.) A start or end that an offset takes out of the sample is moved
    /// to its nearest edge, the edges being the header's start and the 46th point past its end
    /// (§10.5). The loop plays when its points, as the offsets leave them, lie within what
    /// plays, start first and at least one point long; otherwise the sample plays unlooped
    /// (§10.4). A loop point is not moved to an edge, which would make a loop the bank does not
    /// state. The smaller lengths §7.10 lets hardware refuse are played.
    #[must_use]
    pub fn layout(&self) -> SampleLayout {
        self.layout
    }

    /// The rate the points were taken at.
    #[must_use]
    pub fn sample_rate(&self) -> SampleRate {
        self.sample_rate
    }

    /// The sample header's pitch correction.
    #[must_use]
    pub fn correction(&self) -> Cents {
        self.correction
    }

    /// The key at which the sample sounds at its own pitch: `overridingRootKey`, else the
    /// header's original key.
    #[must_use]
    pub fn root_key(&self) -> NoteNumber {
        self.root_key
    }

    /// The key every note of this layer is taken to have (`keynum`).
    #[must_use]
    pub fn forced_key(&self) -> Option<NoteNumber> {
        self.forced_key
    }

    /// The velocity every note of this layer is taken to have (`velocity`).
    #[must_use]
    pub fn forced_velocity(&self) -> Option<U7> {
        self.forced_velocity
    }
}
