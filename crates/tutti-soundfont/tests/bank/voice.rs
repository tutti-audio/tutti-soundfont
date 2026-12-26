//! The voice. Each expected figure is a formula of the specification worked here; the samples are
//! a constant, whose frames show the gains, and a sine, whose frames show the pitch and the
//! filter.

use core::f64::consts::PI;

use assert_no_alloc::assert_no_alloc;
use tutti_midi1::U14;
use tutti_midi1::parameter_number::Nrpn;
use tutti_soundfont::{Bank, Glide, Mix, Outputs, RegionId, Strike, Voice, VoiceSettings, Window};
use tutti_soundfont_file_testing::{Generator, Sample, amount, zone};
use tutti_ump::controller_state::ControllerState;
use tutti_ump::midi2::ControlValue;
use tutti_units::{Amplitude, Bipolar, Cents, Db, Normalized, SampleRate, Samples, Seconds};

use crate::modulators::{channel, send, u7};
use crate::{file, load, note, sounding};
use tutti_soundfont_file_testing::{instrument, sample};

const RATE: f64 = 48_000.0;

const MOD_LFO_TO_PITCH: u16 = 5;
const VIB_LFO_TO_PITCH: u16 = 6;
const MOD_ENV_TO_PITCH: u16 = 7;
const CUTOFF: u16 = 8;
const RESONANCE: u16 = 9;
const MOD_LFO_TO_CUTOFF: u16 = 10;
const MOD_ENV_TO_CUTOFF: u16 = 11;
const MOD_LFO_TO_VOLUME: u16 = 13;
const CHORUS: u16 = 15;
const REVERB: u16 = 16;
const PAN: u16 = 17;
const DELAY_MOD_LFO: u16 = 21;
const FREQ_MOD_LFO: u16 = 22;
const DELAY_VIB_LFO: u16 = 23;
const FREQ_VIB_LFO: u16 = 24;
const ATTACK_MOD: u16 = 26;
const SUSTAIN_MOD: u16 = 29;
const RELEASE_MOD: u16 = 30;
const DELAY_MOD: u16 = 25;
const DECAY_MOD: u16 = 28;
const HOLD_MOD: u16 = 27;
const DELAY_VOL: u16 = 33;
const ATTACK_VOL: u16 = 34;
const HOLD_VOL: u16 = 35;
const DECAY_VOL: u16 = 36;
const SUSTAIN_VOL: u16 = 37;
const RELEASE_VOL: u16 = 38;
const KEY_TO_HOLD: u16 = 39;
const KEY_TO_DECAY: u16 = 40;
const KEYNUM: u16 = 46;
const VELOCITY: u16 = 47;
const COARSE_TUNE: u16 = 51;
const FINE_TUNE: u16 = 52;
const MODES: u16 = 54;
const SCALE_TUNING: u16 = 56;
const EXCLUSIVE_CLASS: u16 = 57;

/// A bank of one zone with these generators over `points`, whose header is start, end and loop.
fn bank(points: &[i16], header: [u32; 4], generators: Vec<Generator>) -> Bank {
    let mut generators = generators;
    generators.push(sample(0));
    let mut file = file(vec![zone([instrument(0)])], vec![zone(generators)]);
    let zeros = [0; 46];
    let smpl = points.iter().chain(&zeros);
    file.smpl = Some(smpl.flat_map(|p| p.to_le_bytes()).collect());
    file.samples = vec![Sample {
        points: header,
        rate: 48_000,
        ..Sample::default()
    }];
    load(&file)
}

/// A loop of half full scale, so that a dry plane at the centre pan reads a quarter of the gain.
fn constant(mut generators: Vec<Generator>) -> Bank {
    generators.push(amount(MODES, 1));
    bank(&[16_384; 100], [0, 100, 10, 90], generators)
}

/// The sine of [`tone`], 100 points a period.
fn sine_point(at: usize) -> i16 {
    (16_000.0 * (2.0 * PI * at as f64 / 100.0).sin()).round() as i16
}

/// A looped sine of 480 Hz at the root key, 60.
fn tone(mut generators: Vec<Generator>) -> Bank {
    generators.push(amount(MODES, 1));
    let points: Vec<i16> = (0..1000).map(sine_point).collect();
    bank(&points, [0, 1000, 100, 900], generators)
}

/// The volume envelope out of the way: full from the first frame.
fn instant() -> Vec<Generator> {
    [DELAY_VOL, ATTACK_VOL, HOLD_VOL]
        .map(|generator| amount(generator, -32_768))
        .to_vec()
}

fn strike(bank: &Bank, key: u8) -> Strike {
    let region: RegionId = sounding(bank, key, 127)[0];
    Strike {
        region,
        key: note(key),
        velocity: u7(127),
        offset: Cents::new(0.0),
        glide: None,
    }
}

fn started(bank: &Bank, key: u8, channel: &ControllerState) -> Voice {
    let mut voice = Voice::new(VoiceSettings {
        sample_rate: SampleRate::HZ_48000,
    });
    voice.start(bank, strike(bank, key), channel);
    voice
}

/// The next `frames` of `voice`: dry, reverb and chorus, left and right.
fn render_with(
    voice: &mut Voice,
    bank: &Bank,
    channel: &ControllerState,
    frames: usize,
    pitch: f64,
    mix: Mix,
) -> [Vec<f64>; 6] {
    let mut planes: [Vec<f64>; 6] = core::array::from_fn(|_| vec![0.0; frames]);
    let [a, b, c, d, e, f] = &mut planes;
    let out = Outputs {
        dry: [a, b],
        reverb: [c, d],
        chorus: [e, f],
    };
    voice.render(
        bank,
        [&Window::new(); 2],
        channel,
        Cents::new(pitch),
        mix,
        out,
    );
    planes
}

fn render(voice: &mut Voice, bank: &Bank, frames: usize) -> Vec<f64> {
    let [dry, ..] = render_with(voice, bank, &channel(), frames, 0.0, Mix::default());
    dry
}

/// The dry left of a new note of `key`.
fn played(bank: &Bank, key: u8, frames: usize) -> Vec<f64> {
    render(&mut started(bank, key, &channel()), bank, frames)
}

/// The frames a period takes, from the rising crossings of zero.
fn period(frames: &[f64]) -> f64 {
    let rising: Vec<f64> = frames
        .windows(2)
        .enumerate()
        .filter(|(_, pair)| pair[0] < 0.0 && pair[1] >= 0.0)
        .map(|(at, pair)| at as f64 - pair[0] / (pair[1] - pair[0]))
        .collect();
    assert!(rising.len() > 2, "no periods");
    (rising[rising.len() - 1] - rising[0]) / (rising.len() - 1) as f64
}

#[track_caller]
fn near(got: f64, expected: f64, part: f64) {
    assert!(
        (got - expected).abs() <= part * expected.abs().max(1e-12),
        "{got} is not {expected}"
    );
}

/// Seconds of a time in timecents, as frames.
fn frames_of(timecents: f64) -> f64 {
    RATE * 2.0_f64.powf(timecents / 1200.0)
}

fn db(decibels: f64) -> f64 {
    10.0_f64.powf(decibels / 20.0)
}

/// Spec: sf2/9.1.1#1, sf2/9.3#3, sf2/7.10#23
#[test]
fn a_note_sounds_its_pitch() {
    let cases = [
        // Generators, key, the channel's pitch, cents above 480 Hz.
        (vec![], 60, 0.0, 0.0),
        (vec![], 72, 0.0, 1200.0),
        (vec![], 53, 0.0, -700.0),
        (vec![amount(SCALE_TUNING, 50)], 84, 0.0, 1200.0),
        (
            vec![amount(COARSE_TUNE, 7), amount(FINE_TUNE, -30)],
            60,
            0.0,
            670.0,
        ),
        (vec![], 60, 350.0, 350.0),
    ];
    for (generators, key, pitch, cents) in cases {
        let bank = tone(generators);
        let mut voice = started(&bank, key, &channel());
        let [dry, ..] = render_with(&mut voice, &bank, &channel(), 24_000, pitch, Mix::default());
        near(period(&dry), 100.0 / 2.0_f64.powf(cents / 1200.0), 1e-4);
    }
}

/// Half the sample's rate is an octave down, the header's correction is added, and so is the
/// note's tuning.
///
/// Spec: sf2/7.10#23
#[test]
fn the_sample_s_rate_and_correction_and_the_note_s_tuning_are_in_the_pitch() {
    let mut low = file(
        vec![zone([instrument(0)])],
        vec![zone([amount(MODES, 1), sample(0)])],
    );
    let points: Vec<i16> = (0..1000).map(sine_point).collect();
    let smpl = points.iter().chain(&[0; 46]);
    low.smpl = Some(smpl.flat_map(|p| p.to_le_bytes()).collect());
    low.samples = vec![Sample {
        points: [0, 1000, 100, 900],
        rate: 24_000,
        correction: 40,
        ..Sample::default()
    }];
    let bank = load(&low);
    let mut voice = started(&bank, 60, &channel());
    voice.tune(Cents::new(10.0));
    let dry = render(&mut voice, &bank, 24_000);
    near(period(&dry), 200.0 / 2.0_f64.powf(50.0 / 1200.0), 1e-4);
}

#[test]
fn a_glide_arrives_at_a_constant_rate() {
    let bank = tone(vec![]);
    let mut struck = strike(&bank, 60);
    struck.glide = Some(Glide {
        from: Cents::new(-2400.0),
        time: Seconds::new(1.0),
    });
    let mut voice = Voice::new(VoiceSettings {
        sample_rate: SampleRate::HZ_48000,
    });
    voice.start(&bank, struck, &channel());
    let dry = render(&mut voice, &bank, 60_000);
    // Half way through the glide, an octave below.
    near(period(&dry[23_000..25_000]), 200.0, 1e-2);
    near(period(&dry[50_000..]), 100.0, 1e-4);
}

/// A sample of 100 points: full up to 90, then negative, looped from 10 to 90.
fn marked(mode: i16) -> Bank {
    let mut points = [16_384; 100];
    points[90..].fill(-16_384);
    let mut generators = instant();
    generators.extend([amount(MODES, mode), amount(RELEASE_VOL, 1200)]);
    bank(&points, [0, 100, 10, 90], generators)
}

/// Spec: sf2/8.1#21, sf2/9.1.2#1
#[test]
fn the_loop_modes_follow_the_key() {
    let goes_on = |mode| {
        let bank = marked(mode);
        let mut voice = started(&bank, 60, &channel());
        let down = render(&mut voice, &bank, 1000);
        voice.release();
        let after = render(&mut voice, &bank, 1000);
        let tail = |frames: &[f64]| frames.iter().any(|&x| x < 0.0);
        (tail(&down), tail(&after), voice.is_ended())
    };
    // Unlooped plays to its end and is over; the loop goes on; until release, the tail follows.
    assert_eq!(goes_on(0), (true, false, true));
    assert_eq!(goes_on(1), (false, false, false));
    assert_eq!(goes_on(3), (false, true, true));
}

/// Spec: sf2/6.3#10
#[test]
fn a_loop_plays_its_start_after_the_point_before_its_end() {
    let points: Vec<i16> = (0..20).map(|at| at * 1000).collect();
    let mut generators = instant();
    generators.push(amount(MODES, 1));
    let bank = bank(&points, [0, 20, 5, 9], generators);
    let dry = played(&bank, 60, 16);
    let read: Vec<i32> = dry
        .iter()
        .map(|x| (x * 4.0 * 32.768).round() as i32 / 2)
        .collect();
    assert_eq!(read, [0, 1, 2, 3, 4, 5, 6, 7, 8, 5, 6, 7, 8, 5, 6, 7]);
}

/// Delay, attack, hold, decay and release at their timecents, the sustain at 120 cB.
///
/// Spec: sf2/9.1.7#1, sf2/9.1.7#2, sf2/9.1.7#4, sf2/9.3#1, sf2/9.3#4, sf2/9.1.4#1
#[test]
fn the_volume_envelope_takes_its_times() {
    let bank = constant(vec![
        amount(DELAY_VOL, -3600),
        amount(ATTACK_VOL, -2400),
        amount(HOLD_VOL, -3600),
        amount(DECAY_VOL, 0),
        amount(SUSTAIN_VOL, 120),
        amount(RELEASE_VOL, -1200),
    ]);
    let (delay, attack, hold) = (frames_of(-3600.0), frames_of(-2400.0), frames_of(-3600.0));
    let (decay, release) = (frames_of(0.0), frames_of(-1200.0));
    let mut voice = started(&bank, 60, &channel());
    let down = render(&mut voice, &bank, 64_000);
    let at = |frame: f64| down[frame as usize] / 0.25;
    assert_eq!(at(delay * 0.9), 0.0);
    near(at(delay + attack * 0.25), 0.25, 0.01);
    near(at(delay + attack * 0.75), 0.75, 0.01);
    near(at(delay + attack + hold * 0.9), 1.0, 1e-9);
    // The decay falls 100 dB in its time, so 6 dB in 6 hundredths of it.
    near(at(delay + attack + hold + decay * 0.06), db(-6.0), 0.01);
    near(at(delay + attack + hold + decay * 0.5), db(-12.0), 1e-9);
    voice.release();
    let after = render(&mut voice, &bank, 24_000);
    near(after[(release * 0.2) as usize] / 0.25, db(-32.0), 0.01);
    near(after[(release * 0.5) as usize] / 0.25, db(-62.0), 0.01);
    assert!(voice.is_ended());
    assert_eq!(after[23_999], 0.0);
}

/// A sustain of 100 dB is silence that the voice stays at, at level 0, and an NRPN that takes
/// 500 cB off the sustain brings the note back.
///
/// Spec: sf2/9.5#20
#[test]
fn a_voice_at_a_silent_sustain_goes_on_at_level_zero() {
    let mut generators = instant();
    generators.extend([amount(DECAY_VOL, -1200), amount(SUSTAIN_VOL, 1000)]);
    let bank = constant(generators);
    let mut channel = channel();
    let mut voice = started(&bank, 60, &channel);
    // The decay takes 24000 frames.
    let [dry, ..] = render_with(&mut voice, &bank, &channel, 48_000, 0.0, Mix::default());
    assert_eq!(dry[47_999], 0.0);
    assert!(!voice.is_ended());
    assert_eq!(voice.level().get(), 0.0);

    let nrpn = Nrpn::new(u7(120), u7(SUSTAIN_VOL as u8));
    let data = U14::new(8192 - 500).unwrap();
    channel.set_assignable(nrpn, ControlValue::from(data));
    let [dry, ..] = render_with(&mut voice, &bank, &channel, 48_000, 0.0, Mix::default());
    near(dry[47_999], 0.25 * db(-50.0), 1e-9);
    near(voice.level().get(), db(-50.0), 1e-9);
}

/// Spec: sf2/9.1.7#6
#[test]
fn the_key_scales_hold_and_decay() {
    // At key 60 the hold is -1200 timecents, half a second; 100 a key.
    let bank = constant(vec![
        amount(HOLD_VOL, -1200),
        amount(KEY_TO_HOLD, 100),
        amount(DECAY_VOL, -12_000),
        amount(SUSTAIN_VOL, 200),
    ]);
    for (key, hold) in [(60, 24_000.0), (72, 12_000.0), (48, 48_000.0)] {
        let dry = played(&bank, key, 50_000);
        near(dry[(hold * 0.95) as usize], 0.25, 1e-9);
        near(dry[(hold + 400.0) as usize], 0.25 * db(-20.0), 1e-9);
    }
    for (key, decay) in [(60, 24_000.0), (72, 12_000.0)] {
        let mut generators = instant();
        generators.extend([
            amount(DECAY_VOL, -1200),
            amount(KEY_TO_DECAY, 100),
            amount(SUSTAIN_VOL, 400),
        ]);
        let dry = played(&constant(generators), key, 30_000);
        near(dry[(decay * 0.2) as usize], 0.25 * db(-20.0), 0.01);
    }
}

/// Spec: sf2/8.1#25
#[test]
fn a_time_of_minus_32768_takes_no_time() {
    let dry = played(&constant(instant()), 60, 8);
    assert_eq!(dry, [0.25; 8]);
    // The default attack is a millisecond: 48 frames.
    let dry = played(&constant(vec![]), 60, 128);
    assert_eq!(dry[0], 0.0);
}

/// The attack is convex: half way through it the level is `1 + 20 log10(0.5) / 96`. The decay and
/// the release are straight lines.
///
/// Spec: sf2/9.1.7#3, sf2/9.1.7#5, sf2/9.1.7#7
#[test]
fn the_modulation_envelope_moves_the_pitch_along_its_shape() {
    let bank = tone(vec![
        amount(MOD_ENV_TO_PITCH, 1200),
        amount(ATTACK_MOD, 1200),
        amount(SUSTAIN_MOD, 500),
        amount(RELEASE_MOD, 1200),
        amount(RELEASE_VOL, 4800),
    ]);
    let ratio_of = |frames: &[f64]| 100.0 / period(frames);
    let mut voice = started(&bank, 60, &channel());
    let dry = render(&mut voice, &bank, 192_000);
    // The attack takes 2 s: 96000 frames.
    let half = 1.0 + 20.0 * 0.5_f64.log10() / 96.0;
    near(ratio_of(&dry[47_500..48_500]), 2.0_f64.powf(half), 2e-3);
    near(ratio_of(&dry[150_000..]), 2.0_f64.powf(0.5), 1e-4);
    voice.release();
    // The whole range in 2 s, so from a half a quarter is reached after half a second.
    let after = render(&mut voice, &bank, 48_000);
    near(ratio_of(&after[23_500..24_500]), 2.0_f64.powf(0.25), 2e-3);
}

/// The largest frame after the filter has had time to ring up.
fn peak(frames: &[f64]) -> f64 {
    frames[frames.len() / 2..]
        .iter()
        .fold(0.0, |a, &x| a.max(x.abs()))
}

/// The pitch argument that makes [`tone`] sound `frequency`.
fn cents_to(frequency: f64) -> f64 {
    1200.0 * (frequency / 480.0).log2()
}

/// Cutoff 8100 cents, 880 Hz at these figures. With no resonance the filter is Butterworth: 3 dB
/// down at the cutoff and `1 / sqrt(1 + 4^4)` where the warped frequency is four times it.
///
/// Spec: sf2/9.1.3#1, sf2/9.3#2
#[test]
fn the_filter_is_a_second_order_low_pass_at_its_cutoff() {
    let bank = tone(vec![amount(CUTOFF, 8100)]);
    let dry_bank = tone(vec![]);
    let cutoff = 440.0 * 2.0_f64.powf(1200.0 / 1200.0);
    let warped = (PI * cutoff / RATE).tan();
    for (times, gain) in [(1.0, 0.5_f64.sqrt()), (4.0, 1.0 / 257.0_f64.sqrt())] {
        let frequency = RATE / PI * (times * warped).atan();
        let heard = |bank: &Bank| {
            let mut voice = started(bank, 60, &channel());
            let pitch = cents_to(frequency);
            let [dry, ..] =
                render_with(&mut voice, bank, &channel(), 48_000, pitch, Mix::default());
            peak(&dry)
        };
        near(heard(&bank) / heard(&dry_bank), gain, 0.01);
    }
}

/// A resonance of 200 cB: a peak 20 dB over the gain at DC, which is 10 dB down.
///
/// Spec: sf2/9.1.3#2
#[test]
fn the_resonance_is_the_peak_over_the_gain_at_dc() {
    let generators = vec![amount(CUTOFF, 8100), amount(RESONANCE, 200)];
    let dc = played(&constant(generators.clone()), 60, 24_000);
    near(dc[23_999], 0.25 * db(-10.0), 1e-6);

    // A second-order low-pass of peak 10 has `q^2 = (100 + 10 sqrt(99)) / 2`, and peaks at
    // `sqrt(1 - 1 / (2 q^2))` of its cutoff.
    let square: f64 = (100.0 + 10.0 * 99.0_f64.sqrt()) / 2.0;
    let warped = (PI * 880.0 / RATE).tan() * (1.0 - 1.0 / (2.0 * square)).sqrt();
    let pitch = cents_to(RATE / PI * warped.atan());
    let heard = |bank: &Bank| {
        let mut voice = started(bank, 60, &channel());
        let [dry, ..] = render_with(&mut voice, bank, &channel(), 48_000, pitch, Mix::default());
        peak(&dry)
    };
    near(
        heard(&tone(generators)) / heard(&tone(vec![])),
        db(10.0),
        0.01,
    );
}

/// Spec: sf2/9.1.3#3
#[test]
fn an_open_filter_leaves_the_frames_as_the_sample_has_them() {
    let dry = played(&tone(instant()), 60, 1000);
    let expected: Vec<f64> = (0..1000)
        .map(|at| f64::from(sine_point(at)) / 32_768.0 * 0.5)
        .collect();
    assert_eq!(dry, expected);
    // A resonance alone filters.
    let mut ringing = instant();
    ringing.push(amount(RESONANCE, 100));
    assert_ne!(played(&tone(ringing), 60, 1000), expected);
}

/// Spec: sf2/9.1.7#7
#[test]
fn the_modulation_envelope_moves_the_cutoff() {
    // Full from the first frame and on, at no sustain fall.
    let open = |cutoff, depth| {
        let mut generators = instant();
        generators.extend([
            amount(DELAY_MOD, -32_768),
            amount(ATTACK_MOD, -32_768),
            amount(HOLD_MOD, -32_768),
            amount(CUTOFF, cutoff),
            amount(MOD_ENV_TO_CUTOFF, depth),
        ]);
        played(&tone(generators), 72, 2000)
    };
    assert_eq!(open(8100, 1200), open(9300, 0));
    assert_ne!(open(8100, 1200), open(8100, 0));
}

/// The peak of the sine of [`tone`] with `generators`, at `frequency` and with `mix`.
fn loudness(generators: Vec<Generator>, frequency: f64, mix: Mix) -> f64 {
    let bank = tone(generators);
    let mut voice = started(&bank, 60, &channel());
    let pitch = cents_to(frequency);
    let [dry, ..] = render_with(&mut voice, &bank, &channel(), 96_000, pitch, mix);
    peak(&dry)
}

#[test]
fn what_a_device_adds_to_the_cutoff_moves_it_and_stays_in_the_generators_range() {
    let added = |cents| Mix {
        cutoff: Cents::new(cents),
        ..Mix::default()
    };
    // 13500 cents, no filter, less 5400 is 8100 cents, 880 Hz, where Butterworth is 3 dB down.
    let gain = loudness(vec![], 880.0, added(-5400.0)) / loudness(vec![], 880.0, Mix::default());
    near(gain, 0.5_f64.sqrt(), 0.01);
    // Past the top of the range is the top of it, before the envelope moves the cutoff down to
    // 8100 cents again.
    let envelope = vec![
        amount(DELAY_MOD, -32_768),
        amount(ATTACK_MOD, -32_768),
        amount(HOLD_MOD, -32_768),
        amount(MOD_ENV_TO_CUTOFF, -5400),
    ];
    let gain = loudness(envelope, 880.0, added(9450.0)) / loudness(vec![], 880.0, Mix::default());
    near(gain, 0.5_f64.sqrt(), 0.01);
}

#[test]
fn what_a_device_adds_to_an_lfos_reach_moves_with_the_lfo() {
    // 0.25 Hz: at its peak after a second.
    let bank = tone(vec![amount(FREQ_VIB_LFO, -6037)]);
    let mut voice = started(&bank, 60, &channel());
    let mix = Mix {
        vibrato: Cents::new(600.0),
        ..Mix::default()
    };
    let [dry, ..] = render_with(&mut voice, &bank, &channel(), 50_000, 0.0, mix);
    near(
        100.0 / period(&dry[47_000..49_000]),
        2.0_f64.powf(0.5),
        5e-3,
    );

    let swept = |cents| {
        let generators = vec![amount(CUTOFF, 6000), amount(FREQ_MOD_LFO, -6037)];
        let mix = Mix {
            filter_sweep: Cents::new(cents),
            ..Mix::default()
        };
        loudness(generators, 480.0, mix)
    };
    assert!(swept(3600.0) > 2.0 * swept(0.0));

    // 10 dB is the 100 cB of the triangle's test below.
    let bank = constant(vec![
        amount(DELAY_MOD_LFO, -3600),
        amount(FREQ_MOD_LFO, -851),
    ]);
    let mut voice = started(&bank, 60, &channel());
    let mix = Mix {
        tremolo: Db::new(10.0),
        ..Mix::default()
    };
    let [dry, ..] = render_with(&mut voice, &bank, &channel(), 48_000, 0.0, mix);
    let delay = frames_of(-3600.0);
    let rate = 440.0 * 2.0_f64.powf((-851.0 - 6900.0) / 1200.0);
    for period in [10, 90, 93, 150, 300] {
        let looked = f64::from(period * 64);
        let phase = ((looked - delay).max(0.0) * rate / RATE).fract();
        let triangle = if phase < 0.25 {
            4.0 * phase
        } else if phase < 0.75 {
            2.0 - 4.0 * phase
        } else {
            4.0 * phase - 4.0
        };
        near(
            dry[period as usize * 64 + 63],
            0.25 * db(10.0 * triangle),
            1e-6,
        );
    }
}

/// The LFOs rest through their delay, then are triangles that rise first: the volume moves by the
/// depth at each look, every 64 frames, and is there 64 frames on.
///
/// Spec: sf2/9.1.6#1, sf2/9.1.6#2
#[test]
fn the_modulation_lfo_is_a_delayed_triangle() {
    let bank = constant(vec![
        amount(DELAY_MOD_LFO, -3600),
        amount(FREQ_MOD_LFO, -851),
        amount(MOD_LFO_TO_VOLUME, 100),
    ]);
    let dry = played(&bank, 60, 48_000);
    let delay = frames_of(-3600.0);
    let rate = 440.0 * 2.0_f64.powf((-851.0 - 6900.0) / 1200.0);
    for period in [10, 90, 93, 150, 300, 450, 600] {
        let looked = f64::from(period * 64);
        let phase = ((looked - delay).max(0.0) * rate / RATE).fract();
        let triangle = if phase < 0.25 {
            4.0 * phase
        } else if phase < 0.75 {
            2.0 - 4.0 * phase
        } else {
            4.0 * phase - 4.0
        };
        near(
            dry[period as usize * 64 + 63],
            0.25 * db(10.0 * triangle),
            1e-6,
        );
    }
}

/// The frames of [`tone`] under a vibrato of an octave either way at -851 cents of rate, the
/// controls read every 64 frames: `delay_at` is the LFO's delay as the read at a frame has it.
fn swung(frames: usize, delay_at: impl Fn(usize) -> f64) -> Vec<f64> {
    let rate = 440.0 * 2.0_f64.powf((-851.0 - 6900.0) / 1200.0);
    let (mut position, mut speed) = (0.0_f64, 1.0);
    (0..frames)
        .map(|frame| {
            if frame % 64 == 0 {
                let phase = ((frame as f64 - delay_at(frame)).max(0.0) * rate / RATE).fract();
                let triangle = if phase < 0.25 {
                    4.0 * phase
                } else if phase < 0.75 {
                    2.0 - 4.0 * phase
                } else {
                    4.0 * phase - 4.0
                };
                speed = 2.0_f64.powf(triangle);
            }
            let x = 16_000.0 / 32_768.0 * 0.5 * (2.0 * PI * position / 100.0).sin();
            position += speed;
            x
        })
        .collect()
}

/// The frames of a note on [`tone`] with that vibrato after a delay of `region` timecents, with
/// `added` frames of [`Mix::vibrato_delay`] up to frame `at` and `then` from it.
fn delayed(region: i16, added: usize, at: usize, then: usize) -> Vec<f64> {
    let mut generators = instant();
    generators.extend([
        amount(DELAY_VIB_LFO, region),
        amount(FREQ_VIB_LFO, -851),
        amount(VIB_LFO_TO_PITCH, 1200),
    ]);
    let bank = tone(generators);
    let mut voice = started(&bank, 60, &channel());
    let mut frames = Vec::new();
    for (added, count) in [(added, at), (then, 48_000 - at)] {
        let mix = Mix {
            vibrato_delay: Samples::new(added),
            ..Mix::default()
        };
        let [dry, ..] = render_with(&mut voice, &bank, &channel(), count, 0.0, mix);
        frames.extend(dry);
    }
    frames
}

/// The frames are those of a vibrato with `delay_at`, to the reading's error on a sine of 100
/// points.
#[track_caller]
fn assert_swung(got: &[f64], delay_at: impl Fn(usize) -> f64) {
    let expected = swung(got.len(), delay_at);
    let off = got
        .iter()
        .zip(&expected)
        .position(|(got, expected)| (got - expected).abs() > 1e-4);
    assert_eq!(off, None, "the first frame that is off");
}

/// -32768 is no delay, and -3600 timecents an eighth of a second, 6000 frames.
#[test]
fn a_vibrato_delay_in_frames_is_added_to_the_region_s() {
    assert_swung(&delayed(-32_768, 0, 0, 0), |_| 0.0);
    assert_swung(&delayed(-32_768, 24_000, 0, 24_000), |_| 24_000.0);
    assert_swung(&delayed(-3600, 12_000, 0, 12_000), |_| 18_000.0);
}

#[test]
fn a_vibrato_delay_changed_before_the_vibrato_starts_moves_the_start() {
    let change = |at: usize, before: f64, after: f64| {
        move |frame: usize| if frame < at { before } else { after }
    };
    // Lengthened and shortened, counted from the start of the note.
    assert_swung(
        &delayed(-3600, 6_000, 4_800, 24_000),
        change(4_800, 12_000.0, 30_000.0),
    );
    assert_swung(
        &delayed(-32_768, 24_000, 4_800, 9_600),
        change(4_800, 24_000.0, 9_600.0),
    );
    // Shortened to a delay already past: as though it had been that all along.
    assert_swung(
        &delayed(-32_768, 24_000, 9_600, 0),
        change(9_600, 24_000.0, 0.0),
    );
}

#[test]
fn a_vibrato_delay_changed_after_the_vibrato_starts_changes_nothing() {
    assert_swung(&delayed(-32_768, 0, 9_600, 24_000), |_| 0.0);
    assert_swung(&delayed(-3600, 0, 9_600, 24_000), |_| 6_000.0);
    assert_swung(&delayed(-32_768, 4_800, 9_600, 0), |_| 4_800.0);
}

/// Spec: sf2/9.1.6#2
#[test]
fn the_lfos_move_the_pitch_and_the_cutoff() {
    // 0.25 Hz: at its peak after a second.
    for (to_pitch, frequency) in [
        (MOD_LFO_TO_PITCH, FREQ_MOD_LFO),
        (VIB_LFO_TO_PITCH, FREQ_VIB_LFO),
    ] {
        let bank = tone(vec![amount(to_pitch, 600), amount(frequency, -6037)]);
        let dry = played(&bank, 60, 50_000);
        near(
            100.0 / period(&dry[47_000..49_000]),
            2.0_f64.powf(0.5),
            5e-3,
        );
    }
    let swept = |depth| {
        let bank = tone(vec![
            amount(CUTOFF, 6000),
            amount(FREQ_MOD_LFO, -6037),
            amount(MOD_LFO_TO_CUTOFF, depth),
        ]);
        peak(&played(&bank, 60, 96_000))
    };
    assert!(swept(3600) > 2.0 * swept(0));
}

/// Spec: sf2/9.1.5#1
#[test]
fn pan_splits_the_dry_signal_linearly() {
    for (pan, left, right) in [
        (-500, 1.0, 0.0),
        (-250, 0.75, 0.25),
        (0, 0.5, 0.5),
        (500, 0.0, 1.0),
    ] {
        let mut generators = instant();
        generators.push(amount(PAN, pan));
        let bank = constant(generators);
        let mut voice = started(&bank, 60, &channel());
        let [l, r, ..] = render_with(&mut voice, &bank, &channel(), 4, 0.0, Mix::default());
        assert_eq!((l[3], r[3]), (0.5 * left, 0.5 * right), "{pan}");
    }
}

/// Spec: sf2/9.1.5#2, sf2/9.3#5
#[test]
fn the_sends_take_their_share_after_the_pan() {
    let mut generators = instant();
    generators.extend([amount(PAN, -250), amount(REVERB, 250), amount(CHORUS, 100)]);
    let bank = constant(generators);
    let mut channel = channel();
    send(&mut channel, 91, 64);
    let frame = |mix| {
        let mut voice = started(&bank, 60, &channel);
        render_with(&mut voice, &bank, &channel, 4, 0.0, mix).map(|plane| plane[3])
    };
    let dry = [0.375, 0.125];
    // 250 and 200 * 64 / 128 tenths of a percent.
    let expected = [
        dry[0],
        dry[1],
        dry[0] * 0.35,
        dry[1] * 0.35,
        dry[0] * 0.1,
        dry[1] * 0.1,
    ];
    for (got, expected) in frame(Mix::default()).into_iter().zip(expected) {
        near(got, expected, 1e-12);
    }
    let given = frame(Mix {
        gain: Amplitude::clamped(0.5),
        pan: Bipolar::clamped(0.5),
        reverb: Some(Normalized::clamped(1.0)),
        chorus: Some(Normalized::clamped(0.0)),
        ..Mix::default()
    });
    assert_eq!(given, [0.125, 0.125, 0.125, 0.125, 0.0, 0.0]);
}

/// Controller 7 falls from 127 to 64 between two calls: the gain glides over 64 frames.
///
/// Spec: sf2/9.5#20
#[test]
fn a_controller_moves_a_sounding_note() {
    let bank = constant(instant());
    let mut channel = channel();
    let mut voice = started(&bank, 60, &channel);
    let [before, ..] = render_with(&mut voice, &bank, &channel, 128, 0.0, Mix::default());
    assert_eq!(before[127], 0.25);
    send(&mut channel, 7, 64);
    let [after, ..] = render_with(&mut voice, &bank, &channel, 128, 0.0, Mix::default());
    let to = 0.25 * (64.0_f64 / 127.0).powi(2);
    near(after[31], (0.25 + to) / 2.0, 1e-9);
    near(after[63], to, 1e-9);
    near(after[127], to, 1e-9);
}

/// Spec: sf2/8.1#23
#[test]
fn a_forced_key_and_velocity_take_the_note_s_place() {
    let bank = tone(vec![amount(KEYNUM, 72), amount(VELOCITY, 64)]);
    let dry = played(&bank, 48, 24_000);
    near(period(&dry), 50.0, 1e-4);
    // Velocity 64 attenuates by the square and darkens the filter.
    let loud = peak(&played(
        &tone(vec![amount(KEYNUM, 72), amount(VELOCITY, 127)]),
        48,
        24_000,
    ));
    near(peak(&dry) / loud, (64.0_f64 / 127.0).powi(2), 0.01);
}

#[test]
fn a_damped_note_falls_in_milliseconds() {
    let mut generators = instant();
    generators.extend([amount(EXCLUSIVE_CLASS, 3), amount(RELEASE_VOL, 4800)]);
    let bank = constant(generators);
    let region = sounding(&bank, 60, 127)[0];
    assert_eq!(
        bank.region(region)
            .exclusive_class()
            .map(|class| class.get()),
        Some(3)
    );
    let mut voice = started(&bank, 60, &channel());
    voice.release();
    // Damped in the middle of a period.
    render(&mut voice, &bank, 70);
    assert!(!voice.is_ended());
    voice.damp();
    // A damped note is not brought back.
    voice.resume(note(60), u7(127), Cents::new(0.0), None);
    let dry = render(&mut voice, &bank, 400);
    // 100 dB in 288 frames, from the frame it is damped.
    near(dry[30], 0.25 * db(-100.0 * 30.0 / 288.0), 0.01);
    assert!(voice.is_ended());
}

#[test]
fn a_legato_note_keeps_its_envelope_and_takes_the_new_pitch() {
    let bank = tone(vec![amount(ATTACK_VOL, 0)]);
    let mut voice = started(&bank, 60, &channel());
    render(&mut voice, &bank, 24_000);
    let level = voice.level();
    voice.retarget(note(72), u7(127), Cents::new(0.0), None);
    assert_eq!(voice.level(), level);
    // Half way through an attack of a second, after a delay of 2^-10 s.
    near(level.get(), (24_000.0 - 48_000.0 / 1024.0) / 48_000.0, 1e-9);
    let dry = render(&mut voice, &bank, 12_000);
    near(period(&dry), 50.0, 1e-4);
}

#[test]
fn a_releasing_note_resumed_rises_from_its_level_to_sustain_at_the_new_key() {
    // Attack of 2^(-7973/1200) s, 10 ms; decay at once; sustain 20 dB down; release 1 s.
    let generators = [
        amount(DELAY_VOL, -32_768),
        amount(ATTACK_VOL, -7973),
        amount(HOLD_VOL, -32_768),
        amount(SUSTAIN_VOL, 200),
        amount(RELEASE_VOL, 0),
    ];
    let bank = tone(generators.to_vec());
    let mut voice = started(&bank, 60, &channel());
    render(&mut voice, &bank, 4_800);
    let sustain = voice.level().get();
    voice.release();
    // A quarter of the release: 25 of its 100 dB.
    render(&mut voice, &bank, 12_000);
    let fallen = voice.level().get();
    near(fallen, sustain * db(-25.0), 0.01);

    let mut left = voice.clone();
    left.retarget(note(72), u7(127), Cents::new(0.0), None);
    render(&mut left, &bank, 4_800);
    assert!(
        left.level().get() < fallen,
        "a retarget leaves it releasing"
    );

    voice.resume(note(72), u7(127), Cents::new(0.0), None);
    near(voice.level().get(), fallen, 1e-9);
    render(&mut voice, &bank, 24);
    let rising = voice.level().get();
    assert!(rising > fallen && rising < 10.0 * sustain, "{rising}");
    render(&mut voice, &bank, 4_800);
    near(voice.level().get(), sustain, 1e-6);
    let dry = render(&mut voice, &bank, 12_000);
    near(period(&dry), 50.0, 1e-4);

    // Released again, it releases again.
    voice.release();
    render(&mut voice, &bank, 48_000);
    assert!(voice.is_ended());
}

#[test]
fn a_loop_until_release_resumed_before_its_end_goes_round_again() {
    let bank = marked(3);
    let tail = |frames: &[f64]| frames.iter().any(|&x| x < 0.0);
    let mut voice = started(&bank, 60, &channel());
    render(&mut voice, &bank, 1_000);
    voice.release();
    voice.resume(note(60), u7(127), Cents::new(0.0), None);
    assert!(!tail(&render(&mut voice, &bank, 1_000)), "the loop goes on");

    // Past the loop's end the sample plays out, and the note with it.
    voice.release();
    // The loop left the reader at frame 80 of 100: 15 frames on it is past the loop's end.
    render(&mut voice, &bank, 15);
    voice.resume(note(60), u7(127), Cents::new(0.0), None);
    render(&mut voice, &bank, 200);
    assert!(voice.is_ended());
}

/// A decay of 100 dB a second to silence, and a release of the same rate.
fn damped_string() -> Vec<Generator> {
    let mut generators = instant();
    generators.extend([
        amount(DECAY_VOL, 0),
        amount(SUSTAIN_VOL, 400),
        amount(RELEASE_VOL, 0),
    ]);
    generators
}

/// Released in its decay, 20 dB down, and caught: the decay goes on from there at its 100 dB in
/// 48000 frames to the sustain, 40 dB down, and a second release falls from that.
#[test]
fn a_recaptured_note_decays_from_its_level_to_its_sustain() {
    let bank = constant(damped_string());
    let mut voice = started(&bank, 60, &channel());
    render(&mut voice, &bank, 4_800);
    voice.release();
    render(&mut voice, &bank, 4_800);
    voice.recapture();
    near(voice.level().get(), db(-20.0), 1e-9);

    let caught = render(&mut voice, &bank, 24_000);
    near(caught[0], 0.25 * db(-20.0), 1e-9);
    near(caught[4_800], 0.25 * db(-30.0), 1e-9);
    near(caught[9_599], 0.25 * db(-20.0 - 9_599.0 / 480.0), 1e-9);
    near(caught[23_999], 0.25 * db(-40.0), 1e-9);

    voice.release();
    let after = render(&mut voice, &bank, 4_800);
    near(after[2_400], 0.25 * db(-45.0), 1e-9);
}

/// The frames of `voice` after `recapture` are those of the voice without it.
#[track_caller]
fn assert_not_caught(mut voice: Voice, bank: &Bank) {
    let mut other = voice.clone();
    voice.recapture();
    assert_eq!(voice.level(), other.level());
    assert_eq!(
        render(&mut voice, bank, 9_600),
        render(&mut other, bank, 9_600)
    );
    assert_eq!(voice.is_ended(), other.is_ended());
}

#[test]
fn a_recapture_changes_nothing_where_there_is_nothing_to_catch() {
    // A sustain of 20 dB down: not released; released from it, at it and under it.
    let mut generators = instant();
    generators.extend([
        amount(DECAY_VOL, -3986),
        amount(SUSTAIN_VOL, 200),
        amount(RELEASE_VOL, 0),
    ]);
    let bank = constant(generators);
    let mut voice = started(&bank, 60, &channel());
    render(&mut voice, &bank, 4_800);
    assert_not_caught(voice.clone(), &bank);
    voice.release();
    assert_not_caught(voice.clone(), &bank);
    render(&mut voice, &bank, 4_800);
    assert_not_caught(voice, &bank);

    // An organ, whose sustain is its peak, with a modulation envelope above its own sustain.
    let mut generators = instant();
    generators.extend([
        amount(RELEASE_VOL, 4800),
        amount(HOLD_MOD, 4800),
        amount(SUSTAIN_MOD, 500),
        amount(RELEASE_MOD, 1200),
        amount(MOD_ENV_TO_PITCH, 1200),
    ]);
    let bank = tone(generators);
    let mut voice = started(&bank, 60, &channel());
    render(&mut voice, &bank, 4_800);
    voice.release();
    render(&mut voice, &bank, 4_800);
    assert_not_caught(voice, &bank);

    // An organ's loop until release, which is left to play its tail.
    let bank = marked(3);
    let mut voice = started(&bank, 60, &channel());
    render(&mut voice, &bank, 1_000);
    voice.release();
    assert_not_caught(voice, &bank);

    // A damped note, while it falls.
    let bank = constant(damped_string());
    let mut voice = started(&bank, 60, &channel());
    render(&mut voice, &bank, 640);
    voice.damp();
    render(&mut voice, &bank, 64);
    assert!(!voice.is_ended());
    assert_not_caught(voice.clone(), &bank);

    // A note that has ended.
    render(&mut voice, &bank, 4_800);
    voice.recapture();
    assert!(voice.is_ended());
}

/// The modulation envelope of a caught note moves the pitch: still at its peak when the key is
/// released, and three quarters of the way up half a second on. It decays to a sustain of a half;
/// with its sustain at its peak it is under it, and falls on.
#[test]
fn a_recaptured_modulation_envelope_keeps_to_its_own_sustain_level() {
    let cases = [
        // Its sustain generator, then its level 12000 and 48000 frames after the catch.
        (500, 0.625, 0.5),
        (0, 0.625, 0.25),
    ];
    for (sustain, soon, later) in cases {
        let mut generators = instant();
        generators.extend([
            amount(DECAY_VOL, 4800),
            amount(SUSTAIN_VOL, 1000),
            amount(RELEASE_VOL, 4800),
            amount(DELAY_MOD, -32_768),
            amount(ATTACK_MOD, -32_768),
            amount(HOLD_MOD, 4800),
            amount(DECAY_MOD, 1200),
            amount(SUSTAIN_MOD, sustain),
            amount(RELEASE_MOD, 1200),
            amount(MOD_ENV_TO_PITCH, 1200),
        ]);
        let bank = tone(generators);
        let mut voice = started(&bank, 60, &channel());
        render(&mut voice, &bank, 4_800);
        voice.release();
        // The whole range in 96000 frames.
        render(&mut voice, &bank, 24_000);
        voice.recapture();
        let dry = render(&mut voice, &bank, 49_000);
        let pitch = |at: usize| 100.0 / period(&dry[at - 500..at + 500]);
        near(pitch(12_000), 2.0_f64.powf(soon), 2e-3);
        near(pitch(48_000), 2.0_f64.powf(later), 2e-3);
    }
}

#[test]
fn a_loop_until_release_caught_before_its_end_goes_round_again() {
    let mut points = [16_384; 100];
    points[90..].fill(-16_384);
    let mut generators = instant();
    generators.extend([
        amount(MODES, 3),
        amount(DECAY_VOL, 4800),
        amount(SUSTAIN_VOL, 1000),
        amount(RELEASE_VOL, 4800),
    ]);
    let bank = bank(&points, [0, 100, 10, 90], generators);
    let tail = |frames: &[f64]| frames.iter().any(|&x| x < 0.0);
    let mut voice = started(&bank, 60, &channel());
    render(&mut voice, &bank, 1_000);
    voice.release();
    voice.recapture();
    assert!(!tail(&render(&mut voice, &bank, 1_000)), "the loop goes on");

    // Past the loop's end the sample plays out, and the note with it.
    voice.release();
    // The loop left the reader at frame 80 of 100: 15 frames on it is past the loop's end.
    render(&mut voice, &bank, 15);
    voice.recapture();
    assert!(tail(&render(&mut voice, &bank, 200)), "the tail plays");
    assert!(voice.is_ended());
}

/// A pair whose left has a silent sustain and whose right sustains at its peak: the pedal catches
/// the left and not the right. A legato brings the right back and leaves the left, which is not
/// releasing, in its decay; a release takes both.
#[test]
fn a_recapture_catches_each_layer_by_its_own_sustain_level() {
    let header = |start, link, kind| Sample {
        points: [start, start + 100, start + 10, start + 90],
        rate: 48_000,
        link,
        kind,
        ..Sample::default()
    };
    let side = |pan, sustain, index| {
        let mut generators = instant();
        generators.extend([
            amount(PAN, pan),
            amount(DECAY_VOL, 4800),
            amount(SUSTAIN_VOL, sustain),
            amount(RELEASE_VOL, 0),
            amount(MODES, 1),
            sample(index),
        ]);
        zone(generators)
    };
    let mut pair = file(
        vec![zone([instrument(0)])],
        vec![side(-500, 1000, 0), side(500, 0, 1)],
    );
    let points = [[16_384_i16; 100].as_slice(), &[0; 46]].concat();
    pair.smpl = Some(
        points
            .iter()
            .chain(&points)
            .flat_map(|p| p.to_le_bytes())
            .collect(),
    );
    pair.samples = vec![header(0, 1, 4), header(146, 0, 2)];
    let bank = load(&pair);
    let mut voice = started(&bank, 60, &channel());
    let both = |voice: &mut Voice| {
        let [left, right, ..] = render_with(voice, &bank, &channel(), 4_800, 0.0, Mix::default());
        (left[4_799], right[4_799])
    };
    // The left decays 100 dB in 16 s and the right not at all; each releases 100 dB a second.
    let decay = |frames: f64| -100.0 * frames / 768_000.0;
    let release = |frames: f64| -100.0 * frames / 48_000.0;
    both(&mut voice);
    voice.release();
    both(&mut voice);
    voice.recapture();
    let (left, right) = both(&mut voice);
    near(
        left,
        0.5 * db(decay(4_800.0) + release(4_800.0) + decay(4_799.0)),
        1e-9,
    );
    near(right, 0.5 * db(release(9_599.0)), 1e-9);

    voice.resume(note(60), u7(127), Cents::new(0.0), None);
    let (left, right) = both(&mut voice);
    near(
        left,
        0.5 * db(decay(4_800.0) + release(4_800.0) + decay(4_800.0 + 4_799.0)),
        1e-9,
    );
    near(right, 0.5, 1e-9);
    voice.release();
    render(&mut voice, &bank, 48_000);
    assert!(voice.is_ended());
}

/// A linked pair: the left sample a sine of period 100 at root key 60, the right one the same
/// with root key 48, which gives both their pitch, an octave up.
///
/// Spec: sf2/7.10#22
#[test]
fn a_pair_plays_at_the_right_sample_s_pitch() {
    let points: Vec<i16> = (0..1000).map(sine_point).chain([0; 46]).collect();
    let header = |start, link, kind, original_key| Sample {
        points: [start, start + 1000, start + 100, start + 900],
        rate: 48_000,
        original_key,
        link,
        kind,
        ..Sample::default()
    };
    let hard = |side, index| zone([amount(PAN, side), amount(MODES, 1), sample(index)]);
    let mut pair = file(
        vec![zone([instrument(0)])],
        vec![hard(-500, 0), hard(500, 1)],
    );
    pair.smpl = Some(
        points
            .iter()
            .chain(&points)
            .flat_map(|p| p.to_le_bytes())
            .collect(),
    );
    pair.samples = vec![header(0, 1, 4, 60), header(1046, 0, 2, 48)];
    let bank = load(&pair);
    let mut voice = started(&bank, 60, &channel());
    let [left, right, ..] = render_with(&mut voice, &bank, &channel(), 24_000, 0.0, Mix::default());
    near(period(&left), 50.0, 1e-4);
    assert_eq!(left, right);
}

/// A bank that moves everything a period moves.
fn restless() -> Bank {
    tone(vec![
        amount(CUTOFF, 8000),
        amount(RESONANCE, 100),
        amount(MOD_ENV_TO_CUTOFF, 2000),
        amount(ATTACK_MOD, -2400),
        amount(MOD_LFO_TO_PITCH, 100),
        amount(MOD_LFO_TO_VOLUME, 50),
        amount(MOD_LFO_TO_CUTOFF, 500),
        amount(VIB_LFO_TO_PITCH, 50),
        amount(DECAY_VOL, -3000),
        amount(SUSTAIN_VOL, 100),
        amount(RELEASE_VOL, -2400),
        amount(REVERB, 300),
        amount(PAN, 100),
    ])
}

#[test]
fn the_frames_do_not_depend_on_how_they_are_cut() {
    let bank = restless();
    let cut = |length: usize| {
        let mut voice = started(&bank, 67, &channel());
        let mut frames: [Vec<f64>; 6] = Default::default();
        let mut done = 0;
        while done < 16_000 {
            if done == 8000 {
                voice.release();
            }
            let until = if done < 8000 { 8000 } else { 16_000 };
            let count = length.min(until - done);
            let next = render_with(&mut voice, &bank, &channel(), count, 0.0, Mix::default());
            for (plane, next) in frames.iter_mut().zip(next) {
                plane.extend(next);
            }
            done += count;
        }
        frames
    };
    let whole = cut(8000);
    for length in [1, 7, 64, 500] {
        assert!(cut(length) == whole, "blocks of {length}");
    }
}

#[test]
fn a_voice_does_not_allocate() {
    let bank = restless();
    let channel = channel();
    let struck = strike(&bank, 67);
    let mut planes = [[0.0_f32; 512]; 6];
    let mut voice = Voice::new(VoiceSettings {
        sample_rate: SampleRate::HZ_48000,
    });
    // A vibrato delay that changes before the vibrato starts makes its LFO again.
    let later = |added| Mix {
        vibrato_delay: Samples::new(added),
        ..Mix::default()
    };
    let window = Window::new();
    assert_no_alloc(|| {
        voice.start(&bank, struck, &channel);
        for block in 0..20 {
            let [a, b, c, d, e, f] = &mut planes;
            let out = Outputs {
                dry: [a, b],
                reverb: [c, d],
                chorus: [e, f],
            };
            let mix = later(if block < 4 { 4_000 } else { 8_000 });
            voice.render(&bank, [&window; 2], &channel, Cents::new(0.0), mix, out);
            if block == 0 {
                // In its decay, 6 dB down, above the sustain of 10: the pedal catches it.
                voice.release();
                voice.recapture();
            }
            if block == 10 {
                voice.release();
                voice.recapture();
                voice.damp();
                voice.recapture();
            }
        }
    });
    assert!(voice.is_ended());
    assert!(planes[0].iter().any(|&x| x != 0.0));
}

/// A region of another bank sounds nothing.
#[test]
fn a_region_the_bank_does_not_have_sounds_nothing() {
    let two = load(&file(
        vec![zone([instrument(0)])],
        vec![zone([sample(0)]), zone([sample(0)])],
    ));
    let one = constant(instant());
    let mut struck = strike(&two, 60);
    struck.region = sounding(&two, 60, 127)[1];
    let mut voice = Voice::new(VoiceSettings {
        sample_rate: SampleRate::HZ_48000,
    });
    voice.start(&one, struck, &channel());
    assert!(voice.is_ended());
    assert_eq!(render(&mut voice, &one, 8), [0.0; 8]);
}
