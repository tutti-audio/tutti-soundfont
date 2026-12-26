//! A bank's regions: how presets lie over instruments, what of each sample plays and how linked
//! samples pair. Each expected figure is read off the specification's rules.

mod loader;
mod modulators;
#[cfg(feature = "sf3")]
mod sf3;
#[cfg(feature = "std")]
mod streamed;
mod voice;

#[global_allocator]
static ALLOCATOR: assert_no_alloc::AllocDisabler = assert_no_alloc::AllocDisabler;

use tutti_dsp_sample::LoopMode;
use tutti_midi1::U7;
use tutti_midi1::channel_voice::NoteNumber;
#[cfg(not(feature = "sf3"))]
use tutti_soundfont::BankError;
use tutti_soundfont::{Bank, Layer, PresetBank, RegionId, SamplePoints};
use tutti_soundfont_file::ValueGenerator as G;
use tutti_soundfont_file_testing::{
    Bank as File, Instrument, Preset, Sample, Zone, amount, instrument, keys, sample, velocities,
    version, zone,
};

const ATTENUATION: u16 = 48;
const ATTACK_VOL: u16 = 34;
const PAN: u16 = 17;
const KEYNUM: u16 = 46;
const VELOCITY: u16 = 47;
const MODES: u16 = 54;
const ROOT_KEY: u16 = 58;

fn load(file: &File) -> Bank {
    Bank::new(&tutti_soundfont_file::parse(&file.bytes()).expect("a sound file")).expect("a bank")
}

fn note(key: u8) -> NoteNumber {
    NoteNumber::new(key).unwrap()
}

fn velocity(value: u8) -> U7 {
    U7::new(value).unwrap()
}

/// The regions the bank's first preset sounds for `key` at `at`.
fn sounding(bank: &Bank, key: u8, at: u8) -> Vec<RegionId> {
    let preset = bank.presets().next().expect("a preset").id;
    bank.regions(preset, note(key), velocity(at)).collect()
}

/// The one layer of the one region that key 60 at velocity 100 sounds.
fn layer(bank: &Bank) -> Layer {
    let regions = sounding(bank, 60, 100);
    assert_eq!(regions.len(), 1, "one region");
    bank.region(regions[0]).layers()[0].clone()
}

/// A file of one preset and one instrument with these zones.
fn file(preset: Vec<Zone>, zones: Vec<Zone>) -> File {
    File {
        presets: vec![Preset {
            name: "preset",
            zones: preset,
            ..Preset::default()
        }],
        instruments: vec![Instrument {
            name: "instrument",
            zones,
        }],
        ..File::default()
    }
}

/// A file whose one instrument zone states `generators` over `header`, on `points` points of
/// sample data.
fn sampled(
    header: Sample,
    points: usize,
    generators: Vec<tutti_soundfont_file_testing::Generator>,
) -> File {
    let mut generators = generators;
    generators.push(sample(0));
    let mut file = file(vec![zone([instrument(0)])], vec![zone(generators)]);
    file.smpl = Some(vec![0; points * 2]);
    file.samples = vec![header];
    file
}

/// What plays of the sample and how it loops, in points.
fn played(layer: &Layer) -> (usize, usize, Option<(usize, usize)>, &'static str) {
    let layout = layer.layout();
    let region = layout.region();
    let (looped, mode) = match layout.loop_mode() {
        LoopMode::NoLoop => (None, "none"),
        LoopMode::Continuous(looped) => (Some(looped), "continuous"),
        LoopMode::UntilRelease(looped) => (Some(looped), "until release"),
    };
    let looped = looped.map(|l| (l.span().start.get(), l.span().end.get()));
    (region.start.get(), region.end.get(), looped, mode)
}

/// A preset is found by bank and program, the first of two that share them, and one numbered
/// past what MIDI can say is not found.
///
/// Spec: sf2/7.2#10, sf2/7.2#11
#[test]
fn a_preset_is_the_first_of_its_bank_and_program() {
    let numbered = |name, bank, number| Preset {
        name,
        bank,
        number,
        zones: vec![zone([instrument(0)])],
        ..Preset::default()
    };
    let file = File {
        presets: vec![
            numbered("first", 0, 5),
            numbered("second", 0, 5),
            numbered("drums", 128, 0),
            numbered("high program", 0, 200),
            numbered("high bank", 129, 1),
        ],
        ..File::default()
    };
    let bank = load(&file);
    let name = |of: u8, program: u8| {
        let of = PresetBank::new(of).unwrap();
        let id = bank.preset(of, velocity(program))?;
        let info = bank.presets().find(|p| p.id == id)?;
        Some(info.name.as_text().to_string())
    };
    assert_eq!(name(0, 5).as_deref(), Some("first"));
    assert_eq!(name(128, 0).as_deref(), Some("drums"));
    assert_eq!(name(0, 1), None);
    assert_eq!(bank.presets().len(), 5);
    assert_eq!(PresetBank::new(129), None);
}

/// Spec: sf2/9.4#1
#[test]
fn a_local_instrument_generator_replaces_the_global_one_and_the_default() {
    let bank = load(&file(
        vec![zone([instrument(0)])],
        vec![
            zone([amount(ATTENUATION, 100), amount(PAN, -50)]),
            zone([keys(0, 63), amount(ATTENUATION, 200), sample(0)]),
            zone([keys(64, 127), sample(0)]),
        ],
    ));
    let at = |key| bank.region(sounding(&bank, key, 100)[0]).layers()[0].clone();
    let (low, high) = (at(60), at(70));
    assert_eq!(low.sum(G::InitialAttenuation), 200);
    assert_eq!(high.sum(G::InitialAttenuation), 100);
    assert_eq!((low.sum(G::Pan), high.sum(G::Pan)), (-50, -50));
    assert_eq!(low.sum(G::ScaleTuning), 100);
    assert_eq!(low.sum(G::InitialFilterFc), 13_500);
}

/// The figures of §8.5: -12000 timecents by default and 1200 stated, each with 2400 added.
///
/// Spec: sf2/9.4#2
#[test]
fn a_preset_generator_adds_to_the_instrument_and_to_the_default() {
    let bank = load(&file(
        vec![zone([amount(ATTACK_VOL, 2400), instrument(0)])],
        vec![
            zone([keys(0, 63), sample(0)]),
            zone([keys(64, 127), amount(ATTACK_VOL, 1200), sample(0)]),
        ],
    ));
    let attack = |key| {
        let id = sounding(&bank, key, 100)[0];
        bank.region(id).layers()[0].sum(G::AttackVolEnv)
    };
    assert_eq!((attack(60), attack(70)), (-9600, 3600));
}

/// Spec: sf2/9.4#3
#[test]
fn a_local_preset_generator_replaces_the_global_one() {
    let bank = load(&file(
        vec![
            zone([amount(PAN, 100), amount(ATTENUATION, 30)]),
            zone([amount(PAN, 25), instrument(0)]),
        ],
        vec![zone([amount(PAN, -200), sample(0)])],
    ));
    let layer = layer(&bank);
    assert_eq!(layer.sum(G::Pan), -175);
    assert_eq!(layer.sum(G::InitialAttenuation), 30);
}

/// Spec: sf2/9.4#4, sf2/9.4#5
#[test]
fn preset_ranges_filter_instrument_ranges() {
    let bank = load(&file(
        vec![
            zone([velocities(10, 90)]),
            zone([keys(40, 60), instrument(0)]),
        ],
        vec![zone([keys(50, 70)]), zone([velocities(80, 127), sample(0)])],
    ));
    for (key, at, sounds) in [
        (50, 80, true),
        (60, 90, true),
        (49, 85, false),
        (61, 85, false),
        (55, 79, false),
        (55, 91, false),
    ] {
        assert_eq!(!sounding(&bank, key, at).is_empty(), sounds, "{key} {at}");
    }
    let region = bank.region(sounding(&bank, 55, 85)[0]);
    assert_eq!(
        (region.keys().start(), region.keys().end()),
        (note(50), note(60))
    );
    assert_eq!(
        (region.velocities().start(), region.velocities().end()),
        (velocity(80), velocity(90))
    );
}

/// Every key and velocity of a bank with global zones, overlapping ranges and two presets,
/// against a second walk of the model.
#[test]
fn every_key_and_velocity_sounds_what_a_walk_of_the_model_gives() {
    let mut file = file(
        vec![
            zone([amount(ATTENUATION, 5), keys(0, 100)]),
            zone([instrument(0)]),
            zone([
                keys(30, 90),
                velocities(1, 64),
                amount(ATTENUATION, 7),
                instrument(0),
            ]),
        ],
        vec![
            zone([amount(ATTENUATION, 100), velocities(20, 127)]),
            zone([keys(20, 40), sample(0)]),
            zone([
                keys(35, 120),
                velocities(0, 50),
                amount(ATTENUATION, 300),
                sample(0),
            ]),
        ],
    );
    file.presets.push(Preset {
        name: "other",
        number: 1,
        zones: vec![zone([keys(10, 20), instrument(0)])],
        ..Preset::default()
    });
    let bytes = file.bytes();
    let model = tutti_soundfont_file::parse(&bytes).unwrap();
    let bank = Bank::new(&model).unwrap();
    for (preset, info) in model.presets().iter().zip(bank.presets()) {
        for key in 0..128 {
            for at in 0..128 {
                let (key, at) = (note(key), velocity(at));
                let mut expected = Vec::new();
                for p in &preset.zones {
                    let global = preset.global.as_ref();
                    let instrument = &model[p.instrument];
                    let shared = instrument.global.as_ref();
                    for i in &instrument.zones {
                        let keys = [
                            p.keys.or(global.and_then(|g| g.keys)),
                            i.keys.or(shared.and_then(|g| g.keys)),
                        ];
                        let ats = [
                            p.velocities.or(global.and_then(|g| g.velocities)),
                            i.velocities.or(shared.and_then(|g| g.velocities)),
                        ];
                        if keys.iter().flatten().all(|r| r.contains(key))
                            && ats.iter().flatten().all(|r| r.contains(at))
                        {
                            let own = i
                                .generators
                                .get(G::InitialAttenuation)
                                .or(shared.and_then(|g| g.generators.get(G::InitialAttenuation)));
                            let added = p
                                .generators
                                .get(G::InitialAttenuation)
                                .or(global.and_then(|g| g.generators.get(G::InitialAttenuation)));
                            expected
                                .push(i32::from(own.unwrap_or(0)) + i32::from(added.unwrap_or(0)));
                        }
                    }
                }
                let got: Vec<i32> = bank
                    .regions(info.id, key, at)
                    .map(|id| bank.region(id).layers()[0].sum(G::InitialAttenuation))
                    .collect();
                assert_eq!(got, expected, "{:?} {key:?} {at:?}", info.number);
            }
        }
    }
}

/// Spec: sf2/8.1#20
#[test]
fn address_offsets_move_the_points_of_the_sample() {
    let header = Sample {
        points: [100, 70_000, 40_000, 60_000],
        ..Sample::default()
    };
    let generators = vec![
        amount(0, 3),
        amount(4, 1),
        amount(1, -5),
        amount(12, -1),
        amount(2, 7),
        amount(45, -1),
        amount(3, -9),
        amount(50, 0),
        amount(MODES, 1),
    ];
    let layer = layer(&load(&sampled(header, 70_100, generators)));
    // In points from the header's start, 100.
    let start = 3 + 32_768;
    let end = 69_900 - 5 - 32_768;
    let looped = (39_900 + 7 - 32_768, 59_900 - 9);
    // The loop ends past what plays, so it is not one.
    assert!(looped.1 > end);
    assert_eq!(played(&layer), (start, end, None, "none"));

    let generators = vec![
        amount(0, 3),
        amount(1, -5),
        amount(2, 7),
        amount(45, -1),
        amount(3, -9),
        amount(MODES, 1),
    ];
    let layer = self::layer(&load(&sampled(header, 70_100, generators)));
    assert_eq!(
        played(&layer),
        (3, 69_895, Some((39_907 - 32_768, 59_891)), "continuous")
    );
}

/// Spec: sf2/7.10#24
#[test]
fn a_sample_under_the_minimum_lengths_plays_and_loops() {
    let header = Sample {
        points: [0, 30, 4, 12],
        ..Sample::default()
    };
    let layer = layer(&load(&sampled(header, 200, vec![amount(MODES, 1)])));
    assert_eq!(played(&layer), (0, 30, Some((4, 12)), "continuous"));
}

/// Spec: sf2/10.5#10
#[test]
fn an_offset_past_the_sample_stops_at_its_edge() {
    // A sample of 100 points from 200, on data that goes on.
    let header = Sample {
        points: [200, 300, 220, 280],
        ..Sample::default()
    };
    let generators = vec![amount(0, -500), amount(1, 500)];
    let bank = load(&sampled(header, 1000, generators));
    let layer = layer(&bank);
    assert_eq!(played(&layer), (0, 146, None, "none"));
    assert!(
        matches!(bank.points(&layer), Some(SamplePoints::Short(points)) if points.len() == 146)
    );
}

/// Spec: sf2/8.1#21
#[test]
fn sample_modes_say_how_the_loop_plays() {
    for (stated, mode) in [
        (0, "none"),
        (1, "continuous"),
        (2, "none"),
        (3, "until release"),
    ] {
        let header = Sample {
            points: [0, 90, 10, 50],
            ..Sample::default()
        };
        let layer = layer(&load(&sampled(header, 136, vec![amount(MODES, stated)])));
        let looped = (mode != "none").then_some((10, 50));
        assert_eq!(played(&layer), (0, 90, looped, mode), "{stated}");
    }
}

/// Spec: sf2/10.4#10
#[test]
fn a_loop_outside_what_plays_is_not_looped() {
    for points in [
        [20, 90, 10, 50],
        [0, 40, 10, 50],
        [0, 90, 50, 50],
        [0, 90, 60, 50],
    ] {
        let header = Sample {
            points,
            ..Sample::default()
        };
        let layer = layer(&load(&sampled(header, 136, vec![amount(MODES, 1)])));
        assert_eq!(layer.layout().loop_mode(), LoopMode::NoLoop, "{points:?}");
    }
}

/// Spec: sf2/8.1#22
#[test]
fn an_overriding_root_key_replaces_the_original_key() {
    let header = Sample {
        original_key: 48,
        correction: -7,
        rate: 22_050,
        ..Sample::default()
    };
    let layer_of = |generators| layer(&load(&sampled(header, 94, generators)));
    assert_eq!(layer_of(vec![]).root_key(), note(48));
    assert_eq!(layer_of(vec![amount(ROOT_KEY, -1)]).root_key(), note(48));
    assert_eq!(layer_of(vec![amount(ROOT_KEY, 69)]).root_key(), note(69));
    let layer = layer_of(vec![amount(KEYNUM, 12), amount(VELOCITY, 34)]);
    assert_eq!(layer.forced_key(), Some(note(12)));
    assert_eq!(layer.forced_velocity(), Some(velocity(34)));
    assert_eq!(layer.sample_rate().get(), 22_050.0);
    assert_eq!(layer.correction().get(), -7.0);
}

#[test]
fn a_time_of_minus_32768_is_marked_at_the_instrument_level_only() {
    let instant = |preset, own| {
        let bank = load(&file(
            vec![zone([amount(ATTACK_VOL, preset), instrument(0)])],
            vec![zone([amount(ATTACK_VOL, own), sample(0)])],
        ));
        layer(&bank).is_instant(G::AttackVolEnv)
    };
    assert!(instant(2400, -32_768));
    assert!(!instant(-32_768, 0));
    assert!(!instant(0, -12_000));
}

/// Spec: sf2/6.2#10
#[test]
fn low_bytes_make_the_points_24_bits() {
    let mut file = File::default();
    file.info[0] = (*b"ifil", version(2, 4));
    file.smpl = Some(
        [0x1234_i16; 94]
            .iter()
            .flat_map(|p| p.to_le_bytes())
            .collect(),
    );
    file.sm24 = Some(vec![0x56; 94]);
    let bank = load(&file);
    let Some(SamplePoints::Wide(points)) = bank.points(&layer(&bank)) else {
        panic!("24-bit points");
    };
    assert_eq!(points[0].to_le_bytes(), [0x56, 0x34, 0x12]);
}

/// Spec: sf2/7.10#20
#[test]
fn a_sample_with_no_data_here_makes_no_region() {
    let regions = |kind| {
        let mut file = File::default();
        file.info.push((*b"irom", b"1MGM\0\0".to_vec()));
        file.info.push((*b"iver", version(1, 0)));
        file.samples[0].kind = kind;
        sounding(&load(&file), 60, 100).len()
    };
    assert_eq!(regions(1), 1);
    assert_eq!(regions(0x8001), 0, "in ROM");
    assert_eq!(regions(3), 0, "of an unknown type");
}

/// Two samples of 48 points, the first the left of a pair and the second the right.
fn pair(left_keys: (u8, u8), right_first: bool) -> File {
    let header = |start, link, kind| Sample {
        points: [start, start + 48, start + 8, start + 40],
        link,
        kind,
        ..Sample::default()
    };
    let left = zone([keys(left_keys.0, left_keys.1), sample(0)]);
    let right = zone([keys(0, 127), sample(1)]);
    let zones = if right_first {
        vec![right, left]
    } else {
        vec![left, right]
    };
    let mut file = file(vec![zone([instrument(0)])], zones);
    file.smpl = Some(vec![0; 2 * 188]);
    file.samples = vec![header(0, 1, 4), header(94, 0, 2)];
    file
}

/// Spec: sf2/7.10#21
#[test]
fn a_linked_pair_is_one_region_left_then_right() {
    let samples = |file: &File| {
        let bank = load(file);
        sounding(&bank, 60, 100)
            .into_iter()
            .map(|id| {
                let layers = bank.region(id).layers();
                layers
                    .iter()
                    .map(|l| usize::from(l.sample()))
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(samples(&pair((0, 127), false)), [vec![0, 1]]);
    assert_eq!(samples(&pair((0, 127), true)), [vec![0, 1]]);
    // Zones over different keys are not one note's two halves.
    assert_eq!(samples(&pair((0, 100), false)), [vec![0], vec![1]]);
    // A link that is not returned pairs nothing.
    let mut one_way = pair((0, 127), false);
    one_way.samples[1].link = 2;
    one_way.samples.push(one_way.samples[0]);
    assert_eq!(samples(&one_way), [vec![0], vec![1]]);
}

#[test]
fn a_region_goes_to_a_number_and_back() {
    let bank = load(&File::default());
    let id = sounding(&bank, 60, 100)[0];
    assert_eq!(bank.region_id(u32::from(id)), Some(id));
    assert_eq!(bank.region_id(1), None);
}

#[cfg(not(feature = "sf3"))]
#[test]
fn a_bank_with_a_compressed_sample_is_refused() {
    let mut file = File::compressed();
    let refusal = |file: &File| {
        Bank::new(&tutti_soundfont_file::parse(&file.bytes()).expect("a sound file")).map(drop)
    };
    assert_eq!(
        refusal(&file),
        Err(BankError::CompressedSample { sample: 0 })
    );
    // One that no zone plays is refused too.
    let compressed = file.samples[0];
    file.samples = vec![Sample::default(), compressed];
    assert_eq!(
        refusal(&file),
        Err(BankError::CompressedSample { sample: 1 })
    );
}
