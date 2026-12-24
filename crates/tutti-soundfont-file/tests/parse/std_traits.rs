//! The model through the traits and names of std.

use crate::read;
use std::borrow::Cow;
use std::ops::{Bound, RangeBounds, RangeInclusive};
use tutti_midi1::U7;
use tutti_midi1::channel_voice::NoteNumber;
use tutti_soundfont_file::{
    ChunkId, Destination, Ignored, KeyRange, Level, LowBytesFault, Sf2, ValueGenerator,
    VelocityRange,
};
use tutti_soundfont_file_testing::{
    Bank, Instrument, Sample, amount, instrument, modulator, sample, zone,
};

/// A bank whose preset names its second instrument, which names its second sample and links its
/// first modulator to its second.
fn second_of_each() -> Sf2<'static> {
    let mut bank = Bank::default();
    bank.samples.push(Sample {
        name: "other sample",
        ..Sample::default()
    });
    let mut inner = zone([amount(17, -3), amount(48, 7), sample(1)]);
    // Velocity into modulator 1, whose source is `link`.
    inner.modulators = vec![modulator(2, 0x8001, 1), modulator(127, 48, 1)];
    bank.instruments.push(Instrument {
        name: "other instrument",
        zones: vec![inner],
    });
    bank.presets[0].zones = vec![zone([instrument(1)])];
    read(&bank)
}

#[test]
fn a_bank_is_indexed_by_its_own_indices() {
    let sf2 = second_of_each();
    let named = sf2.presets()[0].zones[0].instrument;
    assert_eq!(sf2[named].name.as_text().to_bytes(), b"other instrument");
    let named = sf2[named].zones[0].sample;
    assert_eq!(sf2[named].name.as_text().to_bytes(), b"other sample");
}

#[test]
#[should_panic(expected = "index out of bounds")]
fn an_instrument_index_past_the_list_panics() {
    let other = second_of_each();
    let _ = &read(&Bank::default())[other.presets()[0].zones[0].instrument];
}

#[test]
#[should_panic(expected = "index out of bounds")]
fn a_sample_index_past_the_list_panics() {
    let other = second_of_each();
    let _ = &read(&Bank::default())[other.instruments()[1].zones[0].sample];
}

#[test]
fn each_index_converts_to_its_position() {
    let sf2 = second_of_each();
    let inner = &sf2.instruments()[1].zones[0];
    assert_eq!(usize::from(sf2.presets()[0].zones[0].instrument), 1);
    assert_eq!(usize::from(inner.sample), 1);
    let Destination::Link(to) = inner.modulators[0].destination else {
        panic!("a link");
    };
    assert_eq!(usize::from(to), 1);
}

#[test]
fn a_text_field_reads_as_bytes_str_and_lossy() {
    let mut bank = Bank::default();
    bank.info[1].1 = b"E-mu\0".to_vec();
    // Latin-1, a quote and a tab: not UTF-8, and not printable as they are.
    bank.info[2].1 = b"caf\xe9 \"\t\0".to_vec();
    let info = *read(&bank).info();

    let engine = info.engine;
    assert_eq!(engine.to_bytes(), b"E-mu");
    assert_eq!(engine.to_str(), Ok("E-mu"));
    assert!(matches!(engine.to_string_lossy(), Cow::Borrowed("E-mu")));

    let name = info.name.unwrap();
    assert_eq!(name.to_bytes(), b"caf\xe9 \"\t");
    assert_eq!(name.to_str().map_err(|e| e.valid_up_to()), Err(3));
    assert_eq!(name.to_string_lossy(), "caf\u{fffd} \"\t");
    assert_eq!(name.to_string(), r#"caf\xe9 \"\t"#);
    assert_eq!(format!("{name:?}"), r#""caf\xe9 \"\t""#);
}

#[test]
fn a_name_is_its_text_up_to_the_first_zero() {
    let sf2 = read(&Bank::default());
    let name = sf2.samples()[0].name;
    assert_eq!(name.as_text().to_str(), Ok("sample"));
    assert_eq!(format!("{name:?}"), r#"Name("sample")"#);
}

#[test]
fn the_ranges_are_range_bounds() {
    let note = |n| NoteNumber::new(n).unwrap();
    let seven = |n| U7::new(n).unwrap();
    let keys = KeyRange::new(note(10), note(20)).unwrap();
    let velocities = VelocityRange::new(seven(3), seven(4)).unwrap();
    assert_eq!(keys.start_bound(), Bound::Included(&note(10)));
    assert_eq!(keys.end_bound(), Bound::Included(&note(20)));
    assert!(RangeBounds::contains(&velocities, &seven(4)));
    assert!(!RangeBounds::contains(&velocities, &seven(5)));
    assert_eq!(RangeInclusive::from(keys), note(10)..=note(20));
    assert_eq!(RangeInclusive::from(velocities), seven(3)..=seven(4));
    assert_eq!(RangeInclusive::from(KeyRange::FULL), note(0)..=note(127));
    assert_eq!(
        RangeInclusive::from(VelocityRange::FULL),
        seven(0)..=seven(127)
    );
}

#[test]
fn a_reference_to_the_amounts_iterates_them() {
    let sf2 = second_of_each();
    let amounts = &sf2.instruments()[1].zones[0].generators;
    let mut seen = Vec::new();
    for (generator, value) in amounts {
        seen.push((generator, value));
    }
    let expected = [
        (ValueGenerator::Pan, -3),
        (ValueGenerator::InitialAttenuation, 7),
    ];
    assert_eq!(seen, expected);
    let (low, high) = amounts.iter().size_hint();
    assert!(low <= 2 && high.is_some_and(|high| high >= 2));
}

#[test]
fn what_was_ignored_displays_as_a_phrase() {
    use Ignored as I;
    let chunk = ChunkId(*b"INAM");
    let level = Level::Preset;
    let record = 7;
    let rows: [(Ignored, &str); 34] = [
        (
            I::InfoChunk { chunk },
            "an unknown or repeated INAM chunk in the INFO list",
        ),
        (
            I::InfoString { chunk },
            "the INAM string is unterminated, too long or not ASCII",
        ),
        (
            I::MissingInfo { chunk },
            "the mandatory INAM chunk is absent",
        ),
        (
            I::Rom { chunk },
            "the ROM is not identified: INAM is absent or unusable",
        ),
        (
            I::LowBytes {
                fault: LowBytesFault::NoSampleData,
            },
            "the sm24 chunk does not count: there is no smpl chunk to extend",
        ),
        (
            I::LowBytes {
                fault: LowBytesFault::Version,
            },
            "the sm24 chunk does not count: the file's version is below 2.04",
        ),
        (
            I::LowBytes {
                fault: LowBytesFault::Size,
            },
            "the sm24 chunk does not count: its size is not half that of smpl, rounded up to even",
        ),
        (
            I::Unreferenced { chunk, records: 2 },
            "nothing reaches some records of INAM (2 of them)",
        ),
        (
            I::ZonelessPreset { record },
            "the preset at phdr record 7 has no zone",
        ),
        (
            I::ZonelessInstrument { record },
            "the instrument at inst record 7 has no zone",
        ),
        (
            I::ZoneWithoutTerminal { level, record },
            "the preset zone at bag record 7 lacks its closing generator",
        ),
        (
            I::EmptyGlobalZone {
                level: Level::Instrument,
                record,
            },
            "the instrument global zone at bag record 7 is empty",
        ),
        (
            I::GeneratorAfterTerminal { level, record },
            "preset generator record 7 follows the zone's closing generator",
        ),
        (
            I::MisplacedRange { level, record },
            "preset generator record 7 is a range out of its place",
        ),
        (
            I::RepeatedGenerator { level, record },
            "preset generator record 7 is replaced by a later one",
        ),
        (
            I::UnknownGenerator { level, record },
            "preset generator record 7 has an unknown or unused operator",
        ),
        (
            I::WrongLevelGenerator { level, record },
            "preset generator record 7 may not appear in that zone",
        ),
        (
            I::IllegalAmount { level, record },
            "preset generator record 7 has an illegal amount",
        ),
        (
            I::UnknownSource { level, record },
            "preset modulator record 7 has an unknown source",
        ),
        (
            I::UnknownTransform { level, record },
            "preset modulator record 7 has an unknown transform",
        ),
        (
            I::UnknownDestination { level, record },
            "preset modulator record 7 has an unknown destination",
        ),
        (
            I::RepeatedModulator { level, record },
            "preset modulator record 7 is replaced by a later one",
        ),
        (
            I::LinkedAmountSource { level, record },
            "preset modulator record 7 has a link as its amount source",
        ),
        (
            I::DanglingLink { level, record },
            "preset modulator record 7 links to no modulator that takes a link",
        ),
        (
            I::CircularLink { level, record },
            "preset modulator record 7 is part of a circle of links",
        ),
        (
            I::UnlinkedSource { level, record },
            "nothing links to preset modulator record 7, whose source is a link",
        ),
        (
            I::SampleType { record },
            "shdr record 7 has an undefined sample type",
        ),
        (
            I::SampleLink { record },
            "shdr record 7 links to no partner and reads as mono",
        ),
        (
            I::SampleBounds { record },
            "shdr record 7 has points outside the sample data or out of order",
        ),
        (
            I::CompressedInVersion2 { record },
            "shdr record 7 is flagged as compressed in a version 2 file",
        ),
        (
            I::StreamBounds { record },
            "shdr record 7 has a byte range that is empty or outside the sample data",
        ),
        (
            I::StreamLoop { record },
            "shdr record 7 has loop points past the decoded length of its stream",
        ),
        (
            I::SampleRate { record },
            "shdr record 7 has a rate of 0, read as 400 Hz",
        ),
        (
            I::OriginalKey { record },
            "shdr record 7 has an illegal original key, read as 60",
        ),
    ];
    for (what, text) in rows {
        assert_eq!(what.to_string(), text);
    }
    assert_eq!(Level::Preset.to_string(), "preset");
    assert_eq!(Level::Instrument.to_string(), "instrument");
    assert_eq!(
        LowBytesFault::Size.to_string(),
        "its size is not half that of smpl, rounded up to even"
    );
}
