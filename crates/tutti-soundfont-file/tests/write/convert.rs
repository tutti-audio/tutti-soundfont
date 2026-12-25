//! What a bank that was read becomes.

use crate::text;
use tutti_soundfont_file::{
    Bank, BankError, Change, ChunkId, Content, EncodeError, Ignored, Pcm, Points, RepairError,
    SampleChannel, SampleFault, SampleSource, Sf2, parse,
};
use tutti_soundfont_file_testing::{
    Bank as File, Instrument, Preset, Sample, amount, instrument, sample, stream, version, zone,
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
        let file = bank.to_vec().expect("the bank is written").0;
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

/// The samples that break a minimum of §7.10, the second of two, each with the loop its header
/// states, counted from its first point.
fn below() -> [([u32; 4], std::ops::Range<i64>, SampleFault); 7] {
    [
        ([0, 47, 8, 39], 8..39, SampleFault::Short),
        ([0, 48, 7, 40], 7..40, SampleFault::LoopStart),
        ([0, 48, 9, 40], 9..40, SampleFault::LoopLength),
        ([0, 48, 9, 41], 9..41, SampleFault::LoopEnd),
        ([48, 148, 0, 0], -48..-48, SampleFault::LoopStart),
        (
            [0, 48, 40, 8],
            std::ops::Range { start: 40, end: 8 },
            SampleFault::LoopLength,
        ),
        ([0, 48, 8, 94], 8..94, SampleFault::LoopEnd),
    ]
}

/// Spec: sf2/7.10#16
#[test]
fn a_sample_under_a_minimum_is_kept_and_listed() {
    for (points, loop_range, fault) in below() {
        let mut file = two(Sample {
            points,
            ..Sample::default()
        });
        file.smpl = Some((0..194_i16).flat_map(i16::to_le_bytes).collect::<Vec<_>>());
        // A zone loops it in the second round.
        for mode in [0, 1] {
            file.instruments[1].zones = vec![zone([amount(54, mode), sample(1)])];
            let (bank, changes) = convert(&file);
            assert_eq!(
                changes,
                [Change::BelowMinimum { sample: 1, fault }],
                "{points:?} {mode}"
            );
            assert_eq!(bank.samples().count(), 2);
            assert_eq!(bank.instruments().count(), 2);
            assert_eq!(bank.presets().count(), 2);
            let (_, kept) = bank.samples().nth(1).expect("kept");
            assert_eq!(kept.fault(), Some(fault), "{points:?}");
            assert_eq!(pcm(&bank, 1).loop_range(), loop_range, "{points:?}");
            assert_eq!(pcm(&bank, 1).length(), points[1] - points[0]);
        }
    }
}

#[test]
fn a_sample_no_bank_holds_is_left_out_with_what_it_empties() {
    let cases = [
        ([0, 95, 8, 40], 1, SampleFault::Bounds),
        ([48, 0, 8, 40], 1, SampleFault::Bounds),
        ([0, 48, 95, 40], 1, SampleFault::Bounds),
        ([0, 48, 8, 95], 1, SampleFault::Bounds),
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

/// The points of the sample of `header` in a written file, the 46 zeros after it included.
fn stored_points(sf2: &Sf2<'_>, header: usize) -> (Vec<i16>, [u32; 2]) {
    let SampleSource::Pcm(span) = sf2.samples()[header].source else {
        panic!("PCM");
    };
    let points = sf2.sample_data().points();
    let points = points
        .skip(span.start as usize)
        .take((span.end - span.start) as usize + 46);
    let range = [span.loop_start - span.start, span.loop_end - span.start];
    (points.collect(), range)
}

/// Spec: sf2/7.10#11
#[test]
fn a_loop_no_zone_plays_is_rewritten_and_the_audio_is_as_it_was() {
    let own: Vec<i16> = (0..100).map(|n| n * 3 - 100).collect();
    for [loop_start, loop_end] in [[0, 0], [7, 92], [20, 51], [8, 93], [60, 20]] {
        let file = File {
            smpl: Some(own.iter().flat_map(|p| p.to_le_bytes()).collect()),
            samples: vec![Sample {
                points: [0, 100, loop_start, loop_end],
                ..Sample::default()
            }],
            ..File::default()
        };
        let (bank, _) = convert(&file);
        let (bytes, changes) = bank.to_vec().expect("written");
        assert_eq!(
            changes,
            [Change::LoopRewritten { sample: 0 }],
            "{loop_start} {loop_end}"
        );
        let sf2 = parse(&bytes).expect("read again");
        let (points, range) = stored_points(&sf2, 0);
        assert_eq!(points[..100], own);
        assert_eq!(points[100..], [0; 46]);
        assert_eq!(range, [8, 92]);
        // The bank itself is as it was.
        assert_eq!(
            pcm(&bank, 0).loop_range(),
            loop_start.into()..loop_end.into()
        );
        assert_eq!(convert_bytes(&bytes).1, []);
    }
}

fn convert_bytes(bytes: &[u8]) -> (Bank, Vec<Change>) {
    let sf2 = parse(bytes).expect("read");
    Bank::from_sf2(&sf2, text("fallback"))
}

/// Spec: sf2/7.10#11
#[test]
fn a_compressed_or_rom_header_loop_no_zone_plays_is_rewritten() {
    let tone = stream(200);
    let mut file = File::compressed();
    file.samples[0].points[2] = 0;
    file.samples[0].points[3] = 0;
    let (bank, _) = convert(&file);
    let (bytes, changes) = bank.to_vec().expect("written");
    assert_eq!(changes, [Change::LoopRewritten { sample: 0 }]);
    let sf2 = parse(&bytes).expect("read again");
    let SampleSource::Compressed(span) = sf2.samples()[0].source else {
        panic!("compressed");
    };
    assert_eq!([span.decoded_loop_start, span.decoded_loop_end], [8, 192]);
    assert_eq!(sf2.sample_data().stream(span), Some(&tone[..]));

    file = two(Sample {
        name: "second",
        kind: 0x8001,
        points: [1_000, 1_100, 0, 0],
        ..Sample::default()
    });
    file.info.push((*b"irom", b"1MGM\0\0".to_vec()));
    file.info.push((*b"iver", version(1, 36)));
    let (bank, _) = convert(&file);
    let (bytes, changes) = bank.to_vec().expect("written");
    assert_eq!(changes, [Change::LoopRewritten { sample: 1 }]);
    let sf2 = parse(&bytes).expect("read again");
    let SampleSource::Pcm(span) = sf2.samples()[1].source else {
        panic!("addresses");
    };
    assert_eq!(
        [span.start, span.end, span.loop_start, span.loop_end],
        [1_000, 1_100, 1_008, 1_092]
    );
}

/// Spec: sf2/7.10#11
#[test]
fn a_short_sample_and_a_played_short_loop_are_refused_by_name() {
    for (points, _, fault) in below() {
        let mut file = two(Sample {
            name: "second",
            points,
            ..Sample::default()
        });
        file.smpl = Some((0..194_i16).flat_map(i16::to_le_bytes).collect::<Vec<_>>());
        file.instruments[1].zones = vec![zone([amount(54, 3), sample(1)])];
        let (bank, _) = convert(&file);
        let (at, _) = bank.samples().nth(1).expect("kept");
        let (instrument, _) = bank.instruments().nth(1).expect("kept");
        let expected = if fault == SampleFault::Short {
            EncodeError::ShortSample { sample: at }
        } else {
            EncodeError::PlayedLoop {
                instrument,
                zone: 0,
                sample: at,
                fault,
            }
        };
        assert_eq!(bank.to_vec(), Err(expected), "{points:?}");
        // A short sample is refused whether or not a zone loops it.
        file.instruments[1].zones = vec![zone([sample(1)])];
        let (bank, _) = convert(&file);
        let written = bank.to_vec().map(|(_, changes)| changes);
        let expected = if fault == SampleFault::Short {
            Err(EncodeError::ShortSample { sample: at })
        } else {
            Ok(vec![Change::LoopRewritten { sample: 1 }])
        };
        assert_eq!(written, expected, "{points:?}");
    }
}

/// Offsets that make a loop legal do not make the header's own loop legal.
#[test]
fn a_zone_that_moves_a_broken_header_loop_still_plays_it() {
    let mut file = two(Sample {
        name: "second",
        points: [0, 100, 7, 92],
        ..Sample::default()
    });
    file.smpl = Some((0..194_i16).flat_map(i16::to_le_bytes).collect());
    file.instruments[1].zones = vec![zone([amount(2, 1), amount(54, 1), sample(1)])];
    let (bank, _) = convert(&file);
    assert!(matches!(
        bank.to_vec(),
        Err(EncodeError::PlayedLoop {
            fault: SampleFault::LoopStart,
            ..
        })
    ));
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
    // A left sample whose right one has points outside the data.
    let mut file = two(Sample {
        points: [0, 95, 8, 39],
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
fn a_loop_a_zone_plays_keeps_the_points_it_was_read_with() {
    let mut file = File::default();
    file.instruments[0].zones = vec![zone([amount(54, 1), sample(0)])];
    let (mut bank, changes) = convert(&file);
    assert_eq!(changes, []);
    let read: Vec<i16> = (1..=48).collect();
    assert_eq!(pcm(&bank, 0).points(), Points::Short(read.clone()));
    let (bytes, written) = bank.to_vec().expect("written");
    assert_eq!(written, [Change::LoopUnmatched { sample: 0 }]);
    let sf2 = parse(&bytes).expect("read again");
    assert_eq!(stored_points(&sf2, 0).0[..48], read);

    // Matched when asked, and only then: the loop is 8 to 40.
    let (at, _) = bank.samples().next().expect("a sample");
    assert_eq!(bank.match_loop_points(at), Ok(true));
    let mut expected = read;
    expected.copy_within(4..13, 36);
    assert_eq!(pcm(&bank, 0).points(), Points::Short(expected));
    assert!(pcm(&bank, 0).is_matched());
    assert_eq!(bank.match_loop_points(at), Ok(false));
}

#[test]
fn points_under_a_minimum_are_not_matched() {
    let (mut bank, _) = convert(&two(Sample {
        name: "second",
        points: [0, 48, 7, 40],
        ..Sample::default()
    }));
    let before = bank.clone();
    let (at, _) = bank.samples().nth(1).expect("kept");
    assert_eq!(
        bank.match_loop_points(at),
        Err(RepairError::BelowMinimum {
            fault: SampleFault::LoopStart
        })
    );
    assert_eq!(bank, before);
}

#[test]
fn a_zone_whose_offsets_break_a_loop_is_kept_and_listed() {
    let mut file = File::default();
    file.instruments[0]
        .zones
        .push(zone([amount(2, -1), amount(54, 1), sample(0)]));
    let (bank, changes) = convert(&file);
    let (at, instrument) = bank.instruments().next().expect("kept");
    assert_eq!(instrument.zones.len(), 2);
    assert_eq!(
        changes,
        [Change::ZoneBelowMinimum {
            instrument: 0,
            zone: 1,
            fault: SampleFault::LoopStart
        }]
    );
    let (sample, _) = bank.samples().next().expect("a sample");
    assert_eq!(
        bank.to_vec(),
        Err(EncodeError::PlayedLoop {
            instrument: at,
            zone: 1,
            sample,
            fault: SampleFault::LoopStart
        })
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
        assert_eq!(changes, []);
        assert_eq!(bank.samples().count(), 1_000);
        assert_eq!(bank.stored_points(), 4_096, "step {step}");
    }
}

/// Spec: sf2/6.3#2
#[test]
fn a_loop_forced_on_shared_points_is_that_samples_alone() {
    let (mut bank, _) = convert(&many_headers(3, 0, 200));
    let at: Vec<_> = bank.samples().map(|(at, _)| at).collect();
    for &sample in &at[..2] {
        assert_eq!(bank.match_loop_points(sample), Ok(true));
    }
    let points = |at| match pcm(&bank, at).points() {
        Points::Short(points) => points,
        Points::Wide(_) => panic!("16-bit points"),
    };
    let ramp: Vec<i16> = (0..200).collect();
    for at in 0..2 {
        // The loop runs from 8 + at to 192.
        let mut expected = ramp.clone();
        expected.copy_within(4 + at..13 + at, 188);
        assert_eq!(points(at), expected, "sample {at}");
    }
    assert_eq!(points(2), ramp);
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
fn a_sample_at_an_impractical_rate_is_kept_listed_and_written_as_it_is() {
    for (rate, listed) in [
        (1, true),
        (399, true),
        (400, false),
        (50_000, false),
        (50_001, true),
        (96_000, true),
        (u32::MAX, true),
    ] {
        let (bank, changes) = convert(&two(Sample {
            name: "second",
            rate,
            ..Sample::default()
        }));
        let impractical = Change::ImpracticalRate { sample: 1 };
        let expected = if listed {
            vec![impractical]
        } else {
            Vec::new()
        };
        assert_eq!(changes, expected, "{rate}");
        assert_eq!(bank.samples().count(), 2, "{rate}");
        let (bytes, written) = bank.to_vec().expect("written");
        assert_eq!(written, [], "{rate}");
        let sf2 = parse(&bytes).expect("read again");
        assert_eq!(sf2.samples()[1].sample_rate.get(), f64::from(rate));
    }
}

/// A stated 0 is illegal, and 400 Hz is the nearest rate §7.10 names.
#[test]
fn a_rate_of_0_is_read_as_400_and_listed() {
    let (bank, changes) = convert(&two(Sample {
        name: "second",
        rate: 0,
        ..Sample::default()
    }));
    assert!(
        matches!(
            changes[..],
            [Change::Ignored(Ignored::SampleRate { record: 1 })]
        ),
        "{changes:?}"
    );
    let (_, second) = bank.samples().nth(1).expect("kept");
    assert_eq!(second.sample_rate.get(), 400);
}

#[test]
fn what_is_read_twice_over_is_kept_and_written_apart() {
    let mut file = two(Sample::default());
    file.presets[1].number = 0;
    file.presets[1].name = "preset";
    let (bank, changes) = convert(&file);
    assert_eq!(changes, []);
    let (bytes, written) = bank.to_vec().expect("written");
    assert_eq!(
        written,
        [
            Change::NameRewritten { sample: 1 },
            Change::PresetNameRewritten { preset: 1 },
            Change::PresetRenumbered {
                preset: 1,
                bank: 127,
                number: 0
            },
        ]
    );
    assert_eq!(convert_bytes(&bytes).1, []);
}
