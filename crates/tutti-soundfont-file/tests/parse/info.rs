//! The INFO list and the sample data.

use crate::{one_ignored, read};
use tutti_soundfont_file::{ChunkId, Ignored, LowBytesFault, Text, Version};
use tutti_soundfont_file_testing::{Bank, version};

/// The default bank with the INFO sub-chunk `id` holding `data`, or without it.
fn with_info(id: &[u8; 4], data: Option<&[u8]>) -> Bank {
    let mut bank = Bank::default();
    bank.info.retain(|(other, _)| other != id);
    if let Some(data) = data {
        bank.info.push((*id, data.to_vec()));
    }
    bank
}

fn rom_of<'a>(sf2: &tutti_soundfont_file::Sf2<'a>) -> Option<(&'a [u8], Version)> {
    let rom = sf2.info().rom?;
    Some((rom.0.to_bytes(), rom.1))
}

fn string(id: &[u8; 4]) -> Ignored {
    Ignored::InfoString {
        chunk: ChunkId(*id),
    }
}

fn missing(id: &[u8; 4]) -> Ignored {
    Ignored::MissingInfo {
        chunk: ChunkId(*id),
    }
}

fn rom(id: &[u8; 4]) -> Ignored {
    Ignored::Rom {
        chunk: ChunkId(*id),
    }
}

/// Spec: sf2/3.2#2
#[test]
fn an_unknown_info_chunk_and_a_second_copy_are_ignored() {
    for (id, data) in [(*b"abcd", &b"x\0"[..]), (*b"INAM", b"other\0")] {
        let mut bank = Bank::default();
        bank.info.push((id, data.to_vec()));
        let (sf2, what) = one_ignored(&bank);
        assert_eq!(what, Ignored::InfoChunk { chunk: ChunkId(id) });
        assert_eq!(sf2.info().name.map(Text::to_bytes), Some(&b"test"[..]));
    }
}

/// Spec: sf2/5.2#1
#[test]
fn an_unusable_isng_reads_as_emu8000() {
    let (sf2, what) = one_ignored(&with_info(b"isng", None));
    assert_eq!(what, missing(b"isng"));
    assert_eq!(sf2.info().engine.to_bytes(), b"EMU8000");
    let (sf2, what) = one_ignored(&with_info(b"isng", Some(b"E-mu 10K1")));
    assert_eq!(what, string(b"isng"));
    assert_eq!(sf2.info().engine.to_bytes(), b"EMU8000");
}

/// Spec: sf2/5.2#2
#[test]
fn a_terminated_engine_name_is_kept_as_written() {
    let sf2 = read(&with_info(b"isng", Some(b"emu8000\0")));
    assert_eq!(sf2.info().engine.to_bytes(), b"emu8000");
}

/// Spec: sf2/5.3#1
#[test]
fn an_unusable_name_is_ignored() {
    let (sf2, what) = one_ignored(&with_info(b"INAM", None));
    assert_eq!((what, sf2.info().name), (missing(b"INAM"), None));
    let (sf2, what) = one_ignored(&with_info(b"INAM", Some(b"ab\0c")));
    assert_eq!((what, sf2.info().name), (string(b"INAM"), None));
}

/// Spec: sf2/5.6#1, sf2/5.7#1, sf2/5.8#1, sf2/5.9#1, sf2/5.10#1, sf2/5.11#1
#[test]
fn the_optional_strings_are_terminated_ascii_or_ignored() {
    let read_as = |id: &[u8; 4], data: &[u8]| {
        let sf2 = read(&with_info(id, Some(data)));
        let info = sf2.info();
        let fields = [
            (b"ICRD", info.date),
            (b"IENG", info.engineers),
            (b"IPRD", info.product),
            (b"ICOP", info.copyright),
            (b"ICMT", info.comments),
            (b"ISFT", info.tools),
        ];
        let field = fields.iter().find(|(other, _)| *other == id).unwrap().1;
        (field.map(Text::to_bytes), sf2.ignored().to_vec())
    };
    for id in [b"ICRD", b"IENG", b"IPRD", b"ICOP", b"ICMT", b"ISFT"] {
        assert_eq!(read_as(id, b"May\0"), (Some(&b"May"[..]), vec![]));
        for bad in [&b"May "[..], b"\xa9 E-mu\0"] {
            assert_eq!(read_as(id, bad), (None, vec![string(id)]));
        }
    }
}

/// Spec: sf2/5#1, sf2/5.10#1
#[test]
fn a_string_over_its_limit_is_ignored() {
    let long = |length: usize| {
        let mut data = vec![b'a'; length];
        data[length - 1] = 0;
        data
    };
    for (id, limit) in [(b"INAM", 256), (b"ICOP", 256), (b"ICMT", 65_536)] {
        assert_eq!(read(&with_info(id, Some(&long(limit)))).ignored(), []);
        let (_, what) = one_ignored(&with_info(id, Some(&long(limit + 2))));
        assert_eq!(what, string(id));
    }
}

/// Spec: sf2/5.4#1, sf2/5.5#1, sf2/5.5#2
#[test]
fn a_rom_is_named_by_both_chunks_or_not_at_all() {
    let bank = |irom: Option<&[u8]>, iver: Option<&[u8]>| {
        let mut bank = Bank::default();
        bank.info.extend(irom.map(|d| (*b"irom", d.to_vec())));
        bank.info.extend(iver.map(|d| (*b"iver", d.to_vec())));
        bank
    };
    let revision = version(1, 36);
    let sf2 = read(&bank(Some(b"1MGM\0\0"), Some(&revision)));
    let both = (
        &b"1MGM"[..],
        Version {
            major: 1,
            minor: 36,
        },
    );
    assert_eq!((rom_of(&sf2), sf2.ignored()), (Some(both), &[][..]));
    for (irom, iver, at_fault) in [
        (Some(&b"1MGM"[..]), Some(&revision[..]), b"irom"),
        (Some(b"1MGM\0\0"), Some(b"\x01\0"), b"iver"),
        (Some(b"1MGM\0\0"), None, b"iver"),
        (None, Some(&revision[..]), b"irom"),
    ] {
        let (sf2, what) = one_ignored(&bank(irom, iver));
        assert_eq!((rom_of(&sf2), what), (None, rom(at_fault)));
    }
}

/// Spec: sf2/6.1#1
#[test]
fn smpl_points_are_signed_little_endian() {
    let mut bank = Bank {
        smpl: Some(vec![0x34, 0x12, 0x00, 0x80, 0xff, 0xff]),
        ..Bank::default()
    };
    bank.samples[0].points = [0, 3, 0, 3];
    let data = read(&bank).sample_data();
    assert_eq!(data.points().collect::<Vec<_>>(), [0x1234, i16::MIN, -1]);
    assert_eq!(data.frames().get(), 3);
    assert!(data.wide_points().is_none() && data.low_bytes().is_none());
}

/// A bank of `points` points `0x1234` with `low` bytes `0x56`.
fn wide(points: usize, low: usize) -> Bank {
    let mut bank = Bank {
        smpl: Some([0x34, 0x12].repeat(points)),
        sm24: Some(vec![0x56; low]),
        ..Bank::default()
    };
    bank.samples[0].points = [0, 2, 0, 2];
    bank
}

/// Spec: sf2/6.2#1, sf2/6.2#4
#[test]
fn low_bytes_extend_a_point() {
    for (points, low) in [(4, 4), (5, 6)] {
        let sf2 = read(&wide(points, low));
        assert_eq!(sf2.ignored(), []);
        let data = sf2.sample_data();
        assert_eq!(data.low_bytes(), Some(&vec![0x56; points][..]));
        let wide: Vec<i32> = data.wide_points().unwrap().map(i32::from).collect();
        assert_eq!(wide, vec![0x12_3456; points]);
    }
}

/// Spec: sf2/6.2#2, sf2/6.2#3, sf2/6.2#4, sf2/6.2#5
#[test]
fn an_ignored_sm24_leaves_16_bits() {
    let mut without = wide(4, 4);
    without.smpl = None;
    without.samples[0].points = [0; 4];
    let mut old = wide(4, 4);
    old.info[0].1 = version(2, 1);
    for (bank, fault, points) in [
        (without, LowBytesFault::NoSampleData, 0),
        (old, LowBytesFault::Version, 4),
        // Half of smpl is 5: the size is 6, not 5, and not 8.
        (wide(5, 5), LowBytesFault::Size, 5),
        (wide(4, 6), LowBytesFault::Size, 4),
    ] {
        let (sf2, what) = one_ignored(&bank);
        assert_eq!(what, Ignored::LowBytes { fault });
        let data = sf2.sample_data();
        assert!(data.wide_points().is_none() && data.low_bytes().is_none());
        assert_eq!(data.points().collect::<Vec<_>>(), vec![0x1234; points]);
    }
}
