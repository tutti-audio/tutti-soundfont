//! Presets, instruments, zones and generators.

use crate::{one_ignored, read, refused};
use tutti_midi1::U7;
use tutti_midi1::channel_voice::NoteNumber;
use tutti_soundfont_file::{
    ChunkId, ExclusiveClass, Ignored, KeyRange, Level, SampleGenerators, SampleMode,
    ValueGenerator, ValueGenerators, VelocityRange,
};
use tutti_soundfont_file_testing::{
    Bank, Generator, Instrument, Preset, Zone, amount, instrument, keys, modulator, sample,
    velocities, zone,
};

const PRESET: Level = Level::Preset;
const INSTRUMENT: Level = Level::Instrument;

/// The default bank with the instrument's zones.
fn with_instrument(zones: Vec<Zone>) -> Bank {
    let mut bank = Bank::default();
    bank.instruments[0].zones = zones;
    bank
}

/// The default bank with the preset's zones.
fn with_preset(zones: Vec<Zone>) -> Bank {
    let mut bank = Bank::default();
    bank.presets[0].zones = zones;
    bank
}

fn note(number: u8) -> NoteNumber {
    NoteNumber::new(number).unwrap()
}

fn seven(value: u8) -> U7 {
    U7::new(value).unwrap()
}

fn key_range(low: u8, high: u8) -> Option<KeyRange> {
    KeyRange::new(note(low), note(high))
}

fn velocity_range(low: u8, high: u8) -> Option<VelocityRange> {
    VelocityRange::new(seven(low), seven(high))
}

/// The one instrument zone of `bank` and the one thing ignored.
#[track_caller]
fn instrument_zone(bank: &Bank) -> (tutti_soundfont_file::InstrumentZone, Ignored) {
    let (sf2, what) = one_ignored(bank);
    let [zone] = &sf2.instruments()[0].zones[..] else {
        panic!("one zone");
    };
    (zone.clone(), what)
}

fn stated(amounts: &ValueGenerators) -> Vec<(ValueGenerator, i16)> {
    amounts.iter().collect()
}

/// Spec: sf2/7.2#3
#[test]
fn a_preset_with_no_zone_is_ignored() {
    let mut bank = Bank::default();
    bank.presets.insert(
        0,
        Preset {
            name: "empty",
            ..Preset::default()
        },
    );
    let (sf2, what) = one_ignored(&bank);
    assert_eq!(what, Ignored::ZonelessPreset { record: 0 });
    let names: Vec<_> = sf2
        .presets()
        .iter()
        .map(|p| p.name.as_text().to_bytes())
        .collect();
    assert_eq!(names, [b"preset"]);
}

/// Spec: sf2/7.6#3
#[test]
fn an_instrument_with_no_zone_keeps_its_place() {
    let mut bank = Bank::default();
    bank.instruments.insert(0, Instrument::default());
    bank.presets[0].zones = vec![zone([instrument(1)])];
    let (sf2, what) = one_ignored(&bank);
    assert_eq!(what, Ignored::ZonelessInstrument { record: 0 });
    assert_eq!(sf2.instruments()[0].zones, []);
    let index = sf2.presets()[0].zones[0].instrument.get();
    assert_eq!(
        sf2.instruments()[index].name.as_text().to_bytes(),
        b"instrument"
    );
}

/// Spec: sf2/7.2#4, sf2/7.2#5, sf2/7.2#6, sf2/7.2#7
#[test]
fn every_preset_header_is_kept_as_written() {
    let mut bank = Bank::default();
    bank.presets[0].number = 500;
    bank.presets[0].bank = 300;
    bank.presets[0].reserved = [1, 2, 3];
    bank.presets.push(bank.presets[0].clone());
    let sf2 = read(&bank);
    assert_eq!(sf2.ignored(), []);
    let [first, second] = sf2.presets() else {
        panic!("the terminal header is not a preset");
    };
    assert_eq!(first, second);
    assert_eq!((first.number, first.bank), (500, 300));
    assert_eq!((first.library, first.genre, first.morphology), (1, 2, 3));
}

/// Spec: sf2/7.6#4, sf2/7.10#10
#[test]
fn orphans_are_kept() {
    let mut bank = Bank::default();
    bank.instruments.push(bank.instruments[0].clone());
    bank.samples.push(bank.samples[0]);
    let sf2 = read(&bank);
    assert_eq!((sf2.instruments().len(), sf2.samples().len()), (2, 2));
    assert_eq!(sf2.ignored(), []);
}

#[test]
fn records_no_header_reaches_are_listed() {
    // A first preset of one zone, which the header's index is then moved past.
    let mut riff = with_preset(vec![zone([amount(17, 1), instrument(0)])]).riff();
    riff.data_mut(b"phdr")[24] = 1;
    let sf2 = tutti_soundfont_file::parse(riff.bytes().leak()).unwrap();
    let unreferenced = |chunk: &[u8; 4], records| Ignored::Unreferenced {
        chunk: ChunkId(*chunk),
        records,
    };
    assert_eq!(
        sf2.ignored(),
        [
            Ignored::ZonelessPreset { record: 0 },
            unreferenced(b"pbag", 1),
            unreferenced(b"pgen", 2),
        ]
    );
}

/// Spec: sf2/7.3#2, sf2/7.7#2
#[test]
fn a_first_zone_without_the_terminal_generator_is_global() {
    let mut bank = with_instrument(vec![zone([keys(1, 2), amount(17, 3)]), zone([sample(0)])]);
    bank.presets[0].zones = vec![
        zone([velocities(4, 5), amount(52, 6)]),
        zone([instrument(0)]),
    ];
    let sf2 = read(&bank);
    assert_eq!(sf2.ignored(), []);
    let inner = sf2.instruments()[0].global.as_ref().unwrap();
    assert_eq!(inner.keys, key_range(1, 2));
    assert_eq!(stated(&inner.generators), [(ValueGenerator::Pan, 3)]);
    let outer = sf2.presets()[0].global.as_ref().unwrap();
    assert_eq!(outer.velocities, velocity_range(4, 5));
    assert_eq!(stated(&outer.generators), [(ValueGenerator::FineTune, 6)]);
    assert_eq!(sf2.presets()[0].zones.len(), 1);
    assert_eq!(sf2.instruments()[0].zones.len(), 1);
}

/// Spec: sf2/7.3#3, sf2/7.7#3, sf2/10.6#1
#[test]
fn a_later_zone_or_a_lone_one_without_the_terminal_generator_is_ignored() {
    let bank = with_instrument(vec![zone([sample(0)]), zone([amount(17, 3)])]);
    let (kept, what) = instrument_zone(&bank);
    let lost = |level, record| Ignored::ZoneWithoutTerminal { level, record };
    assert_eq!(what, lost(INSTRUMENT, 1));
    assert_eq!(stated(&kept.generators), []);

    let (sf2, what) = one_ignored(&with_preset(vec![zone([amount(17, 3)])]));
    assert_eq!(what, lost(PRESET, 0));
    let preset = &sf2.presets()[0];
    assert!(preset.global.is_none() && preset.zones.is_empty());
}

/// Spec: sf2/7.3#4, sf2/7.7#3
#[test]
fn an_empty_global_zone_is_ignored() {
    let empty = |level| Ignored::EmptyGlobalZone { level, record: 0 };
    let bank = with_instrument(vec![Zone::default(), zone([sample(0)])]);
    let (sf2, what) = one_ignored(&bank);
    assert_eq!(what, empty(INSTRUMENT));
    assert_eq!(sf2.instruments()[0].global, None);
    let bank = with_preset(vec![Zone::default(), zone([instrument(0)])]);
    let (sf2, what) = one_ignored(&bank);
    assert_eq!(what, empty(PRESET));
    assert_eq!(sf2.presets()[0].global, None);

    // Modulators alone are something.
    let only_modulators = Zone {
        generators: vec![],
        modulators: vec![modulator(2, 48, 1)],
    };
    let sf2 = read(&with_instrument(vec![only_modulators, zone([sample(0)])]));
    let global = sf2.instruments()[0].global.as_ref().unwrap();
    assert_eq!((global.modulators.len(), sf2.ignored()), (1, &[][..]));
}

/// Spec: sf2/7.5#4
#[test]
fn generators_after_the_terminal_one_are_ignored() {
    // The second names no sample: it is after the terminal one, so it names nothing.
    for after in [amount(17, 3), sample(9)] {
        let (kept, what) = instrument_zone(&with_instrument(vec![zone([sample(0), after])]));
        let level = INSTRUMENT;
        assert_eq!(what, Ignored::GeneratorAfterTerminal { level, record: 1 });
        assert_eq!((kept.sample.get(), stated(&kept.generators)), (0, vec![]));
    }
}

/// Spec: sf2/7.5#2, sf2/7.5#3, sf2/4.5#1
#[test]
fn a_range_out_of_its_place_is_ignored() {
    let ranged = |generators: Vec<Generator>| {
        with_instrument(vec![zone(generators.into_iter().chain([sample(0)]))])
    };
    let good = read(&ranged(vec![keys(1, 2), velocities(3, 4)]));
    let inner = &good.instruments()[0].zones[0];
    assert_eq!(good.ignored(), []);
    assert_eq!(inner.keys, key_range(1, 2));
    assert_eq!(inner.velocities, velocity_range(3, 4));

    let misplaced = |record| Ignored::MisplacedRange {
        level: INSTRUMENT,
        record,
    };
    let (kept, what) = instrument_zone(&ranged(vec![amount(17, 0), keys(1, 2)]));
    assert_eq!((kept.keys, what), (None, misplaced(1)));
    let (kept, what) = instrument_zone(&ranged(vec![amount(17, 0), velocities(3, 4)]));
    assert_eq!((kept.velocities, what), (None, misplaced(1)));
    let (kept, what) = instrument_zone(&ranged(vec![keys(1, 2), keys(3, 4)]));
    assert_eq!((kept.keys, what), (key_range(1, 2), misplaced(1)));
}

/// Spec: sf2/7.5#5
#[test]
fn the_later_of_two_generators_stands() {
    let pair = [amount(17, 1), amount(17, 2), sample(0)];
    let (kept, what) = instrument_zone(&with_instrument(vec![zone(pair)]));
    let level = INSTRUMENT;
    assert_eq!(what, Ignored::RepeatedGenerator { level, record: 0 });
    assert_eq!(stated(&kept.generators), [(ValueGenerator::Pan, 2)]);

    // The earlier is ignored even when the later is then illegal.
    let pair = [amount(57, 5), amount(57, 200), sample(0)];
    let sf2 = read(&with_instrument(vec![zone(pair)]));
    assert_eq!(
        sf2.ignored(),
        [
            Ignored::RepeatedGenerator { level, record: 0 },
            Ignored::IllegalAmount { level, record: 1 },
        ]
    );
}

/// Spec: sf2/8.1.2#1, sf2/7.5#6, sf2/10.3#1
#[test]
fn an_unused_or_undefined_generator_is_ignored() {
    for operator in [14, 18, 19, 20, 42, 49, 55, 59, 60, 61, 1000] {
        let generators = [amount(operator, 1), amount(17, 2), sample(0)];
        let (kept, what) = instrument_zone(&with_instrument(vec![zone(generators)]));
        let level = INSTRUMENT;
        assert_eq!(what, Ignored::UnknownGenerator { level, record: 0 });
        assert_eq!(stated(&kept.generators), [(ValueGenerator::Pan, 2)]);
    }
}

/// Spec: sf2/8.5#1, sf2/10.7#1
#[test]
fn a_generator_at_the_wrong_level_is_ignored() {
    let wrong = |level| Ignored::WrongLevelGenerator { level, record: 0 };
    for operator in [0, 1, 2, 3, 4, 12, 45, 46, 47, 50, 53, 54, 57, 58] {
        let bank = with_preset(vec![zone([amount(operator, 1), instrument(0)])]);
        let (sf2, what) = one_ignored(&bank);
        assert_eq!(what, wrong(PRESET), "{operator}");
        assert_eq!(stated(&sf2.presets()[0].zones[0].generators), []);
    }
    let bank = with_instrument(vec![zone([instrument(0), sample(0)])]);
    assert_eq!(instrument_zone(&bank).1, wrong(INSTRUMENT));
}

/// Spec: sf2/8.1.2#5
#[test]
fn sample_modes_in_a_global_zone_is_ignored() {
    let global = zone([amount(54, 1), amount(17, 2)]);
    let (sf2, what) = one_ignored(&with_instrument(vec![global, zone([sample(0)])]));
    let level = INSTRUMENT;
    assert_eq!(what, Ignored::WrongLevelGenerator { level, record: 0 });
    let global = sf2.instruments()[0].global.as_ref().unwrap();
    assert_eq!(global.sample_generators, SampleGenerators::default());
}

/// Spec: sf2/8.1.2#2
#[test]
fn sample_modes_reads_its_two_low_bits() {
    for (value, mode) in [
        (0, SampleMode::NoLoop),
        (1, SampleMode::Continuous),
        (2, SampleMode::NoLoop),
        (3, SampleMode::UntilRelease),
        (5, SampleMode::Continuous),
    ] {
        let sf2 = read(&with_instrument(vec![zone([amount(54, value), sample(0)])]));
        let generators = sf2.instruments()[0].zones[0].sample_generators;
        assert_eq!(generators.mode, Some(mode), "{value}");
    }
}

/// Spec: sf2/8.1.2#3, sf2/8.1.2#4
#[test]
fn a_stated_none_is_told_from_nothing_stated() {
    let none = [
        amount(46, -1),
        amount(47, -1),
        amount(57, 0),
        amount(58, -1),
    ];
    let sf2 = read(&with_instrument(vec![zone(
        none.into_iter().chain([sample(0)]),
    )]));
    let expected = SampleGenerators {
        key: Some(None),
        velocity: Some(None),
        exclusive_class: Some(None),
        root_key: Some(None),
        ..SampleGenerators::default()
    };
    assert_eq!(sf2.instruments()[0].zones[0].sample_generators, expected);
    assert_eq!(sf2.ignored(), []);
}

#[test]
fn each_sample_generator_lands_in_its_field() {
    let generators = [0, 1, 2, 3, 4, 12, 45, 50].map(|op| amount(op, -(op.cast_signed())));
    let substitutes = [
        amount(46, 61),
        amount(47, 62),
        amount(57, 127),
        amount(58, 127),
    ];
    let all = generators.into_iter().chain(substitutes).chain([sample(0)]);
    let sf2 = read(&with_instrument(vec![zone(all)]));
    let expected = SampleGenerators {
        start: Some(0),
        end: Some(-1),
        loop_start: Some(-2),
        loop_end: Some(-3),
        start_coarse: Some(-4),
        end_coarse: Some(-12),
        loop_start_coarse: Some(-45),
        loop_end_coarse: Some(-50),
        key: Some(Some(note(61))),
        velocity: Some(Some(seven(62))),
        mode: None,
        exclusive_class: Some(ExclusiveClass::new(127)),
        root_key: Some(Some(note(127))),
    };
    assert_eq!(sf2.instruments()[0].zones[0].sample_generators, expected);
}

/// Spec: sf2/10.4#1
#[test]
fn an_illegal_amount_drops_its_generator() {
    let illegal = [
        keys(5, 4),
        keys(0, 128),
        velocities(9, 8),
        velocities(128, 128),
        amount(46, 128),
        amount(46, -2),
        amount(47, 128),
        amount(57, 128),
        amount(57, -1),
        amount(58, 128),
    ];
    for generator in illegal {
        let bank = with_instrument(vec![zone([generator, sample(0)])]);
        let (kept, what) = instrument_zone(&bank);
        let level = INSTRUMENT;
        assert_eq!(what, Ignored::IllegalAmount { level, record: 0 });
        assert_eq!(kept.sample_generators, SampleGenerators::default());
        assert_eq!((kept.keys, kept.velocities), (None, None));
    }
}

/// Spec: sf2/10.5#1
#[test]
fn an_amount_outside_its_range_is_kept() {
    let generators = [amount(34, 30_000), amount(17, -600), sample(0)];
    let sf2 = read(&with_instrument(vec![zone(generators)]));
    let amounts = &sf2.instruments()[0].zones[0].generators;
    assert_eq!(amounts.get(ValueGenerator::AttackVolEnv), Some(30_000));
    assert_eq!(amounts.get(ValueGenerator::Pan), Some(-600));
    assert_eq!(sf2.ignored(), []);
}

/// Spec: sf2/8.1.3#1
#[test]
fn each_value_generator_has_the_default_and_range_of_the_summary() {
    use ValueGenerator as G;
    let numbers: Vec<u16> = G::ALL.iter().map(|&g| g as u16).collect();
    let expected: Vec<u16> = (5..=11)
        .chain([13, 15, 16, 17])
        .chain(21..=40)
        .chain([48, 51, 52, 56])
        .collect();
    assert_eq!(numbers, expected);
    let of = |g: G| (g.default_amount(), *g.range().start(), *g.range().end());
    for (generator, row) in [
        (G::ModLfoToPitch, (0, -12_000, 12_000)),
        (G::InitialFilterFc, (13_500, 1_500, 13_500)),
        (G::InitialFilterQ, (0, 0, 960)),
        (G::ModLfoToVolume, (0, -960, 960)),
        (G::Pan, (0, -500, 500)),
        (G::DelayModLfo, (-12_000, -12_000, 5_000)),
        (G::FreqVibLfo, (0, -16_000, 4_500)),
        (G::SustainModEnv, (0, 0, 1_000)),
        (G::AttackVolEnv, (-12_000, -12_000, 8_000)),
        (G::SustainVolEnv, (0, 0, 1_440)),
        (G::KeynumToVolEnvDecay, (0, -1_200, 1_200)),
        (G::CoarseTune, (0, -120, 120)),
        (G::FineTune, (0, -99, 99)),
        (G::ScaleTuning, (100, 0, 1_200)),
    ] {
        assert_eq!(of(generator), row, "{generator:?}");
    }
}

#[test]
fn a_range_holds_its_ends() {
    let range = key_range(10, 20).unwrap();
    assert!(range.contains(note(10)) && range.contains(note(20)));
    assert!(!range.contains(note(9)) && !range.contains(note(21)));
    assert_eq!(
        range.intersect(key_range(20, 30).unwrap()),
        key_range(20, 20)
    );
    assert_eq!(range.intersect(key_range(21, 30).unwrap()), None);
    assert_eq!(key_range(2, 1), None);
    assert_eq!(VelocityRange::FULL.end(), seven(127));
}

/// One zone about as long as its indices allow (16 bits for generators, 15 for a link), so that
/// work that is quadratic or worse in a zone's records shows as a hang.
#[test]
fn a_zone_as_long_as_the_format_allows_is_read() {
    let count = 64_000_u16;
    let mut inner = zone((0..count / 2).map(|_| keys(0, 1)));
    inner
        .generators
        .extend((0..count / 2).map(|_| velocities(0, 1)));
    inner.generators.push(sample(0));
    // A chain of links that ends past the zone, so that each one falls with the next.
    inner.modulators = (0..count / 2)
        .map(|at| modulator(127, 0x8000 | (at + 1), 1))
        .collect();
    let sf2 = read(&with_instrument(vec![inner]));
    assert_eq!(sf2.instruments()[0].zones[0].modulators, []);
}

#[test]
fn a_file_that_is_refused_names_why() {
    let message = refused(b"RIFF\x04\0\0\0WAVE").to_string();
    assert_eq!(message, "the RIFF form is not sfbk");
}
