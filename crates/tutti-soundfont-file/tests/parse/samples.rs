//! Sample headers.

use crate::{one_ignored, read, refused};
use tutti_midi1::channel_voice::NoteNumber;
use tutti_soundfont_file::{
    Ignored, ParseError, PcmSpan, SampleChannel, SampleHeader, SampleSource,
};
use tutti_soundfont_file_testing::{Bank, Sample};
use tutti_units::{Cents, SampleRate};

const ROM: u16 = 0x8000;
const MONO: u16 = 1;
const RIGHT: u16 = 2;
const LEFT: u16 = 4;
const LINKED: u16 = 8;

/// The default bank with these sample headers and a ROM named.
fn with(samples: &[Sample]) -> Bank {
    let mut bank = Bank {
        samples: samples.to_vec(),
        ..Bank::default()
    };
    bank.info.push((*b"irom", b"1MGM\0\0".to_vec()));
    bank.info
        .push((*b"iver", tutti_soundfont_file_testing::version(1, 36)));
    bank
}

/// The header read for `sample` and the one thing ignored.
#[track_caller]
fn one(sample: Sample) -> (SampleHeader, Ignored) {
    let (sf2, what) = one_ignored(&with(&[sample]));
    (sf2.samples()[0], what)
}

fn pcm(header: SampleHeader) -> PcmSpan {
    let SampleSource::Pcm(span) = header.source else {
        panic!("a PCM sample, not {:?}", header.source);
    };
    span
}

fn kind_and_link(kind: u16, link: u16) -> Sample {
    Sample {
        kind,
        link,
        ..Sample::default()
    }
}

/// Spec: sf2/7.10#2, sf2/7.10#6
#[test]
fn a_header_states_points_rate_key_and_correction() {
    let sf2 = read(&with(&[Sample {
        name: "twenty characters ok and more",
        points: [1, 47, 9, 41],
        rate: 96_000,
        original_key: 127,
        correction: -4,
        ..Sample::default()
    }]));
    let header = sf2.samples()[0];
    assert_eq!(header.name.as_text().to_bytes(), b"twenty characters ok");
    let span = PcmSpan {
        start: 1,
        end: 47,
        loop_start: 9,
        loop_end: 41,
    };
    assert_eq!(header.source, SampleSource::Pcm(span));
    assert_eq!(header.sample_rate, SampleRate::from_hz(96_000).unwrap());
    assert_eq!(header.original_key, NoteNumber::new(127).unwrap());
    assert_eq!(header.correction, Cents::new(-4.0));
    assert_eq!(sf2.ignored(), []);
}

/// Spec: sf2/4.5#2, sf2/7.10#9
#[test]
fn the_eight_types_and_their_links() {
    for rom in [0, ROM] {
        let samples = [
            kind_and_link(MONO | rom, 0),
            kind_and_link(RIGHT | rom, 2),
            kind_and_link(LEFT | rom, 1),
            kind_and_link(LINKED | rom, 0),
        ];
        let sf2 = read(&with(&samples));
        assert_eq!(sf2.ignored(), []);
        let kinds: Vec<_> = sf2.samples().iter().map(|s| s.kind.unwrap()).collect();
        assert!(kinds.iter().all(|k| k.rom == (rom == ROM)));
        let other = |channel| match channel {
            SampleChannel::Mono => None,
            SampleChannel::Left(i) => Some(("left", i.get())),
            SampleChannel::Right(i) => Some(("right", i.get())),
            SampleChannel::Linked(i) => Some(("linked", i.get())),
        };
        let channels: Vec<_> = kinds.iter().map(|k| other(k.channel)).collect();
        assert_eq!(
            channels,
            [
                None,
                Some(("right", 2)),
                Some(("left", 1)),
                Some(("linked", 0))
            ]
        );
    }
}

/// Spec: sf2/7.10#8
#[test]
fn the_link_of_a_mono_sample_is_not_read() {
    let sf2 = read(&with(&[kind_and_link(MONO, 999)]));
    assert_eq!(sf2.samples()[0].kind.unwrap().channel, SampleChannel::Mono);
    assert_eq!(sf2.ignored(), []);
}

/// Spec: sf2/7.10#9
#[test]
fn a_link_that_names_no_partner_reads_as_mono() {
    let mono = Sample::default();
    for (kind, link) in [
        (LINKED, 0), // itself
        (LEFT, 2),   // the terminal header
        (LINKED, 9), // past the list
        (LEFT, 1),   // a mono sample, not a right one
        (RIGHT, 1),  // not a left one
    ] {
        let (sf2, what) = one_ignored(&with(&[kind_and_link(kind, link), mono]));
        assert_eq!(what, Ignored::SampleLink { record: 0 }, "{kind} {link}");
        assert_eq!(sf2.samples()[0].kind.unwrap().channel, SampleChannel::Mono);
    }
}

#[test]
fn an_undefined_sample_type_has_no_kind() {
    for kind in [0, 3, 32, ROM, ROM | 5] {
        let (header, what) = one(kind_and_link(kind, 0));
        assert_eq!(what, Ignored::SampleType { record: 0 }, "{kind}");
        assert_eq!(header.kind, None);
    }
}

/// Spec: sf2/7.10#3
#[test]
fn a_point_outside_the_sample_data_is_listed() {
    // The data has 94 points.
    let inside = Sample {
        points: [0, 94, 94, 94],
        ..Sample::default()
    };
    assert_eq!(read(&with(&[inside])).ignored(), []);
    for points in [
        [0, 95, 8, 40],
        [0, 48, 95, 40],
        [0, 48, 8, 95],
        [49, 48, 8, 40],
    ] {
        let sample = Sample {
            points,
            ..Sample::default()
        };
        let (header, what) = one(sample);
        assert_eq!(what, Ignored::SampleBounds { record: 0 }, "{points:?}");
        assert_eq!(pcm(header).end, points[1]);
    }
    // A ROM sample's points are the ROM's.
    let rom = Sample {
        points: [1_000_000, 1_000_048, 1_000_008, 1_000_040],
        kind: ROM | MONO,
        ..Sample::default()
    };
    assert_eq!(read(&with(&[rom])).ignored(), []);
}

/// Spec: sf2/7.10#4
#[test]
fn a_rate_of_zero_reads_as_400() {
    let sample = |rate| Sample {
        rate,
        ..Sample::default()
    };
    let (header, what) = one(sample(0));
    assert_eq!(what, Ignored::SampleRate { record: 0 });
    assert_eq!(header.sample_rate, SampleRate::from_hz(400).unwrap());
    let sf2 = read(&with(&[sample(1)]));
    assert_eq!(
        sf2.samples()[0].sample_rate,
        SampleRate::from_hz(1).unwrap()
    );
}

/// Spec: sf2/7.10#5
#[test]
fn an_unpitched_or_illegal_original_key_reads_as_60() {
    let sample = |original_key| Sample {
        original_key,
        ..Sample::default()
    };
    let middle = NoteNumber::new(60).unwrap();
    let sf2 = read(&with(&[sample(255)]));
    assert_eq!(sf2.samples()[0].original_key, middle);
    assert_eq!(sf2.ignored(), []);
    for key in [128, 254] {
        let (header, what) = one(sample(key));
        assert_eq!(what, Ignored::OriginalKey { record: 0 });
        assert_eq!(header.original_key, middle);
    }
}

/// Spec: sf2/7.10#7
#[test]
fn a_rom_sample_needs_irom() {
    let rom = Sample {
        kind: ROM | MONO,
        ..Sample::default()
    };
    let mut bank = with(&[rom]);
    bank.info.retain(|(id, _)| id != b"iver");
    // `irom` alone makes the file legal, though the ROM cannot be identified.
    assert_eq!(read(&bank).info().rom, None);
    bank.info.retain(|(id, _)| id != b"irom");
    assert_eq!(
        refused(&bank.bytes()),
        ParseError::RomWithoutIrom { sample: 0 }
    );
}

#[test]
fn what_was_ignored_is_in_file_order() {
    let mut bank = with(&[kind_and_link(3, 0)]);
    bank.info.push((*b"abcd", vec![]));
    bank.sm24 = Some(vec![0]);
    let inner = &mut bank.instruments[0].zones[0];
    inner
        .generators
        .insert(0, tutti_soundfont_file_testing::amount(14, 0));
    inner
        .modulators
        .push(tutti_soundfont_file_testing::modulator(1, 48, 0));
    let outer = &mut bank.presets[0].zones[0];
    outer
        .generators
        .insert(0, tutti_soundfont_file_testing::amount(14, 0));
    let chunks: Vec<_> = read(&bank)
        .ignored()
        .iter()
        .map(|what| match what {
            Ignored::InfoChunk { .. } => "info",
            Ignored::LowBytes { .. } => "sm24",
            Ignored::UnknownGenerator { level, .. } => match level {
                tutti_soundfont_file::Level::Preset => "pgen",
                tutti_soundfont_file::Level::Instrument => "igen",
            },
            Ignored::UnknownSource { .. } => "imod",
            Ignored::SampleType { .. } => "shdr",
            _ => "other",
        })
        .collect();
    assert_eq!(chunks, ["info", "sm24", "pgen", "imod", "igen", "shdr"]);
}

#[test]
fn an_unpitched_sample_reads_as_middle_c_and_says_so() {
    for (stated, unpitched) in [(255, true), (60, false), (200, false)] {
        let mut bank = tutti_soundfont_file_testing::Bank::default();
        bank.samples[0].original_key = stated;
        let header = crate::read(&bank).samples()[0];
        assert_eq!(
            (header.original_key.get(), header.unpitched),
            (60, unpitched)
        );
    }
}

#[test]
fn the_bytes_after_a_names_terminator_are_no_part_of_it() {
    let mut bank = tutti_soundfont_file_testing::Bank::default();
    bank.samples[0].name = "a\0left over";
    let name = crate::read(&bank).samples()[0].name;
    assert_eq!(Ok(name), tutti_soundfont_file::Name::new("a"));
}
