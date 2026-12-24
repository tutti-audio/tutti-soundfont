//! What a bank that was read becomes.

use crate::{name, text};
use tutti_soundfont_file::{
    Bank, BankError, Change, ChunkId, Content, EncodeError, Pcm, Points, SampleChannel,
    SampleFault, Sf2, parse,
};
use tutti_soundfont_file_testing::{
    Bank as File, Instrument, Preset, Sample, amount, instrument, sample, version, zone,
};

fn read(file: &File) -> Sf2<'static> {
    parse(file.bytes().leak()).expect("the file is read")
}

fn convert(file: &File) -> (Bank, Vec<Change>) {
    Bank::from_sf2(&read(file), text("fallback"))
}

fn pcm(bank: &Bank, at: usize) -> &Pcm {
    let found = bank.samples().find(|(index, _)| index.get() == at);
    match found.map(|(_, sample)| &sample.content) {
        Some(Content::Pcm(pcm)) => pcm,
        other => panic!("no PCM sample at {at}: {other:?}"),
    }
}

#[test]
fn a_sound_bank_needs_no_change() {
    let (bank, changes) = convert(&File::default());
    assert_eq!(changes, []);
    assert_eq!(bank.info().name.as_str(), "test");
    assert_eq!(pcm(&bank, 0).points(), Points::Short((1..=48).collect()));
    assert_eq!(pcm(&bank, 0).loop_range(), 8..40);
    let (_, first) = bank.samples().next().expect("a sample");
    assert_eq!(first.original_key.map(|k| k.get()), Some(60));
}

/// Spec: sf2/5.3#2
#[test]
fn a_rewritten_bank_without_a_name_gets_one() {
    for unusable in [None, Some(b"caf\xe9\0\0".to_vec()), Some(b"\0\0".to_vec())] {
        let mut file = File::default();
        file.info.retain(|(id, _)| id != b"INAM");
        if let Some(data) = unusable.clone() {
            file.info.push((*b"INAM", data));
        }
        let (bank, changes) = convert(&file);
        assert_eq!(bank.info().name.as_str(), "fallback", "{unusable:?}");
        assert!(changes.contains(&Change::Name), "{changes:?}");
        let file = bank.to_vec().expect("the bank is written");
        let again = parse(&file).expect("read again");
        let name = again.info().name.map(|name| name.to_bytes());
        assert_eq!(name, Some(&b"fallback"[..]));
    }
}

#[test]
fn an_info_string_that_may_not_be_written_is_listed() {
    let mut file = File::default();
    file.info[1].1 = b"E\xb5\0".to_vec();
    file.info.push((*b"irom", b"R\xd6M\0".to_vec()));
    file.info.push((*b"iver", version(1, 0)));
    file.info.push((*b"ICMT", b"\0\0".to_vec()));
    let (bank, changes) = convert(&file);
    let chunk = |id: &[u8; 4]| Change::Info {
        chunk: ChunkId(*id),
    };
    assert_eq!(changes, [Change::Engine, chunk(b"irom"), chunk(b"ICMT")]);
    assert_eq!(bank.info().engine.as_str(), "EMU8000");
    assert_eq!(bank.info().rom, None);
}

#[test]
fn what_the_reader_ignored_is_listed() {
    let mut file = File::default();
    file.info.push((*b"IXXX", vec![0, 0]));
    let sf2 = read(&file);
    let (_, changes) = Bank::from_sf2(&sf2, text("fallback"));
    let ignored: Vec<_> = sf2.ignored().iter().map(|&i| Change::Ignored(i)).collect();
    assert_eq!(ignored.len(), 1);
    assert_eq!(changes, ignored);
}

/// A file of two instruments, each on a preset of its own: `second` is the sample of the
/// second one.
fn two(second: Sample) -> File {
    let mut file = File::default();
    file.samples.push(second);
    file.instruments.push(Instrument {
        name: "second",
        zones: vec![zone([sample(1)])],
    });
    file.presets.push(Preset {
        name: "second",
        number: 1,
        zones: vec![zone([instrument(1)])],
        ..Preset::default()
    });
    file
}

#[test]
fn a_sample_no_bank_holds_is_left_out_with_what_it_empties() {
    let cases = [
        ([0, 47, 8, 39], 1, SampleFault::Short),
        ([0, 48, 7, 40], 1, SampleFault::LoopStart),
        ([0, 48, 9, 40], 1, SampleFault::LoopLength),
        ([0, 48, 9, 41], 1, SampleFault::LoopEnd),
        ([0, 95, 8, 40], 1, SampleFault::Bounds),
        ([48, 0, 8, 40], 1, SampleFault::Bounds),
        ([0, 48, 8, 40], 3, SampleFault::UndefinedType),
    ];
    for (points, kind, fault) in cases {
        let (bank, changes) = convert(&two(Sample {
            points,
            kind,
            ..Sample::default()
        }));
        assert!(
            changes.contains(&Change::Sample { sample: 1, fault }),
            "{points:?}: {changes:?}"
        );
        let gone = BankError::NoSuchSample { index: 1 };
        let rest = [
            Change::Zone {
                instrument: 1,
                zone: 0,
                fault: gone,
            },
            Change::Instrument {
                instrument: 1,
                fault: BankError::NoZone,
            },
            Change::PresetZone { preset: 1, zone: 0 },
            Change::Preset {
                preset: 1,
                fault: BankError::NoZone,
            },
        ];
        assert!(changes.ends_with(&rest), "{points:?}: {changes:?}");
        // What is left keeps its place.
        assert_eq!(bank.samples().count(), 1);
        assert_eq!(bank.instruments().count(), 1);
        assert_eq!(bank.presets().count(), 1);
    }
}

#[test]
fn a_compressed_sample_is_left_out() {
    let (bank, changes) = convert(&File::compressed());
    assert!(changes.contains(&Change::Sample {
        sample: 0,
        fault: SampleFault::Compressed
    }));
    assert_eq!(bank.samples().count(), 0);
    assert_eq!(bank.presets().count(), 0);
}

#[test]
fn a_rom_sample_of_an_unnamed_rom_is_left_out() {
    let mut file = two(Sample {
        kind: 0x8001,
        ..Sample::default()
    });
    file.info.push((*b"irom", b"1MGM\0\0".to_vec()));
    let (_, changes) = convert(&file);
    assert!(changes.contains(&Change::Sample {
        sample: 1,
        fault: SampleFault::NoRom
    }));
    file.info.push((*b"iver", version(1, 36)));
    let (bank, changes) = convert(&file);
    assert_eq!(changes, []);
    assert_eq!(bank.samples().count(), 2);
}

#[test]
fn a_link_that_cannot_be_written_leaves_its_sample_mono() {
    // A left sample whose right one is too short.
    let mut file = two(Sample {
        points: [0, 47, 8, 39],
        link: 0,
        kind: 2,
        ..Sample::default()
    });
    file.samples[0].kind = 4;
    file.samples[0].link = 1;
    let (bank, changes) = convert(&file);
    assert!(
        changes.contains(&Change::Unlinked { sample: 0 }),
        "{changes:?}"
    );
    let (index, _) = bank.samples().next().expect("a sample");
    assert_eq!(bank.channel(index), Some(SampleChannel::Mono));

    // Sides that do not link back: each names the next of four.
    let side = |kind, link| Sample {
        kind,
        link,
        ..Sample::default()
    };
    let mut file = two(side(2, 2));
    file.samples[0] = side(4, 1);
    file.samples.extend([side(4, 3), side(2, 0)]);
    let (bank, changes) = convert(&file);
    let unlinked: Vec<_> = changes
        .iter()
        .filter(|c| matches!(c, Change::Unlinked { .. }))
        .collect();
    assert_eq!(
        unlinked,
        [
            &Change::Unlinked { sample: 0 },
            &Change::Unlinked { sample: 1 },
            &Change::Unlinked { sample: 2 },
            &Change::Unlinked { sample: 3 }
        ]
    );
    assert!(
        bank.samples()
            .all(|(at, _)| bank.channel(at) == Some(SampleChannel::Mono))
    );
}

/// Spec: sf2/6.3#2
#[test]
fn a_loop_a_zone_plays_is_matched_and_listed() {
    let mut file = File::default();
    let (_, changes) = convert(&file);
    assert_eq!(changes, []);
    file.instruments[0].zones = vec![zone([amount(54, 1), sample(0)])];
    let (bank, changes) = convert(&file);
    assert_eq!(changes, [Change::LoopMatched { sample: 0 }]);
    assert!(pcm(&bank, 0).is_matched());
    assert_eq!(bank.instruments().count(), 1);
}

#[test]
fn a_zone_that_plays_a_refused_loop_is_left_out() {
    let mut file = File::default();
    file.instruments[0]
        .zones
        .push(zone([amount(2, -1), amount(54, 1), sample(0)]));
    let (bank, changes) = convert(&file);
    let (at, rest) = bank.instruments().next().expect("the other zone stays");
    assert_eq!(rest.zones.len(), 1);
    assert_eq!(
        changes,
        [Change::Zone {
            instrument: 0,
            zone: 1,
            fault: BankError::Loop {
                instrument: Some(at),
                zone: 1,
                fault: SampleFault::LoopStart
            }
        }]
    );
}

#[test]
fn a_zone_whose_offsets_leave_its_sample_is_listed() {
    // Operators 0 and 1 move the start and the end of the 48 points, 4 and 12 in 32,768s.
    let outside = [(0, -1), (0, 49), (1, 1), (1, -49), (4, 1), (12, 1)];
    let inside = [(0, 48), (1, -48), (2, -100)];
    for (cases, listed) in [(&outside[..], true), (&inside[..], false)] {
        for &(operator, value) in cases {
            let mut file = File::default();
            file.instruments[0].zones = vec![zone([amount(operator, value), sample(0)])];
            let (bank, changes) = convert(&file);
            let expected = Change::OffsetOutside {
                instrument: 0,
                zone: 0,
            };
            let expected = if listed { vec![expected] } else { Vec::new() };
            assert_eq!(changes, expected, "{operator} {value}");
            assert_eq!(bank.instruments().count(), 1);
        }
    }
}

/// `count` headers of looped zones over `smpl`, each starting `step` points after the one
/// before, up to the end.
fn many_headers(count: u16, step: u32, frames: u32) -> File {
    let points = (0..frames).flat_map(|n| (n as i16).to_le_bytes());
    let mut file = File {
        smpl: Some(points.collect()),
        ..File::default()
    };
    file.samples = (0..count)
        .map(|n| {
            let start = u32::from(n) * step;
            // Each header has a loop of its own.
            let loop_start = start + 8 + u32::from(n) % 100;
            Sample {
                points: [start, frames, loop_start, frames - 8],
                ..Sample::default()
            }
        })
        .collect();
    file.instruments[0].zones = (0..count)
        .map(|n| zone([amount(54, 1), sample(n as i16)]))
        .collect();
    file
}

#[test]
fn headers_over_one_range_share_one_copy_of_it() {
    // The same range, and ranges that only overlap.
    for step in [0, 2] {
        let (bank, changes) = convert(&many_headers(1_000, step, 4_096));
        let matched = changes
            .iter()
            .filter(|c| matches!(c, Change::LoopMatched { .. }));
        assert_eq!((matched.count(), changes.len()), (1_000, 1_000));
        assert_eq!(bank.samples().count(), 1_000);
        assert_eq!(bank.stored_points(), 4_096, "step {step}");
    }
}

/// Spec: sf2/6.3#2
#[test]
fn a_loop_forced_on_shared_points_is_that_samples_alone() {
    let (bank, _) = convert(&many_headers(3, 0, 200));
    let points = |at| match pcm(&bank, at).points() {
        Points::Short(points) => points,
        Points::Wide(_) => panic!("16-bit points"),
    };
    let ramp: Vec<i16> = (0..200).collect();
    for at in 0..3 {
        // The loop runs from 8 + at to 192.
        let mut expected = ramp.clone();
        expected.copy_within(4 + at..13 + at, 188);
        assert_eq!(points(at), expected, "sample {at}");
    }
}

#[test]
fn each_sample_views_its_own_points_of_a_shared_copy() {
    let points = (0..400_i16).flat_map(i16::to_le_bytes);
    let samples = [0, 300, 50].map(|start| Sample {
        points: [start, start + 100, start + 8, start + 92],
        ..Sample::default()
    });
    let file = File {
        smpl: Some(points.collect()),
        samples: samples.to_vec(),
        ..File::default()
    };
    let (bank, changes) = convert(&file);
    assert_eq!(changes, []);
    // The first and the third overlap: 0 to 150 is one copy, 300 to 400 another.
    assert_eq!(bank.stored_points(), 250);
    for (at, start) in [(0, 0), (1, 300), (2, 50)] {
        let own = (start..start + 100).collect();
        assert_eq!(pcm(&bank, at).points(), Points::Short(own), "sample {at}");
    }
}

/// Spec: sf2/7.10#14
#[test]
fn a_sample_at_a_rate_no_bank_holds_is_left_out() {
    for (rate, kept) in [(399, false), (400, true), (50_000, true), (96_000, false)] {
        let (bank, changes) = convert(&two(Sample {
            rate,
            ..Sample::default()
        }));
        let fault = Change::Sample {
            sample: 1,
            fault: SampleFault::Rate,
        };
        assert_eq!(changes.contains(&fault), !kept, "{rate}");
        assert_eq!(bank.samples().count(), if kept { 2 } else { 1 }, "{rate}");
    }
}

#[test]
fn what_is_read_twice_over_is_kept_until_the_bank_is_written() {
    let mut file = two(Sample::default());
    file.presets[1].number = 0;
    file.presets[1].name = "preset";
    let (mut bank, changes) = convert(&file);
    assert_eq!(changes, []);
    let presets: Vec<_> = bank.presets().map(|(at, p)| (at, p.clone())).collect();
    let (at, mut preset) = presets[1].clone();
    assert!(matches!(bank.to_vec(), Err(EncodeError::PresetName { .. })));
    preset.name = name("second");
    bank.set_preset(at, preset.clone()).expect("in place");
    assert!(matches!(
        bank.to_vec(),
        Err(EncodeError::PresetNumber { .. })
    ));
    preset.number = 1;
    bank.set_preset(at, preset).expect("in place");

    let samples: Vec<_> = bank.samples().map(|(at, s)| (at, s.clone())).collect();
    let (first, (second, mut renamed)) = (samples[0].0, samples[1].clone());
    assert_eq!(
        bank.to_vec(),
        Err(EncodeError::SampleName { first, second })
    );
    renamed.name = name("second");
    bank.set_sample(second, renamed).expect("in place");
    assert!(bank.to_vec().is_ok());
}
