//! A generator's value for a note: the modulators, how the levels' modulators merge, the default
//! ones and the NRPN offsets. Each expected figure is a formula of the specification worked here.

use tutti_midi1::control_change::ControllerNumber;
use tutti_midi1::parameter_number::Nrpn;
use tutti_midi1::{U7, U14};
use tutti_soundfont::{Bank, BankError, NoteSources};
use tutti_soundfont_file::ValueGenerator as G;
use tutti_soundfont_file_testing::{Modulator, amount, instrument, modulator, sample, zone};
use tutti_ump::controller_state::{ControllerState, InitialValues};
use tutti_ump::midi2::ControlValue;
use tutti_units::{Bipolar, Cents, Normalized, Semitones};

use crate::{file, layer, load, note};

const VELOCITY: u16 = 0x0502;
const MOD_LFO_TO_PITCH: u16 = 5;
const ATTENUATION: u16 = 48;
const PAN: u16 = 17;
const CUTOFF: u16 = 8;
/// Controller 20, which no default modulator reads; the flags are added.
const CC20: u16 = 0x0094;
const NEGATIVE: u16 = 0x0100;
const BIPOLAR: u16 = 0x0200;
const CONCAVE: u16 = 0x0400;
const CONVEX: u16 = 0x0800;
const SWITCH: u16 = 0x0C00;
const LINK_SOURCE: u16 = 127;
const TO_LINK: u16 = 0x8000;
const ABSOLUTE: u16 = 2;

pub(crate) fn u7(value: u8) -> U7 {
    U7::new(value).unwrap()
}

/// A channel on which no default modulator gives anything but the velocity's.
pub(crate) fn channel() -> ControllerState {
    let mut channel = ControllerState::new(InitialValues {
        volume: u7(100),
        pan: u7(64),
        expression: u7(127),
        reverb_send: u7(40),
        chorus_send: u7(0),
        bend_range: Semitones::new(2.0),
        modulation_range: Cents::new(50.0),
    });
    for (number, value) in [(7, 127), (10, 64), (11, 127), (91, 0), (93, 0)] {
        send(&mut channel, number, value);
    }
    channel
}

pub(crate) fn send(channel: &mut ControllerState, number: u8, value: u8) {
    channel.control_midi1(ControllerNumber::new(number).unwrap(), u7(value));
}

/// Key 60 at full velocity, which the velocity's default modulators leave alone but for the
/// cutoff.
fn struck(velocity: u8) -> NoteSources {
    NoteSources {
        key: note(60),
        velocity: u7(velocity),
        pressure: U7::MIN,
    }
}

/// A bank whose one instrument zone has these modulators.
fn with(modulators: Vec<Modulator>) -> Bank {
    let mut own = zone([sample(0)]);
    own.modulators = modulators;
    load(&file(vec![zone([instrument(0)])], vec![own]))
}

/// What `bank`'s one layer gives `generator` for a full-velocity note on `channel`.
fn value(bank: &Bank, generator: G, channel: &ControllerState) -> f64 {
    layer(bank).value(generator, struck(127), channel)
}

#[track_caller]
fn close(got: f64, expected: f64) {
    assert!((got - expected).abs() < 1e-9, "{got} is not {expected}");
}

/// §9.5.2: 96 dB of the squared amplitude.
fn concave(p: f64) -> f64 {
    (-(40.0 / 96.0) * (1.0 - p).log10()).min(1.0)
}

/// Spec: sf2/8.2#14, sf2/8.2#15, sf2/8.2#16, sf2/8.2#17, sf2/8.2#18, sf2/9.5.3#1
#[test]
fn every_direction_polarity_and_type_maps_as_its_formula() {
    for flags in (0..16).map(|bits| bits << 8) {
        let bank = with(vec![modulator(CC20 | flags, MOD_LFO_TO_PITCH, 1000)]);
        let falling = flags & NEGATIVE != 0;
        let bipolar = flags & BIPOLAR != 0;
        for v in [0, 1, 32, 63, 64, 100, 126, 127] {
            let mut channel = channel();
            send(&mut channel, 20, v);
            let v = f64::from(v);
            // From -1 to 1 about the centre, rising or falling.
            let signed = (v / 64.0 - 1.0) * if falling { -1.0 } else { 1.0 };
            let travel = if falling { 127.0 - v } else { v };
            let curved = |shape: &dyn Fn(f64) -> f64| {
                if bipolar {
                    shape(signed.abs()) * if signed < 0.0 { -1.0 } else { 1.0 }
                } else {
                    shape(travel / 127.0)
                }
            };
            let expected = match flags & SWITCH {
                0 if bipolar => signed,
                0 => travel / 128.0,
                CONCAVE => curved(&concave),
                CONVEX => curved(&|p| 1.0 - concave(1.0 - p)),
                _ if (v >= 64.0) != falling => 1.0,
                _ if bipolar => -1.0,
                _ => 0.0,
            };
            close(value(&bank, G::ModLfoToPitch, &channel), 1000.0 * expected);
        }
    }
}

/// Spec: sf2/8.2#10, sf2/8.2#11, sf2/8.2#12, sf2/8.2#13
#[test]
fn each_source_reads_the_note_or_its_channel() {
    let mut channel = channel();
    send(&mut channel, 20, 10);
    channel.set_pressure(Normalized::clamped(1.0));
    channel.set_wheel(Bipolar::clamped(-1.0));
    let note = NoteSources {
        key: note(36),
        velocity: u7(72),
        pressure: u7(99),
    };
    // The source word, and what it reads of 128 (or of 16384, for the wheel). The default
    // modulators' own destinations are left alone.
    for (source, read) in [
        (2, 72.0 / 128.0),
        (3, 36.0 / 128.0),
        (10, 99.0 / 128.0),
        (13, 127.0 / 128.0),
        (14, 0.0),
        (16, 2.0 / 128.0),
        (CC20, 10.0 / 128.0),
        // No controller is 1, whatever its flags say.
        (0, 1.0),
        (NEGATIVE | BIPOLAR, 1.0),
    ] {
        let bank = with(vec![modulator(source, MOD_LFO_TO_PITCH, 1280)]);
        let got = layer(&bank).value(G::ModLfoToPitch, note, &channel);
        close(got, 1280.0 * read);
    }
    channel.set_wheel(Bipolar::clamped(1.0));
    let bank = with(vec![modulator(14 | BIPOLAR, MOD_LFO_TO_PITCH, 8192)]);
    close(value(&bank, G::ModLfoToPitch, &channel), 8191.0);
}

/// Spec: sf2/9.5#10, sf2/8.3#10
#[test]
fn the_amount_source_scales_and_the_transform_folds() {
    let mut scaled = modulator(CC20, MOD_LFO_TO_PITCH, 1000);
    scaled.amount_source = 2;
    let mut channel = channel();
    send(&mut channel, 20, 32);
    let bank = with(vec![scaled]);
    let got = layer(&bank).value(G::ModLfoToPitch, struck(96), &channel);
    close(got, 1000.0 * (32.0 / 128.0) * (96.0 / 128.0));

    let mut folded = modulator(CC20 | BIPOLAR, MOD_LFO_TO_PITCH, 1000);
    let linear = with(vec![folded]);
    close(value(&linear, G::ModLfoToPitch, &channel), -500.0);
    folded.transform = ABSOLUTE;
    close(
        value(&with(vec![folded]), G::ModLfoToPitch, &channel),
        500.0,
    );
}

/// Spec: sf2/9.5.4#1
#[test]
fn linked_modulators_are_summed_into_their_target_s_source() {
    let mut channel = channel();
    send(&mut channel, 20, 64);
    send(&mut channel, 21, 32);
    send(&mut channel, 22, 16);
    // The first takes the second and the third; the second takes the fourth.
    let bank = with(vec![
        modulator(LINK_SOURCE, MOD_LFO_TO_PITCH, 100),
        modulator(LINK_SOURCE, TO_LINK, 2),
        modulator(0x0095, TO_LINK, 8),
        modulator(0x0096, TO_LINK | 1, 16),
    ]);
    let second = 2.0 * (16.0 * (16.0 / 128.0));
    let third = 8.0 * (32.0 / 128.0);
    close(
        value(&bank, G::ModLfoToPitch, &channel),
        100.0 * (second + third),
    );
}

#[test]
fn a_chain_of_more_than_the_longest_is_refused() {
    let chain = |length: u16| {
        let mut own = zone([sample(0)]);
        own.modulators = (0..length)
            .map(|at| {
                let source = if at + 1 == length { CC20 } else { LINK_SOURCE };
                let to = if at == 0 {
                    MOD_LFO_TO_PITCH
                } else {
                    TO_LINK | (at - 1)
                };
                modulator(source, to, 1)
            })
            .collect();
        let bytes = file(vec![zone([instrument(0)])], vec![own]).bytes();
        Bank::new(&tutti_soundfont_file::parse(&bytes).unwrap()).map(drop)
    };
    let longest = u16::try_from(Bank::LONGEST_CHAIN).unwrap();
    assert_eq!(chain(longest), Ok(()));
    assert_eq!(chain(longest + 1), Err(BankError::LinkChain));
}

/// The velocity modulator of §8.4.1 gives `-400 * log10(v / 127)` centibels, to 960.
///
/// Spec: sf2/8.4#1, sf2/8.4#2
#[test]
fn velocity_attenuates_and_darkens_by_default() {
    let bank = with(vec![]);
    let layer = layer(&bank);
    for v in [1, 2, 32, 64, 100, 127] {
        let expected = (-400.0 * (f64::from(v) / 127.0).log10()).min(960.0);
        close(
            layer.value(G::InitialAttenuation, struck(v), &channel()),
            expected,
        );
        let cutoff = 13_500.0 - 2400.0 * (f64::from(127 - v) / 128.0);
        close(
            layer.value(G::InitialFilterFc, struck(v), &channel()),
            cutoff,
        );
    }
}

/// Spec: sf2/8.4#3, sf2/8.4#4, sf2/8.4#5, sf2/8.4#6, sf2/8.4#7, sf2/8.4#8, sf2/8.4#9
#[test]
fn the_channel_s_controllers_act_by_default() {
    let bank = with(vec![]);
    let at = |generator, number, sent| {
        let mut channel = channel();
        send(&mut channel, number, sent);
        value(&bank, generator, &channel)
    };
    let mut pressed = channel();
    pressed.set_pressure(Normalized::clamped(1.0));
    close(
        value(&bank, G::VibLfoToPitch, &pressed),
        50.0 * 127.0 / 128.0,
    );
    close(at(G::VibLfoToPitch, 1, 64), 25.0);
    let half = -400.0 * (64.0_f64 / 127.0).log10();
    close(at(G::InitialAttenuation, 7, 64), half);
    close(at(G::InitialAttenuation, 11, 64), half);
    close(at(G::InitialAttenuation, 7, 0), 960.0);
    close(at(G::Pan, 10, 64), 0.0);
    close(at(G::Pan, 10, 32), -500.0);
    close(at(G::Pan, 10, 96), 500.0);
    // 1000 reaches the range's ends half way to the controller's.
    close(at(G::Pan, 10, 80), 250.0);
    close(at(G::Pan, 10, 0), -500.0);
    close(at(G::ReverbEffectsSend, 91, 64), 100.0);
    close(at(G::ChorusEffectsSend, 93, 32), 50.0);
}

/// Spec: sf2/9.5#11
#[test]
fn an_instrument_modulator_replaces_the_identical_one_only() {
    let shared = zone([]);
    let mut shared = shared;
    shared.modulators = vec![
        modulator(VELOCITY, ATTENUATION, 100),
        modulator(CC20, MOD_LFO_TO_PITCH, 7),
    ];
    let mut own = zone([sample(0)]);
    own.modulators = vec![modulator(CC20, MOD_LFO_TO_PITCH, 100)];
    let bank = load(&file(vec![zone([instrument(0)])], vec![shared, own]));
    let mut channel = channel();
    send(&mut channel, 20, 64);
    // The global zone's in place of the default, the local zone's in place of the global.
    let soft = layer(&bank).value(G::InitialAttenuation, struck(1), &channel);
    close(soft, 100.0 * concave(126.0 / 127.0));
    close(value(&bank, G::ModLfoToPitch, &channel), 50.0);

    // One that differs in its transform is another modulator, beside the default.
    let mut other = modulator(VELOCITY, ATTENUATION, 100);
    other.transform = ABSOLUTE;
    let got = layer(&with(vec![other])).value(G::InitialAttenuation, struck(64), &channel);
    close(
        got,
        -(960.0 + 100.0) * (40.0 / 96.0) * (64.0_f64 / 127.0).log10(),
    );
}

/// Spec: sf2/9.5#12, sf2/9.5#13
#[test]
fn a_preset_modulator_adds_its_amount_to_the_identical_one() {
    let mut shared = zone([]);
    shared.modulators = vec![modulator(CC20, MOD_LFO_TO_PITCH, 1000)];
    let mut over = zone([instrument(0)]);
    over.modulators = vec![modulator(CC20, MOD_LFO_TO_PITCH, 40)];
    let mut own = zone([sample(0)]);
    own.modulators = vec![modulator(CC20, MOD_LFO_TO_PITCH, 100)];
    let mut channel = channel();
    send(&mut channel, 20, 64);
    let bank = load(&file(vec![shared.clone(), over], vec![own]));
    // The local preset zone's in place of the global one's, added to the instrument's.
    close(value(&bank, G::ModLfoToPitch, &channel), 70.0);

    // With no instrument modulator like it, it is one more.
    let bank = load(&file(
        vec![shared, zone([instrument(0)])],
        vec![zone([sample(0)])],
    ));
    close(value(&bank, G::ModLfoToPitch, &channel), 500.0);
}

#[test]
fn modulators_fed_differently_do_not_share_an_amount() {
    let linked = |feeder| {
        vec![
            modulator(LINK_SOURCE, MOD_LFO_TO_PITCH, 100),
            modulator(feeder, TO_LINK, 8),
        ]
    };
    let mut channel = channel();
    send(&mut channel, 20, 64);
    send(&mut channel, 21, 32);
    let merged = |preset, own_modulators| {
        let mut over = zone([instrument(0)]);
        over.modulators = preset;
        let mut own = zone([sample(0)]);
        own.modulators = own_modulators;
        value(
            &load(&file(vec![over], vec![own])),
            G::ModLfoToPitch,
            &channel,
        )
    };
    // Fed alike, 200 of 4 (8 halves). Fed differently, 100 of 4 and 100 of 2.
    close(merged(linked(CC20), linked(CC20)), 800.0);
    close(merged(linked(0x0095), linked(CC20)), 600.0);
}

/// Spec: sf2/10.5#11
#[test]
fn a_value_out_of_range_takes_the_nearest_of_the_range() {
    let bank = load(&file(
        vec![zone([amount(PAN, 400), instrument(0)])],
        vec![zone([
            amount(PAN, 400),
            amount(ATTENUATION, -100),
            sample(0),
        ])],
    ));
    close(value(&bank, G::Pan, &channel()), 500.0);
    close(value(&bank, G::InitialAttenuation, &channel()), 0.0);
}

/// Spec: sf2/9.6#10, sf2/9.6#11, sf2/9.6#12
#[test]
fn an_nrpn_offset_adds_to_a_generator_within_its_reach() {
    let bank = load(&file(
        vec![zone([instrument(0)])],
        vec![zone([amount(CUTOFF, 1500), sample(0)])],
    ));
    let sent = |generator: G, offset: i32| {
        let mut channel = channel();
        let nrpn = Nrpn::new(u7(120), u7(generator as u8));
        let data = U14::new(u16::try_from(8192 + offset).unwrap()).unwrap();
        channel.set_assignable(nrpn, ControlValue::from(data));
        value(&bank, generator, &channel)
    };
    close(sent(G::Pan, 137), 137.0);
    close(sent(G::InitialFilterFc, 100), 1600.0);
    // The cutoff's 12000 cents are halved to 6000.
    close(sent(G::InitialFilterFc, 8191), 7500.0);
    close(sent(G::ScaleTuning, -40), 100.0);
}
