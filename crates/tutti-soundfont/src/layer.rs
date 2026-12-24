//! One sample with everything its zones say about it.

use core::ops::Range;
use tutti_dsp_sample::SampleLayout;
use tutti_midi1::U7;
use tutti_midi1::channel_voice::NoteNumber;
use tutti_soundfont_file::{SampleIndex, ValueGenerator};
use tutti_units::{Cents, SampleRate};

/// One past the highest value generator's operator.
pub(crate) const GENERATORS: usize = ValueGenerator::ScaleTuning as usize + 1;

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
    pub(crate) rate: SampleRate,
    pub(crate) correction: Cents,
    pub(crate) root_key: NoteNumber,
    pub(crate) forced_key: Option<NoteNumber>,
    pub(crate) forced_velocity: Option<U7>,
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
        self.rate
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
