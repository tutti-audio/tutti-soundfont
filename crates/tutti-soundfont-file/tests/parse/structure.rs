//! What refuses a file, and the container it is in.

use crate::{read, refused};
use tutti_soundfont_file::{ChunkId, ParseError, Text, Version, parse};
use tutti_soundfont_file_testing::{Bank, Chunk, instrument, sample, version, zone};

const fn id(id: &[u8; 4]) -> ChunkId {
    ChunkId(*id)
}

/// The default bank with one damage done to its chunks.
fn damaged(damage: impl FnOnce(&mut Chunk)) -> ParseError {
    let mut riff = Bank::default().riff();
    damage(&mut riff);
    refused(&riff.bytes())
}

#[test]
fn a_sound_bank_is_read_with_nothing_ignored() {
    let sf2 = read(&Bank::default());
    assert_eq!(sf2.ignored(), []);
    assert_eq!(sf2.presets().len(), 1);
    assert_eq!(sf2.instruments().len(), 1);
    assert_eq!(sf2.samples().len(), 1);
}

/// Spec: sf2/3.3#1
#[test]
fn each_cut_of_a_bank_is_refused() {
    let bytes = Bank::default().bytes();
    for length in 0..bytes.len() {
        assert!(parse(&bytes[..length]).is_err(), "{length} bytes were read");
    }
    let mut longer = bytes;
    longer.extend([0, 0]);
    assert_eq!(refused(&longer), ParseError::TrailingBytes { bytes: 2 });
}

/// Spec: sf2/3.3#1
#[test]
fn a_chunk_size_past_its_list_is_refused() {
    let mut bytes = Bank::default().bytes();
    let at = bytes.windows(4).position(|w| w == b"shdr").unwrap();
    bytes[at + 4] += 2;
    let cut = ParseError::Truncated { chunk: id(b"shdr") };
    assert_eq!(refused(&bytes), cut);
}

/// Spec: sf2/3.1#1
#[test]
fn an_odd_chunk_takes_a_pad_byte() {
    let mut bank = Bank::default();
    // Seven bytes of name: the next sub-chunk is found only past the pad.
    bank.info[2].1 = b"seven!\0".to_vec();
    bank.info.push((*b"ICMT", b"after\0".to_vec()));
    let sf2 = read(&bank);
    assert_eq!(sf2.info().name.map(Text::to_bytes), Some(&b"seven!"[..]));
    assert_eq!(sf2.info().comments.map(Text::to_bytes), Some(&b"after"[..]));
    assert_eq!(sf2.ignored(), []);
}

/// Spec: sf2/3.2#1
#[test]
fn a_file_is_riff_sfbk_of_three_lists() {
    assert_eq!(refused(b"OggS\0\0\0\0\0\0\0\0"), ParseError::NotRiff);
    let form = damaged(|riff| riff.form = Some(*b"WAVE"));
    assert_eq!(form, ParseError::NotSoundFont);
    for list in [b"INFO", b"sdta", b"pdta"] {
        let missing = damaged(|riff| riff.chunks.retain(|c| c.form != Some(*list)));
        assert_eq!(missing, ParseError::MissingChunk { chunk: id(list) });
    }
}

/// Spec: sf2/3.1#2
#[test]
fn the_lists_and_the_nine_keep_their_order() {
    let lists = damaged(|riff| riff.chunks.swap(1, 2));
    assert_eq!(lists, ParseError::ChunkOrder { chunk: id(b"sdta") });
    let nine = damaged(|riff| riff.list_mut(b"pdta").chunks.swap(2, 3));
    assert_eq!(nine, ParseError::ChunkOrder { chunk: id(b"pmod") });

    let mut bank = Bank::default();
    bank.info.reverse();
    assert_eq!(read(&bank).ignored(), []);
}

/// Spec: sf2/10.1#1
#[test]
fn each_of_the_nine_is_required() {
    for chunk in [
        b"phdr", b"pbag", b"pmod", b"pgen", b"inst", b"ibag", b"imod", b"igen", b"shdr",
    ] {
        let missing = damaged(|riff| riff.list_mut(b"pdta").chunks.retain(|c| c.id != *chunk));
        assert_eq!(missing, ParseError::MissingChunk { chunk: id(chunk) });
    }
}

/// Spec: sf2/10.2#1
#[test]
fn an_unknown_chunk_outside_info_is_refused() {
    let unknown = |chunk: &[u8; 4], list: &[u8; 4]| ParseError::UnknownChunk {
        chunk: id(chunk),
        list: id(list),
    };
    let extra = || Chunk::data(*b"abcd", vec![0; 2]);
    let top = damaged(|riff| riff.chunks.push(extra()));
    assert_eq!(top, unknown(b"abcd", b"RIFF"));
    let data = damaged(|riff| riff.list_mut(b"sdta").chunks.push(extra()));
    assert_eq!(data, unknown(b"abcd", b"sdta"));
    let preset = damaged(|riff| riff.list_mut(b"pdta").chunks.push(extra()));
    assert_eq!(preset, unknown(b"abcd", b"pdta"));
    let twice = damaged(|riff| {
        let pdta = &mut riff.list_mut(b"pdta").chunks;
        pdta.push(pdta[8].clone());
    });
    assert_eq!(twice, unknown(b"shdr", b"pdta"));
}

/// Spec: sf2/5.1#1
#[test]
fn ifil_is_required_and_four_bytes() {
    let mut bank = Bank::default();
    bank.info.remove(0);
    let missing = ParseError::MissingChunk { chunk: id(b"ifil") };
    assert_eq!(refused(&bank.bytes()), missing);
    let mut bank = Bank::default();
    bank.info[0].1.extend([0, 0]);
    assert_eq!(refused(&bank.bytes()), ParseError::VersionSize { size: 6 });
}

/// Spec: sf2/1.4#1
#[test]
fn another_major_version_is_refused() {
    for major in [1, 3] {
        let mut bank = Bank::default();
        bank.info[0].1 = version(major, 1);
        let other = ParseError::UnsupportedVersion {
            version: Version { major, minor: 1 },
        };
        assert_eq!(refused(&bank.bytes()), other);
    }
}

/// Spec: sf2/5.1#2
#[test]
fn a_later_minor_version_is_read() {
    let mut bank = Bank::default();
    bank.info[0].1 = version(2, 11);
    let minor = read(&bank).info().version;
    assert_eq!(
        minor,
        Version {
            major: 2,
            minor: 11
        }
    );
}

/// Spec: sf2/7.2#1, sf2/7.6#1, sf2/7.10#1, sf2/7.3#1, sf2/7.4#1, sf2/7.5#1, sf2/7.7#1
#[test]
fn a_size_that_is_no_whole_number_of_records_is_refused() {
    for chunk in [
        b"phdr", b"pbag", b"pmod", b"pgen", b"inst", b"ibag", b"imod", b"igen", b"shdr",
    ] {
        let mut size = 0;
        let error = damaged(|riff| {
            let data = riff.data_mut(chunk);
            data.extend([0, 0]);
            size = data.len();
        });
        let chunk = id(chunk);
        assert_eq!(error, ParseError::RecordSize { chunk, size });
    }
}

/// Spec: sf2/7.2#1, sf2/7.6#1, sf2/7.10#1
#[test]
fn a_header_chunk_has_its_records() {
    for (chunk, record) in [(b"phdr", 38), (b"inst", 22)] {
        let error = damaged(|riff| riff.data_mut(chunk).truncate(record));
        let chunk = id(chunk);
        assert_eq!(error, ParseError::TooFewRecords { chunk, records: 1 });
    }
    let error = damaged(|riff| riff.data_mut(b"shdr").clear());
    let chunk = id(b"shdr");
    assert_eq!(error, ParseError::TooFewRecords { chunk, records: 0 });
}

/// Two presets and two instruments of two zones each, every zone with a modulator, so that each
/// index has something to go down from.
fn two_of_each() -> Bank {
    let mut bank = Bank::default();
    let modulator = tutti_soundfont_file_testing::modulator(2, 48, 10);
    let mut preset = zone([instrument(0)]);
    preset.modulators.push(modulator);
    let mut inner = zone([sample(0)]);
    inner.modulators.push(modulator);
    bank.presets[0].zones = vec![preset.clone(), preset.clone()];
    bank.presets.push(bank.presets[0].clone());
    bank.instruments[0].zones = vec![inner.clone(), inner.clone()];
    bank.instruments.push(bank.instruments[0].clone());
    bank
}

/// The index at `offset` of record `record` in `chunk` of `size`-byte records.
fn index_error(
    chunk: &[u8; 4],
    size: usize,
    record: usize,
    offset: usize,
    value: u16,
) -> ParseError {
    let mut riff = two_of_each().riff();
    let at = record * size + offset;
    riff.data_mut(chunk)[at..at + 2].copy_from_slice(&value.to_le_bytes());
    refused(&riff.bytes())
}

/// Spec: sf2/7.2#2, sf2/7.6#2, sf2/10.1#1
#[test]
fn header_indices_go_up_and_end_at_the_bags() {
    for (chunk, size, offset, into) in [(b"phdr", 38, 24, b"pbag"), (b"inst", 22, 20, b"ibag")] {
        let error = ParseError::Indices {
            chunk: id(chunk),
            into: id(into),
        };
        // Down: the second header starts before the first one's end, 2, and then goes back.
        assert_eq!(index_error(chunk, size, 0, offset, 3), error);
        // The terminal index does not match the number of bags, 5.
        assert_eq!(index_error(chunk, size, 2, offset, 3), error);
        assert_eq!(index_error(chunk, size, 2, offset, 5), error);
    }
}

/// Spec: sf2/7.3#1, sf2/7.7#1, sf2/10.1#1
#[test]
fn bag_indices_go_up_and_end_at_their_lists() {
    for (bag, generators, modulators) in [(b"pbag", b"pgen", b"pmod"), (b"ibag", b"igen", b"imod")]
    {
        for (offset, into) in [(0, generators), (2, modulators)] {
            let error = ParseError::Indices {
                chunk: id(bag),
                into: id(into),
            };
            assert_eq!(index_error(bag, 4, 1, offset, 3), error);
            assert_eq!(index_error(bag, 4, 4, offset, 3), error);
            assert_eq!(index_error(bag, 4, 4, offset, 5), error);
        }
    }
}

/// Spec: sf2/7.5#7
#[test]
fn an_instrument_past_the_terminal_one_is_refused() {
    let mut bank = Bank::default();
    bank.presets[0].zones = vec![zone([instrument(1)])];
    let error = ParseError::NoSuchInstrument { index: 1 };
    assert_eq!(refused(&bank.bytes()), error);
}

/// Spec: sf2/7.9#1
#[test]
fn a_sample_past_the_terminal_one_is_refused() {
    let mut bank = Bank::default();
    bank.instruments[0].zones = vec![zone([sample(1)])];
    let error = ParseError::NoSuchSample { index: 1 };
    assert_eq!(refused(&bank.bytes()), error);
}

/// Spec: sf2/6#1
#[test]
fn smpl_is_optional_and_even() {
    let bank = Bank {
        smpl: Some(vec![0; 189]),
        ..Bank::default()
    };
    let odd = ParseError::OddSampleData { size: 189 };
    assert_eq!(refused(&bank.bytes()), odd);

    let mut bank = Bank {
        smpl: None,
        ..Bank::default()
    };
    bank.samples[0].points = [0; 4];
    let sf2 = read(&bank);
    assert_eq!(sf2.sample_data().frames().get(), 0);
    assert_eq!(sf2.ignored(), []);
}
