//! The points [`Bank::repair`] adds.

use crate::{bank, text};
use tutti_soundfont_file::{
    Bank, Content, InstrumentZone, Pcm, Points, RepairError, SampleIndex, parse,
};
use tutti_soundfont_file_testing::{
    Bank as File, Sample, amount, sample as sample_id, stream, zone as file_zone,
};

const COUNT: i16 = 300;

/// A read bank of one sample of `length` points with the loop `header`, one instrument of the
/// zones `zones`, each a list of operators and amounts before its `sampleID`.
fn read(length: u32, header: [u32; 2], zones: &[&[(u16, i16)]]) -> Bank {
    let mut file = File {
        smpl: Some((1..=COUNT).flat_map(i16::to_le_bytes).collect()),
        samples: vec![Sample {
            points: [0, length, header[0], header[1]],
            ..Sample::default()
        }],
        ..File::default()
    };
    file.instruments[0].zones = zones
        .iter()
        .map(|amounts| {
            let amounts = amounts
                .iter()
                .map(|&(operator, value)| amount(operator, value));
            file_zone(amounts.chain([sample_id(0)]))
        })
        .collect();
    let sf2 = parse(file.bytes().leak()).expect("read");
    Bank::from_sf2(&sf2, text("fallback")).0
}

fn first(bank: &Bank) -> (SampleIndex, &Pcm) {
    let (at, sample) = bank.samples().next().expect("a sample");
    let Content::Pcm(pcm) = &sample.content else {
        panic!("PCM");
    };
    (at, pcm)
}

fn points(bank: &Bank) -> Vec<i16> {
    match first(bank).1.points() {
        Points::Short(points) => points,
        Points::Wide(_) => panic!("16-bit points"),
    }
}

fn zones(bank: &Bank) -> Vec<InstrumentZone> {
    let (_, instrument) = bank.instruments().next().expect("an instrument");
    instrument.zones.clone()
}

/// The first `count` points a loop from `start` to `end` of `points` plays.
fn played(points: &[i16], [start, end]: [usize; 2], count: usize) -> Vec<i16> {
    let at = |n: usize| {
        if n < end {
            points[n]
        } else {
            points[start + (n - start) % (end - start)]
        }
    };
    (0..count).map(at).collect()
}

fn ends(bank: &Bank) -> [usize; 2] {
    let range = first(bank).1.loop_range();
    [range.start, range.end].map(|at| usize::try_from(at).expect("in the sample"))
}

/// The bank is written with no change, and read back with nothing under a minimum.
fn assert_compliant(bank: &Bank) {
    let (bytes, changes) = bank.to_vec().expect("written");
    assert_eq!(changes, []);
    let sf2 = parse(&bytes).expect("read again");
    assert_eq!(Bank::from_sf2(&sf2, text("fallback")).1, []);
    assert_eq!(bank.sample(first(bank).0).expect("there").fault(), None);
}

/// Spec: sf2/7.10#11
#[test]
fn a_repaired_loop_plays_what_it_played() {
    // A short loop, one with no points before it, one with none after it, both in a short
    // sample, a loop of one point, and a long one against the start.
    let cases = [
        (100, [20, 25]),
        (100, [2, 60]),
        (100, [40, 99]),
        (30, [4, 12]),
        (60, [10, 11]),
        (200, [0, 150]),
    ];
    for (length, [start, end]) in cases {
        let mut bank = read(length, [start, end], &[&[(54, 1)]]);
        let before = points(&bank);
        assert!(bank.to_vec().is_err(), "{start}..{end}");
        assert_eq!(bank.repair(first(&bank).0), Ok(true), "{start}..{end}");
        assert_compliant(&bank);
        assert!(first(&bank).1.is_matched(), "{start}..{end}");
        let after = points(&bank);
        assert_eq!(
            played(&after, ends(&bank), 1_000),
            played(&before, [start as usize, end as usize], 1_000),
            "{start}..{end}"
        );
        assert_eq!(bank.repair(first(&bank).0), Ok(false));
        assert_eq!(points(&bank), after);
    }
}

/// Spec: sf2/7.10#11
#[test]
fn a_repair_keeps_the_points_that_follow_a_loop_released() {
    // The loop offsets of the zone give the loop it plays, 20 to 27; 6 points follow it.
    let mut bank = read(33, [21, 25], &[&[(2, -1), (3, 2), (54, 3)]]);
    let before = points(&bank);
    assert_eq!(bank.repair(first(&bank).0), Ok(true));
    assert_compliant(&bank);
    let after = points(&bank);
    let [start, end] = ends(&bank);
    assert_eq!(
        played(&after, [start, end], 500),
        played(&before, [20, 27], 500)
    );
    // Whole periods were added, so the six points still follow the loop's last one.
    let tail = after.len() - 6;
    assert_eq!(after[tail..], before[27..]);
    assert_eq!(after[tail - 1], before[26]);
    assert_eq!((after.len() - before.len()) % 7, 0);
    let zone = &zones(&bank)[0].sample_generators;
    assert_eq!((zone.loop_start, zone.loop_end), (None, None));
}

#[test]
fn a_short_sample_no_zone_loops_gets_zeros_and_ends_where_it_did() {
    let mut bank = read(30, [0, 0], &[&[(1, -5)], &[]]);
    assert_eq!(bank.repair(first(&bank).0), Ok(true));
    assert_compliant(&bank);
    let mut expected: Vec<i16> = (1..=30).collect();
    expected.resize(48, 0);
    assert_eq!(points(&bank), expected);
    // 25 of 30 points before, and 25 of 48 now.
    let ends: Vec<_> = zones(&bank)
        .iter()
        .map(|z| (z.sample_generators.end, z.sample_generators.end_coarse))
        .collect();
    assert_eq!(ends, [(Some(-23), Some(0)), (None, None)]);
}

#[test]
fn what_cannot_be_repaired_is_left_as_it_was() {
    let refused = |mut bank: Bank| {
        let before = bank.clone();
        let error = bank.repair(first_index(&bank)).expect_err("refused");
        assert_eq!(bank, before);
        error
    };
    fn first_index(bank: &Bank) -> SampleIndex {
        bank.samples().next().expect("a sample").0
    }
    // Two loops, a zone that plays it unlooped, and loops that hold no points of the sample.
    let differ = read(100, [20, 25], &[&[(54, 1)], &[(3, 1), (54, 1)]]);
    assert!(matches!(
        refused(differ),
        RepairError::LoopsDiffer { zone: 1, .. }
    ));
    let unlooped = read(100, [20, 25], &[&[(54, 1)], &[]]);
    assert!(matches!(
        refused(unlooped),
        RepairError::AlsoUnlooped { zone: 1, .. }
    ));
    for header in [[25, 20], [90, 101]] {
        let outside = read(100, header, &[&[(54, 1)]]);
        assert!(matches!(refused(outside), RepairError::NoLoop { .. }));
    }

    let mut file = File::compressed();
    file.smpl = Some(stream(40));
    file.samples[0] = Sample::compressed(0, stream(40).len());
    file.samples[0].points[2..].copy_from_slice(&[0, 0]);
    let sf2 = parse(file.bytes().leak()).expect("read");
    let compressed = Bank::from_sf2(&sf2, text("fallback")).0;
    assert_eq!(refused(compressed), RepairError::Compressed);

    let mut file = File::default();
    file.info.push((*b"irom", b"1MGM\0\0".to_vec()));
    file.info
        .push((*b"iver", tutti_soundfont_file_testing::version(1, 36)));
    file.samples[0].kind = 0x8001;
    file.samples[0].points = [1_000, 1_040, 1_000, 1_000];
    let sf2 = parse(file.bytes().leak()).expect("read");
    let rom = Bank::from_sf2(&sf2, text("fallback")).0;
    assert_eq!(refused(rom), RepairError::Rom);
}

#[test]
fn a_sample_that_is_written_as_it_is_is_not_repaired() {
    let (mut bank, at, ..) = bank();
    assert_eq!(bank.repair(at), Ok(false));
}
