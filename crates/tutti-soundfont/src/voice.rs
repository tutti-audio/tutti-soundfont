//! One note sounding one region (§9.1).

use crate::bank::{Bank, RegionId, Source};
use crate::channel::ChannelInputs;
use crate::layer::{GENERATORS, Layer, NoteSources};
use crate::pool::SamplePoints;
use tutti_buffers::{Float, Planes, PlanesMut};
use tutti_dsp_interpolation::{Decades, Law, Modulation, Offset};
use tutti_dsp_oscillator::{Lfo, LfoWave};
#[cfg(feature = "std")]
use tutti_dsp_paging::PageSample;
use tutti_dsp_paging::{LateFade, SampleId, Window};
use tutti_dsp_sample::{Interpolation, LoopMode, ReadRate, ReaderState, SamplePoint, SampleReader};
use tutti_dsp_section::{Svf, SvfCoefficients, SvfParts, SvfState, prewarp_clamped};
use tutti_dsp_spatial::{PanLaw, pan_gains};
use tutti_dsp_synthesis::{Envelope, EnvelopeCurve, EnvelopeDesign, EnvelopeStage, EnvelopeStages};
use tutti_midi1::U7;
use tutti_midi1::channel_voice::NoteNumber;
use tutti_soundfont_file::ValueGenerator as G;
use tutti_units::{
    Amplitude, Bipolar, Cents, Db, Hz, Normalized, Pan, ReadPosition, SampleRate, Samples, Seconds,
};
#[cfg(feature = "std")]
use {crate::pool::Spans, crate::streamed::Frames};

/// The frames between two looks at the controls, counted from the start of the note.
const PERIOD: usize = 64;

/// Dry, reverb send and chorus send, left and right each.
const PLANES: usize = 6;

/// How long a damped note takes to fall its whole range (§8.1.2, generator 57, gives no figure).
const DAMP: Seconds = Seconds::new(0.006);

/// The fall of the volume envelope: 100 dB over the decay or release time (§8.1.2, generators 36
/// and 38).
const FALL: EnvelopeCurve = EnvelopeCurve::db_linear(Db::new(100.0)).unwrap();

/// The modulation envelope's attack: convex, its level linear in amplitude on a 96 dB scale
/// (§8.1.2, generator 26, and §9.1.7).
const CONVEX_ATTACK: Law = Law::Logarithmic(Decades::new(96.0 / 20.0).unwrap());

/// Where a voice reads a sample of a streamed bank, for whoever loads the pages it reads next.
///
/// See `Bank::upcoming`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Playhead {
    /// The sample.
    pub sample: SampleId,
    /// The reader, as plain data.
    pub reader: ReaderState,
    /// The rate it reads at now, in points of the sample for one frame of the output.
    pub rate: ReadRate,
}

/// What a [`Voice`] is made for.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VoiceSettings {
    /// The rate of the frames it renders.
    pub sample_rate: SampleRate,
}

/// A pitch that a note slides from, as portamento does.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Glide {
    /// Where it starts, from the pitch it arrives at.
    pub from: Cents,
    /// How long it takes, at a constant rate.
    pub time: Seconds,
}

/// A note-on: which region to play, and how the key was struck.
///
/// See [the crate's quick start](crate#quick-start) for an example.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Strike {
    /// The region to sound, of the bank the voice starts on.
    pub region: RegionId,
    /// The key of the note-on.
    pub key: NoteNumber,
    /// The velocity of the note-on.
    pub velocity: U7,
    /// What the note's tuning adds to its pitch (MIDI Tuning).
    pub offset: Cents,
    /// The pitch it arrives from, if it glides.
    pub glide: Option<Glide>,
}

/// What you add to a note, beside what the bank and the channel's controllers say.
///
/// The default adds nothing. The last four fields are added to a generator's value for the note,
/// after its modulators, and the sum stays in the generator's range (§10.5). The NRPN reach of
/// §9.6.3 does not limit them.
///
/// # Examples
///
/// Half as loud, with more reverb:
///
/// ```
/// use tutti_soundfont::Mix;
/// use tutti_units::{Amplitude, Normalized};
///
/// let mix = Mix {
///     gain: Amplitude::clamped(0.5),
///     reverb: Some(Normalized::clamped(0.8)),
///     ..Mix::default()
/// };
/// assert_eq!(mix.chorus, None); // the bank decides
/// ```
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Mix {
    /// A gain over the bank's.
    pub gain: Amplitude,
    /// What moves the bank's position, -1 to 1 being from the middle to either end.
    pub pan: Bipolar,
    /// The reverb send in place of the bank's.
    pub reverb: Option<Normalized>,
    /// The chorus send in place of the bank's.
    pub chorus: Option<Normalized>,
    /// A time added to the delay before vibrato starts, in frames at the voice's rate (§8.1.2,
    /// generator 23).
    ///
    /// It is a time, not a timecent offset that scales the region's delay, so a region with none
    /// gets the same delay. The sum is not kept in the generator's range.
    ///
    /// The delay counts from the start of the note, and is read with the other controls every 64
    /// frames. While the vibrato has not started, a change moves the start: to the new sum, or, if
    /// that has already passed, the LFO goes on from the next read as one that had that delay all
    /// along, so the pitch may step. Once the vibrato has started, a change does nothing to the
    /// note, and a note with no delay has started at its first frame.
    pub vibrato_delay: Samples,
    /// Added to the filter's cutoff, `initialFilterFc` (§8.1.2, generator 8).
    pub cutoff: Cents,
    /// Added to how far the vibrato LFO moves the pitch, `vibLfoToPitch` (generator 6).
    pub vibrato: Cents,
    /// Added to how far the modulation LFO moves the cutoff, `modLfoToFilterFc` (generator 10).
    pub filter_sweep: Cents,
    /// Added to how far the modulation LFO moves the volume, `modLfoToVolume` (generator 13).
    pub tremolo: Db,
}

impl Default for Mix {
    /// Nothing added.
    fn default() -> Self {
        Self {
            gain: Amplitude::clamped(1.0),
            pan: Bipolar::NEUTRAL,
            reverb: None,
            chorus: None,
            vibrato_delay: Samples::ZERO,
            cutoff: Cents::new(0.0),
            vibrato: Cents::new(0.0),
            filter_sweep: Cents::new(0.0),
            tremolo: Db::new(0.0),
        }
    }
}

/// Where a voice adds its sound: the dry signal and its sends to reverb and chorus, left then
/// right.
///
/// As many frames are rendered as the shortest has. See [the crate's quick
/// start](crate#quick-start) for an example.
#[derive(Debug)]
pub struct Outputs<'a, F> {
    /// The dry signal.
    pub dry: [&'a mut [F]; 2],
    /// The reverb send.
    pub reverb: [&'a mut [F]; 2],
    /// The chorus send.
    pub chorus: [&'a mut [F]; 2],
}

/// What of the note is under way.
#[derive(Debug, Clone, Copy)]
struct Note {
    region: RegionId,
    sources: NoteSources,
    offset: Cents,
    /// Cents from the arrival pitch at the start, and the frames to get there.
    glide: (f64, f64),
    glided: u64,
    released: bool,
    damped: bool,
}

/// An LFO of §9.1.6 and what it was made from.
#[derive(Debug, Clone)]
struct Wave {
    lfo: Lfo,
    delay: f64,
    rate: f64,
    elapsed: u64,
}

impl Wave {
    fn new(delay: f64, rate: f64, output: SampleRate) -> Self {
        let lfo =
            Lfo::new(LfoWave::Triangle, Hz::new(rate), output).with_delay(Seconds::new(delay));
        Self {
            lfo,
            delay,
            rate,
            elapsed: 0,
        }
    }

    fn set(&mut self, delay: f64, rate: f64, output: SampleRate) {
        // A delay that is changed while it runs counts from the start of the note. At the first
        // frame nothing has run, whatever the delay was.
        let waiting = self.elapsed == 0 || (self.elapsed as f64) < self.delay * output.get();
        if delay != self.delay && waiting {
            let elapsed = self.elapsed;
            *self = Self::new(delay, rate, output);
            self.advance(elapsed as usize);
        } else if rate != self.rate {
            self.rate = rate;
            self.lfo.retarget(Hz::new(rate), output);
        }
    }

    fn advance(&mut self, frames: usize) {
        self.elapsed += frames as u64;
        self.lfo.advance(Samples::new(frames));
    }

    fn value(&self) -> f64 {
        self.lfo.value().get()
    }
}

/// One layer of the region, sounding.
#[derive(Debug, Clone)]
struct Part {
    reader: SampleReader,
    volume: Envelope,
    modulation: Envelope,
    swell: Wave,
    vibrato: Wave,
    state: SvfState<f64>,
    filter: SvfCoefficients<f64>,
    bypass: bool,
    speed: ReadRate,
    /// The gain before the pan and the envelope.
    gain: f64,
    gains: [f64; PLANES],
    steps: [f64; PLANES],
    /// Nothing more of it sounds. It is kept, since the right sample's gives the pitch of a
    /// pair whose left may sound on.
    ended: bool,
    /// The sample it reads, where that is not all in memory.
    paged: Option<SampleId>,
    late: LateFade<1>,
}

/// The values of a layer's generators, and which of its times take none.
#[derive(Clone, Copy)]
struct Values {
    of: [f64; GENERATORS],
    instant: [bool; GENERATORS],
}

impl Values {
    fn new(layer: &Layer, note: NoteSources, channel: &impl ChannelInputs) -> Self {
        let mut instant = [false; GENERATORS];
        for &generator in G::ALL {
            instant[generator as usize] = layer.is_instant(generator);
        }
        Self {
            of: layer.values(note, channel),
            instant,
        }
    }

    fn get(&self, generator: G) -> f64 {
        self.of[generator as usize]
    }

    /// `generator` with `amount`, in its units, added, within its range.
    fn moved(&self, generator: G, amount: f64) -> f64 {
        let (low, high) = generator.range().into_inner();
        (self.get(generator) + amount).clamp(f64::from(low), f64::from(high))
    }

    /// The time `generator` states, with `scaled` timecents added (§9.3).
    fn seconds(&self, generator: G, scaled: f64) -> Seconds {
        if self.instant[generator as usize] {
            Seconds::new(0.0)
        } else {
            Seconds::new(ratio(self.get(generator) + scaled))
        }
    }

    /// The gain in centibels with the modulation LFO at `swell`: down by the attenuation and by
    /// half the resonance (§9.1.3), up by the tremolo, which `added` centibels deepen.
    fn level(&self, swell: f64, added: f64) -> f64 {
        -self.get(G::InitialAttenuation) - self.get(G::InitialFilterQ) / 2.0
            + self.moved(G::ModLfoToVolume, added) * swell
    }

    /// The volume envelope (§8.1.2, generators 33 to 40).
    fn volume(&self, key: NoteNumber, rate: SampleRate, damped: bool) -> EnvelopeDesign {
        let below = 60.0 - f64::from(u8::from(key));
        let sustain = self.get(G::SustainVolEnv);
        // 100 dB down is the end of the fall, and silence.
        let sustain = if sustain >= 1000.0 {
            0.0
        } else {
            amplitude(-sustain)
        };
        let stages = EnvelopeStages::new(
            self.seconds(G::AttackVolEnv, 0.0),
            self.seconds(G::DecayVolEnv, below * self.get(G::KeynumToVolEnvDecay)),
            Normalized::clamped(sustain),
            self.seconds(G::ReleaseVolEnv, 0.0),
        )
        .with_delay(self.seconds(G::DelayVolEnv, 0.0))
        .with_hold(self.seconds(G::HoldVolEnv, below * self.get(G::KeynumToVolEnvHold)))
        .with_decay_curve(FALL)
        .with_release_curve(FALL);
        damp(EnvelopeDesign::new(&stages, rate), damped)
    }

    /// The modulation envelope (§8.1.2, generators 25 to 32).
    fn modulation(&self, key: NoteNumber, rate: SampleRate) -> EnvelopeDesign {
        let below = 60.0 - f64::from(u8::from(key));
        let stages = EnvelopeStages::new(
            self.seconds(G::AttackModEnv, 0.0),
            self.seconds(G::DecayModEnv, below * self.get(G::KeynumToModEnvDecay)),
            Normalized::clamped(1.0 - self.get(G::SustainModEnv) / 1000.0),
            self.seconds(G::ReleaseModEnv, 0.0),
        )
        .with_delay(self.seconds(G::DelayModEnv, 0.0))
        .with_hold(self.seconds(G::HoldModEnv, below * self.get(G::KeynumToModEnvHold)))
        .with_attack_curve(CONVEX_ATTACK);
        EnvelopeDesign::new(&stages, rate)
    }

    /// The modulation and vibrato LFOs' delays in seconds and rates in hertz (§8.1.2, generators
    /// 21 to 24).
    fn waves(&self) -> [(f64, f64); 2] {
        [
            (G::DelayModLfo, G::FreqModLfo),
            (G::DelayVibLfo, G::FreqVibLfo),
        ]
        .map(|(delay, rate)| (self.seconds(delay, 0.0).get(), hertz(self.get(rate))))
    }
}

fn damp(design: EnvelopeDesign, damped: bool) -> EnvelopeDesign {
    if damped {
        design.with_release_within(DAMP)
    } else {
        design
    }
}

/// `2^(cents / 1200)`, which is also the seconds of a time in timecents (§9.3).
fn ratio(cents: f64) -> f64 {
    Cents::new(cents).to_pitch_ratio()
}

/// A frequency in absolute cents (§9.3), 6900 of which is 440 Hz.
fn hertz(cents: f64) -> f64 {
    440.0 * ratio(cents - 6900.0)
}

/// The amplitude of a gain in centibels (§9.3).
fn amplitude(centibels: f64) -> f64 {
    Db::new(centibels / 10.0).to_amplitude().get()
}

/// One note sounding one [`Region`](crate::Region) of a [`Bank`] (§9.1).
///
/// Start it with [`start`](Self::start), ask for audio with [`render`](Self::render), and let the
/// key go with [`release`](Self::release). One voice can be started again and again. Creating a
/// voice and playing it allocate nothing.
///
/// # Examples
///
/// A note sounds while the key is down, then fades:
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
/// # use tutti_soundfont::{Mix, Outputs, Strike, Voice, VoiceSettings, Window};
/// let mut voice = Voice::new(VoiceSettings { sample_rate: SampleRate::HZ_48000 });
/// let strike = Strike { region, key, velocity, offset: Cents::new(0.0), glide: None };
/// voice.start(&bank, strike, &channel);
/// # // Renders 512 frames and returns the dry left ones.
/// # let render = |voice: &mut Voice| {
/// #     let mut planes = [[0.0f32; 512]; 6];
/// #     let [a, b, c, d, e, f] = &mut planes;
/// #     let out = Outputs { dry: [a, b], reverb: [c, d], chorus: [e, f] };
/// #     let window = Window::new();
/// #     voice.render(&bank, [&window; 2], &channel, Cents::new(0.0), Mix::default(), out);
/// #     planes[0]
/// # };
/// assert!(render(&mut voice).iter().any(|&x| x != 0.0));
/// assert!(!voice.is_ended()); // the loop goes on
///
/// voice.release();
/// render(&mut voice); // the release is about 1 ms here
/// assert!(voice.is_ended());
/// assert_eq!(voice.level().get(), 0.0);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
///
/// # What a voice does
///
/// Each layer reads its sample, filters it (§9.1.3), shapes it with the volume envelope (how
/// loudness rises and falls) and the gain (§9.1.4), and places it left to right (§9.1.5).
///
/// The controls are read every 64 frames from the start of the note: modulators, the modulation
/// envelope, the LFOs, pitch, filter and gains. The gains glide to their new values over the next 64.
/// The sample, volume envelope and filter run at every frame. So the output does not depend on how you
/// cut it into calls of `render`.
///
/// A voice whose volume envelope is down at a silent sustain has not ended. Sustain (§8.1.2,
/// generator 37) is a real-time parameter (§8.1.3), so a modulator or an NRPN may raise it and the
/// note is heard again. Its [`level`](Self::level) is 0 meanwhile, and a host short of voices takes
/// it first.
///
/// # Late pages
///
/// A sample of a streamed bank is read from what the bank has in memory, else through the
/// [`Window`] of its layer. A frame in neither is *late*: the layer slides to silence over 64
/// frames and fades back in over 64 once the data is there ([`LateFade`]), and
/// [`missing`](Self::missing) counts it. The note goes on, and ends when it would have.
///
/// # Readings of the specification
///
/// - The sample is read with a cubic Hermite interpolation; §9.7 asks only for a reading that
///   approximates the model.
/// - Absolute cents are reckoned from 440 Hz at 6900, which puts 0 at 8.1758 Hz; the specification
///   rounds that to 8.176 (§9.3).
/// - The filter's resonance is the height of its peak over its gain at DC (§9.1.3), not its gain at
///   the cutoff (§8.1.2, generator 8), and the DC gain is half of it below full. With no resonance
///   and a cutoff of 13500 cents or more the signal is not filtered (§8.1.2, generators 8 and 9).
/// - A volume sustain of 100 dB or more is silence.
/// - The LFOs' and envelope's amounts move the cutoff from the generator's value after that is
///   clamped, and may take it past the generator's range.
/// - The specification says nothing of legato or portamento onto a releasing note:
///   [`resume`](Self::resume) reads it as an attack from the level the note has reached.
/// - A damper pedal pressed after the key is up catches a note by the volume envelope:
///   [`recapture`](Self::recapture) states what follows.
/// - A linked pair takes its pitch, both sample and generators, from its right sample (§7.10).
/// - Exclusive classes are yours to apply, with [`Region::exclusive_class`] and
///   [`damp`](Self::damp) (§8.1.2, generator 57).
///
/// [`Region::exclusive_class`]: crate::Region::exclusive_class
#[derive(Debug, Clone)]
pub struct Voice {
    sample_rate: SampleRate,
    note: Option<Note>,
    parts: [Option<Part>; 2],
    /// Frames into the control period.
    frame: usize,
    /// No gain has been set, so the next is taken at once.
    fresh: bool,
    /// The frames that were late, of every note.
    missing: usize,
}

impl Voice {
    /// Creates a voice that sounds nothing.
    ///
    /// See [`Voice`] for an example.
    #[must_use]
    pub fn new(settings: VoiceSettings) -> Self {
        Self {
            sample_rate: settings.sample_rate,
            note: None,
            parts: [None, None],
            frame: 0,
            fresh: true,
            missing: 0,
        }
    }

    /// Starts `strike` on `bank`, in place of whatever sounded.
    ///
    /// `strike.region` must come from `bank`. Only its number is looked up, so a region of another
    /// bank plays this bank's region of that number, or nothing if there is none.
    ///
    /// # Examples
    ///
    /// See [`Voice`] for an example.
    pub fn start(&mut self, bank: &Bank, strike: Strike, channel: &impl ChannelInputs) {
        let note = Note {
            region: strike.region,
            sources: NoteSources {
                key: strike.key,
                velocity: strike.velocity,
                pressure: U7::MIN,
            },
            offset: strike.offset,
            glide: self.glide(strike.glide),
            glided: 0,
            released: false,
            damped: false,
        };
        self.note = Some(note);
        self.parts = [None, None];
        self.frame = 0;
        self.fresh = true;
        let Some(region) = bank.region_id(strike.region.into()) else {
            return;
        };
        let rate = self.sample_rate;
        for (part, layer) in self.parts.iter_mut().zip(bank.region(region).layers()) {
            let values = Values::new(layer, note.sources, channel);
            let key = layer.forced_key().unwrap_or(strike.key);
            let mut volume = Envelope::new(values.volume(key, rate, false));
            volume.start(values.volume(key, rate, false));
            let mut modulation = Envelope::new(values.modulation(key, rate));
            modulation.start(values.modulation(key, rate));
            let [swell, vibrato] = values
                .waves()
                .map(|(delay, frequency)| Wave::new(delay, frequency, rate));
            *part = Some(Part {
                reader: SampleReader::new(layer.layout()),
                volume,
                modulation,
                swell,
                vibrato,
                state: SvfState::default(),
                filter: SvfCoefficients::IDENTITY,
                bypass: true,
                speed: ReadRate::NEUTRAL,
                gain: amplitude(values.level(0.0, 0.0)),
                gains: [0.0; PLANES],
                steps: [0.0; PLANES],
                ended: false,
                paged: match bank.source(layer) {
                    Source::Points(_) => None,
                    #[cfg(feature = "std")]
                    Source::Paged(sample, _) => Some(sample),
                },
                late: LateFade::default(),
            });
        }
    }

    /// Changes the sounding note to another key, as playing legato does.
    ///
    /// The envelopes and samples run on, and the pitch and modulators follow the new key and
    /// velocity. The region stays. A glide slides there.
    ///
    /// # Examples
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
    /// # use tutti_soundfont::{Mix, Outputs, Strike, Voice, VoiceSettings, Window};
    /// let mut voice = Voice::new(VoiceSettings { sample_rate: SampleRate::HZ_48000 });
    /// let strike = Strike { region, key, velocity, offset: Cents::new(0.0), glide: None };
    /// voice.start(&bank, strike, &channel);
    /// # // Renders 512 frames and returns the dry left ones.
    /// # let render = |voice: &mut Voice| {
    /// #     let mut planes = [[0.0f32; 512]; 6];
    /// #     let [a, b, c, d, e, f] = &mut planes;
    /// #     let out = Outputs { dry: [a, b], reverb: [c, d], chorus: [e, f] };
    /// #     let window = Window::new();
    /// #     voice.render(&bank, [&window; 2], &channel, Cents::new(0.0), Mix::default(), out);
    /// #     planes[0]
    /// # };
    /// # use tutti_soundfont::Glide;
    /// # use tutti_units::Seconds;
    /// render(&mut voice);
    /// // Up an octave, sliding from the old pitch over 50 ms.
    /// let glide = Glide { from: Cents::new(-1200.0), time: Seconds::new(0.05) };
    /// let octave = NoteNumber::new(72).unwrap();
    /// voice.retarget(octave, velocity, Cents::new(0.0), Some(glide));
    /// assert!(!voice.is_ended());
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn retarget(&mut self, key: NoteNumber, velocity: U7, offset: Cents, glide: Option<Glide>) {
        let glide = self.glide(glide);
        if let Some(note) = &mut self.note {
            note.sources.key = key;
            note.sources.velocity = velocity;
            note.offset = offset;
            note.glide = glide;
            note.glided = 0;
        }
    }

    /// [`retarget`](Self::retarget), but also brings a releasing note back.
    ///
    /// Use it for legato or portamento onto a note whose key is already up. Both envelopes attack
    /// from the levels they are at, so the level does not step, then go through hold and decay to
    /// sustain; the LFOs run on. A note that is not released is only retargeted, and a
    /// [damped](Self::damp) one goes on ending. A layer that [`recapture`](Self::recapture) caught
    /// is not releasing, and goes on as it is.
    ///
    /// A loop until release goes round again if the release has not yet carried its sample past the
    /// loop's end; one already past it plays out.
    ///
    /// # Examples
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
    /// # use tutti_soundfont::{Mix, Outputs, Strike, Voice, VoiceSettings, Window};
    /// let mut voice = Voice::new(VoiceSettings { sample_rate: SampleRate::HZ_48000 });
    /// let strike = Strike { region, key, velocity, offset: Cents::new(0.0), glide: None };
    /// voice.start(&bank, strike, &channel);
    /// # // Renders 512 frames and returns the dry left ones.
    /// # let render = |voice: &mut Voice| {
    /// #     let mut planes = [[0.0f32; 512]; 6];
    /// #     let [a, b, c, d, e, f] = &mut planes;
    /// #     let out = Outputs { dry: [a, b], reverb: [c, d], chorus: [e, f] };
    /// #     let window = Window::new();
    /// #     voice.render(&bank, [&window; 2], &channel, Cents::new(0.0), Mix::default(), out);
    /// #     planes[0]
    /// # };
    /// render(&mut voice);
    /// voice.release();
    /// voice.resume(key, velocity, Cents::new(0.0), None);
    /// render(&mut voice);
    /// assert!(!voice.is_ended()); // sounding again
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn resume(&mut self, key: NoteNumber, velocity: U7, offset: Cents, glide: Option<Glide>) {
        self.retarget(key, velocity, offset, glide);
        let Some(note) = &mut self.note else {
            return;
        };
        if note.damped {
            return;
        }
        let released = core::mem::replace(&mut note.released, false);
        for part in self.parts.iter_mut().flatten().filter(|part| !part.ended) {
            // A layer that `recapture` did not catch is releasing though the note is not.
            if released || part.volume.stage() == EnvelopeStage::Release {
                part.volume.retrigger();
                part.modulation.retrigger();
                part.loop_again();
            }
        }
    }

    /// Catches a releasing note again, as a damper pedal pressed after the key is up does on a
    /// piano (General MIDI 2, section 3.3.7).
    ///
    /// You decide which notes the pedal reaches. It allocates nothing.
    ///
    /// A layer is caught when its volume envelope is in its release and above its sustain level.
    /// The envelope then decays from there, at its decay's rate, to the sustain level and stays
    /// until the next [`release`](Self::release); the level does not jump. A layer at or below its
    /// sustain level falls on. So a note released from its sustain, as an organ's is, is not
    /// caught, and one whose sustain is silence, as a piano's is, is. A note that is not released,
    /// has ended or is [damped](Self::damp) is left alone.
    ///
    /// # Readings of the specifications
    ///
    /// The SoundFont specification says nothing of a damper pressed late, and General MIDI 2 says
    /// nothing of the parts of a SoundFont voice. So:
    ///
    /// - **Modulation envelope** (SoundFont 2.04, sections 8.1.2, generators 25 to 32, and 9.1.7):
    ///   in a caught layer, General MIDI 2's rule applies to it with its own sustain level. Above
    ///   that level it decays to it; at or below it, it falls on, since only a new attack raises
    ///   it. With no `sustainModEnv` stated its sustain level is its peak, so it falls on. In a
    ///   layer that is not caught it falls on too.
    /// - **A loop until release** (`sampleModes` 3, section 8.1.2, generator 54, and section
    ///   9.1.2): a caught note is one the pedal keeps sounding, as a pedal down before the key is
    ///   up keeps it in its loop. So a caught layer's loop goes round again if the release has not
    ///   yet carried the sample past the loop's end; one already past it plays out to the sample's
    ///   end.
    /// - **A damped note** (section 8.1.2, generator 57): an exclusive class ends a note rather
    ///   than releasing its key, so the pedal does not catch it, nor any note that
    ///   [`damp`](Self::damp) ended.
    ///
    /// # Examples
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
    /// # use tutti_soundfont::{Mix, Outputs, Strike, Voice, VoiceSettings, Window};
    /// let mut voice = Voice::new(VoiceSettings { sample_rate: SampleRate::HZ_48000 });
    /// let strike = Strike { region, key, velocity, offset: Cents::new(0.0), glide: None };
    /// voice.start(&bank, strike, &channel);
    /// # // Renders 512 frames and returns the dry left ones.
    /// # let render = |voice: &mut Voice| {
    /// #     let mut planes = [[0.0f32; 512]; 6];
    /// #     let [a, b, c, d, e, f] = &mut planes;
    /// #     let out = Outputs { dry: [a, b], reverb: [c, d], chorus: [e, f] };
    /// #     let window = Window::new();
    /// #     voice.render(&bank, [&window; 2], &channel, Cents::new(0.0), Mix::default(), out);
    /// #     planes[0]
    /// # };
    /// voice.release();
    /// voice.recapture(); // the pedal goes down
    /// render(&mut voice);
    /// // This note's sustain is full, so it was released from its sustain and is not caught.
    /// assert!(voice.is_ended());
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn recapture(&mut self) {
        let Some(note) = &mut self.note else {
            return;
        };
        if note.damped {
            return;
        }
        for part in self.parts.iter_mut().flatten().filter(|part| !part.ended) {
            if part.volume.stage() != EnvelopeStage::Release {
                continue;
            }
            part.volume.recapture();
            if part.volume.stage() != EnvelopeStage::Release {
                part.modulation.recapture();
                part.loop_again();
                note.released = false;
            }
        }
    }

    /// Changes what the note's tuning adds to its pitch.
    ///
    /// # Examples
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
    /// # use tutti_soundfont::{Mix, Outputs, Strike, Voice, VoiceSettings, Window};
    /// let mut voice = Voice::new(VoiceSettings { sample_rate: SampleRate::HZ_48000 });
    /// let strike = Strike { region, key, velocity, offset: Cents::new(0.0), glide: None };
    /// voice.start(&bank, strike, &channel);
    /// # // Renders 512 frames and returns the dry left ones.
    /// # let render = |voice: &mut Voice| {
    /// #     let mut planes = [[0.0f32; 512]; 6];
    /// #     let [a, b, c, d, e, f] = &mut planes;
    /// #     let out = Outputs { dry: [a, b], reverb: [c, d], chorus: [e, f] };
    /// #     let window = Window::new();
    /// #     voice.render(&bank, [&window; 2], &channel, Cents::new(0.0), Mix::default(), out);
    /// #     planes[0]
    /// # };
    /// voice.tune(Cents::new(50.0)); // a quarter tone up
    /// assert!(render(&mut voice).iter().any(|&x| x != 0.0));
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn tune(&mut self, offset: Cents) {
        if let Some(note) = &mut self.note {
            note.offset = offset;
        }
    }

    /// Changes the note's polyphonic key pressure (how hard this one key is pressed).
    ///
    /// Modulators of the bank may read it.
    ///
    /// # Examples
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
    /// # use tutti_soundfont::{Mix, Outputs, Strike, Voice, VoiceSettings, Window};
    /// let mut voice = Voice::new(VoiceSettings { sample_rate: SampleRate::HZ_48000 });
    /// let strike = Strike { region, key, velocity, offset: Cents::new(0.0), glide: None };
    /// voice.start(&bank, strike, &channel);
    /// # // Renders 512 frames and returns the dry left ones.
    /// # let render = |voice: &mut Voice| {
    /// #     let mut planes = [[0.0f32; 512]; 6];
    /// #     let [a, b, c, d, e, f] = &mut planes;
    /// #     let out = Outputs { dry: [a, b], reverb: [c, d], chorus: [e, f] };
    /// #     let window = Window::new();
    /// #     voice.render(&bank, [&window; 2], &channel, Cents::new(0.0), Mix::default(), out);
    /// #     planes[0]
    /// # };
    /// voice.set_pressure(U7::new(100).unwrap());
    /// assert!(!voice.is_ended());
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn set_pressure(&mut self, pressure: U7) {
        if let Some(note) = &mut self.note {
            note.sources.pressure = pressure;
        }
    }

    /// Lets the key go: the envelopes go to their release and a loop until release ends (§9.1.2,
    /// §9.1.7).
    ///
    /// See [`Voice`] for an example.
    pub fn release(&mut self) {
        let Some(note) = &mut self.note else {
            return;
        };
        if core::mem::replace(&mut note.released, true) {
            return;
        }
        for part in self.parts.iter_mut().flatten() {
            part.volume.release();
            part.modulation.release();
            part.reader.release();
        }
    }

    /// Cuts the note off quickly, as another note of its exclusive class does (§8.1.2, generator
    /// 57).
    ///
    /// Its volume falls its whole range in 6 ms at most.
    ///
    /// # Examples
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
    /// # use tutti_soundfont::{Mix, Outputs, Strike, Voice, VoiceSettings, Window};
    /// let mut voice = Voice::new(VoiceSettings { sample_rate: SampleRate::HZ_48000 });
    /// let strike = Strike { region, key, velocity, offset: Cents::new(0.0), glide: None };
    /// voice.start(&bank, strike, &channel);
    /// # // Renders 512 frames and returns the dry left ones.
    /// # let render = |voice: &mut Voice| {
    /// #     let mut planes = [[0.0f32; 512]; 6];
    /// #     let [a, b, c, d, e, f] = &mut planes;
    /// #     let out = Outputs { dry: [a, b], reverb: [c, d], chorus: [e, f] };
    /// #     let window = Window::new();
    /// #     voice.render(&bank, [&window; 2], &channel, Cents::new(0.0), Mix::default(), out);
    /// #     planes[0]
    /// # };
    /// voice.damp();
    /// render(&mut voice); // 512 frames are 10.7 ms
    /// assert!(voice.is_ended());
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn damp(&mut self) {
        if let Some(note) = &mut self.note {
            note.damped = true;
        }
        for part in self.parts.iter_mut().flatten() {
            part.volume.release_within(DAMP);
        }
        self.release();
    }

    /// Returns whether nothing more will sound.
    #[must_use]
    pub fn is_ended(&self) -> bool {
        self.parts.iter().flatten().all(|part| part.ended)
    }

    /// Returns how loud the voice is now, before its sample: the envelope under the gain, of the
    /// loudest layer.
    ///
    /// A host that must take a voice for a new note takes the quietest.
    #[must_use]
    pub fn level(&self) -> Amplitude {
        let level = self
            .parts
            .iter()
            .flatten()
            .filter(|part| !part.ended)
            .map(|part| part.volume.level().get() * part.gain)
            .fold(0.0, f64::max);
        Amplitude::clamped(level)
    }

    /// Returns how many output frames, over all its notes, had a late sample frame replaced.
    #[must_use]
    pub fn missing(&self) -> Samples {
        Samples::new(self.missing)
    }

    /// Returns where each layer reads a sample of a streamed bank that is not all in memory, the
    /// left of a pair first.
    ///
    /// Nothing for a layer that has ended, and before the first frame of a note. See
    /// `Bank::upcoming`.
    #[must_use]
    pub fn playheads(&self) -> [Option<Playhead>; 2] {
        self.parts.each_ref().map(|part| {
            let part = part.as_ref().filter(|part| !part.ended && !self.fresh)?;
            Some(Playhead {
                sample: part.paged?,
                reader: part.reader.state(),
                rate: part.speed,
            })
        })
    }

    /// Adds the next frames to `out`.
    ///
    /// It adds to what is there, so clear the buffers first. `bank` is the one the voice started
    /// on. `windows` are the pages of its layers' samples, one window for each layer of a pair; a
    /// bank loaded whole reads neither. `pitch` is the channel's pitch, tuning and pitch wheel
    /// together, which is why the pitch wheel's default modulator (§8.4.10) is not the voice's.
    ///
    /// # Examples
    ///
    /// See [the crate's quick start](crate#quick-start) for an example.
    pub fn render<F: Float>(
        &mut self,
        bank: &Bank,
        windows: [&Window; 2],
        channel: &impl ChannelInputs,
        pitch: Cents,
        mix: Mix,
        out: Outputs<'_, F>,
    ) {
        let [dry_left, dry_right] = out.dry;
        let [reverb_left, reverb_right] = out.reverb;
        let [chorus_left, chorus_right] = out.chorus;
        let mut planes = [
            dry_left,
            dry_right,
            reverb_left,
            reverb_right,
            chorus_left,
            chorus_right,
        ];
        let frames = planes.iter().map(|plane| plane.len()).min().unwrap_or(0);
        let Some(region) = self
            .note
            .and_then(|note| bank.region_id(note.region.into()))
        else {
            self.parts = [None, None];
            return;
        };
        let layers = bank.region(region).layers();
        let mut done = 0;
        while done < frames && !self.is_ended() {
            if self.frame == 0 {
                self.control(layers, channel, pitch, mix);
            }
            let count = (PERIOD - self.frame).min(frames - done);
            let mut late = 0;
            for ((part, layer), window) in self.parts.iter_mut().zip(layers).zip(windows) {
                let Some(part) = part else {
                    continue;
                };
                let mut sample = [F::default(); PERIOD];
                let sample = &mut sample[..count];
                // An ended part is silent, and its modulation runs on.
                if !part.ended {
                    let (read, replaced) = part.sound(bank, layer, window, sample);
                    late = late.max(replaced);
                    part.ended = !read;
                }
                let sounding = if part.ended { &[] } else { &*sample };
                for (at, &x) in sounding.iter().enumerate() {
                    let x: f64 = x.into();
                    let filtered = part.filter.tick(&mut part.state, x);
                    let y = if part.bypass { x } else { filtered };
                    let y = y * part.volume.level().get();
                    part.volume.advance(Samples::new(1));
                    for ((plane, gain), step) in
                        planes.iter_mut().zip(&mut part.gains).zip(part.steps)
                    {
                        *gain += step;
                        plane[done + at] += F::from_design(y * *gain);
                    }
                }
                part.modulation.advance(Samples::new(count));
                part.swell.advance(count);
                part.vibrato.advance(count);
                part.ended |=
                    part.volume.is_idle() || (part.reader.is_ended() && !part.late.is_sliding());
            }
            self.missing = self.missing.saturating_add(late);
            if let Some(note) = &mut self.note {
                note.glided = note.glided.saturating_add(count as u64);
            }
            self.frame = (self.frame + count) % PERIOD;
            done += count;
        }
    }

    /// Cents from the arrival pitch, and the frames to it.
    fn glide(&self, glide: Option<Glide>) -> (f64, f64) {
        glide.map_or((0.0, 0.0), |glide| {
            (glide.from.get(), glide.time.get() * self.sample_rate.get())
        })
    }

    /// Reads the controls for the period that starts.
    fn control(&mut self, layers: &[Layer], channel: &impl ChannelInputs, pitch: Cents, mix: Mix) {
        let Some(note) = self.note else {
            return;
        };
        let rate = self.sample_rate;
        let mut values = [None, None];
        for ((part, layer), read) in self.parts.iter_mut().zip(layers).zip(&mut values) {
            let Some(part) = part else {
                continue;
            };
            let of = Values::new(layer, note.sources, channel);
            let key = layer.forced_key().unwrap_or(note.sources.key);
            part.volume.retarget(of.volume(key, rate, note.damped));
            part.modulation.retarget(of.modulation(key, rate));
            let [swell, vibrato] = of.waves();
            part.swell.set(swell.0, swell.1, rate);
            let added = mix.vibrato_delay.to_seconds(rate).get();
            part.vibrato.set(vibrato.0 + added, vibrato.1, rate);
            *read = Some(of);
        }
        // The pitch of the last layer, the right sample of a pair, is that of them all.
        let tone = self
            .parts
            .iter()
            .zip(layers)
            .zip(&values)
            .filter_map(|((part, layer), values)| Some((part.as_ref()?, layer, values.as_ref()?)))
            .next_back()
            .map(|(part, layer, values)| {
                let key = layer.forced_key().unwrap_or(note.sources.key);
                let apart = f64::from(u8::from(key)) - f64::from(u8::from(layer.root_key()));
                let (from, over) = note.glide;
                let glided = note.glided as f64;
                let glide = if glided < over {
                    from * (1.0 - glided / over)
                } else {
                    0.0
                };
                let cents = apart * values.get(G::ScaleTuning)
                    + 100.0 * values.get(G::CoarseTune)
                    + values.get(G::FineTune)
                    + layer.correction().get()
                    + values.get(G::ModEnvToPitch) * part.modulation.level().get()
                    + values.get(G::ModLfoToPitch) * part.swell.value()
                    + values.moved(G::VibLfoToPitch, mix.vibrato.get()) * part.vibrato.value()
                    + pitch.get()
                    + note.offset.get()
                    + glide;
                ReadRate::clamped(ratio(cents) * layer.sample_rate().get() / rate.get())
            });
        let fresh = core::mem::replace(&mut self.fresh, false);
        for (part, values) in self.parts.iter_mut().zip(&values) {
            let (Some(part), Some(values)) = (part, values) else {
                continue;
            };
            if let Some(tone) = tone {
                part.speed = tone;
            }
            let envelope = part.modulation.level().get();
            let swell = part.swell.value();

            let cutoff = values.moved(G::InitialFilterFc, mix.cutoff.get())
                + values.get(G::ModEnvToFilterFc) * envelope
                + values.moved(G::ModLfoToFilterFc, mix.filter_sweep.get()) * swell;
            let resonance = values.get(G::InitialFilterQ);
            part.bypass = cutoff >= 13_500.0 && resonance <= 0.0;
            if let Some(filter) = low_pass(cutoff, resonance, rate) {
                part.filter = filter;
            }

            // A decibel is ten centibels.
            let level = values.level(swell, 10.0 * mix.tremolo.get());
            part.gain = amplitude(level) * mix.gain.get();
            let pan = Pan::clamped(values.get(G::Pan) / 500.0 + mix.pan.get());
            let (left, right): (f64, f64) = pan_gains(pan, PanLaw::Linear);
            let (left, right) = (part.gain * left, part.gain * right);
            let send = |given: Option<Normalized>, generator| {
                given.map_or(values.get(generator) / 1000.0, |given| given.get())
            };
            let reverb = send(mix.reverb, G::ReverbEffectsSend);
            let chorus = send(mix.chorus, G::ChorusEffectsSend);
            let target = [
                left,
                right,
                left * reverb,
                right * reverb,
                left * chorus,
                right * chorus,
            ];
            if fresh {
                part.gains = target;
            }
            for ((step, target), gain) in part.steps.iter_mut().zip(target).zip(part.gains) {
                *step = (target - gain) / PERIOD as f64;
            }
        }
    }
}

impl Part {
    /// Lets a loop until release that the sample has not left go round again, as with the key
    /// down.
    fn loop_again(&mut self) {
        let layout = self.reader.layout();
        let at = self.reader.position();
        if let LoopMode::UntilRelease(looped) = layout.loop_mode()
            && at < ReadPosition::from_samples(looped.span().end)
        {
            // A reader with its key down again, where this one is.
            self.reader = SampleReader::new(layout);
            self.reader.locate(at);
        }
    }

    /// Reads the next `out.len()` frames of the sample, `false` if `points` are not the sample's.
    fn read<F: Float, S: SamplePoint<F>>(&mut self, points: &[S], out: &mut [F]) -> bool {
        let still = [F::default(); PERIOD];
        let modulation = Modulation {
            law: Offset::Linear,
            frames: &still[..out.len()],
        };
        self.reader
            .read(
                Planes::mono(points),
                Interpolation::CubicHermite,
                self.speed,
                modulation,
                &mut PlanesMut::mono(out),
            )
            .is_ok()
    }
}

impl Part {
    /// Reads the next `out.len()` frames of `layer`'s sample from where `bank` has it: `false`
    /// if that is not the sample's, and how many of the frames were late.
    fn sound<F: Float>(
        &mut self,
        bank: &Bank,
        layer: &Layer,
        window: &Window,
        out: &mut [F],
    ) -> (bool, usize) {
        // A bank that is all in memory reads no window.
        #[cfg(not(feature = "std"))]
        let _ = window;
        match bank.source(layer) {
            Source::Points(SamplePoints::Short(points)) => (self.read(points, out), 0),
            Source::Points(SamplePoints::Wide(points)) => (self.read(points, out), 0),
            #[cfg(feature = "std")]
            Source::Paged(id, kept) => {
                let replaced = match kept {
                    Frames::Short(kept) => self.read_paged(kept, window, id, out),
                    Frames::Wide(kept) => self.read_paged(kept, window, id, out),
                };
                (replaced.is_some(), replaced.unwrap_or(0))
            }
        }
    }

    /// [`read`](Self::read) of a sample that is in memory in parts, the rest of it in `window`.
    /// Returns how many frames were late.
    #[cfg(feature = "std")]
    fn read_paged<F: Float, S: PageSample + SamplePoint<F>>(
        &mut self,
        kept: &Spans<S>,
        window: &Window,
        sample: SampleId,
        out: &mut [F],
    ) -> Option<usize> {
        let still = [F::default(); PERIOD];
        let modulation = Modulation {
            law: Offset::Linear,
            frames: &still[..out.len()],
        };
        let mut missing = [false; PERIOD];
        let missing = &mut missing[..out.len()];
        let view = window.view(sample, kept);
        self.reader
            .read_from(
                &view,
                Interpolation::CubicHermite,
                self.speed,
                modulation,
                &mut PlanesMut::mono(out),
                missing,
            )
            .ok()?;
        Some(self.late.apply([out], missing))
    }
}

/// The low-pass of §9.1.3 at `cutoff` cents with `resonance` centibels.
fn low_pass(cutoff: f64, resonance: f64, rate: SampleRate) -> Option<SvfCoefficients<f64>> {
    // A second-order low-pass of gain 1 at DC peaks at `q / sqrt(1 - 1 / (4 q^2))`.
    let peak = amplitude(resonance.max(0.0));
    let square = peak * peak;
    let q = <f64 as tutti_units::Real>::sqrt(
        (square + peak * <f64 as tutti_units::Real>::sqrt((square - 1.0).max(0.0))) / 2.0,
    );
    let parts = SvfParts {
        g: prewarp_clamped(Hz::new(hertz(cutoff)), rate),
        k: 1.0 / q,
        m0: 0.0,
        m1: 0.0,
        m2: 1.0,
    };
    Svf::<f64>::from_parts(parts)
        .ok()
        .map(SvfCoefficients::from)
}
