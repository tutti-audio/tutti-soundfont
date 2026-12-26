//! `Records`: a source read without its sample data says what `parse` says of the whole file.

use std::io::Cursor;
use tutti_soundfont_file::{ReadError, Records, parse};
use tutti_soundfont_file_testing as testing;

/// Both reads of `bytes` give the same records, or the same error.
fn same(bytes: &[u8]) {
    let whole = parse(bytes);
    let records = Records::read(Cursor::new(bytes));
    match (whole, records) {
        (Ok(sf2), Ok(records)) => {
            assert_eq!(records.version(), sf2.info().version);
            assert_eq!(records.presets(), sf2.presets());
            assert_eq!(records.instruments(), sf2.instruments());
            assert_eq!(records.samples(), sf2.samples());
            assert_eq!(records.ignored(), sf2.ignored());
        }
        (Err(whole), Err(ReadError::Parse(read))) => assert_eq!(read, whole),
        (whole, records) => panic!("{:?} and {records:?}", whole.map(|_| ())),
    }
}

/// A file of every chunk, with `sm24` and odd sizes.
fn file(minor: u16) -> Vec<u8> {
    let mut bank = testing::Bank::default();
    bank.info[0].1 = testing::version(2, minor);
    let mut riff = bank.riff();
    let points = riff.data_mut(b"smpl").len() / 2;
    let low = testing::Chunk::data(*b"sm24", vec![7; points.next_multiple_of(2)]);
    riff.list_mut(b"sdta").chunks.push(low);
    riff.bytes()
}

#[test]
fn every_cut_and_every_damaged_header_reads_alike() {
    for bytes in [file(4), file(1), testing::Bank::default().bytes()] {
        same(&bytes);
        for length in 0..bytes.len() {
            same(&bytes[..length]);
        }
        // Each byte of each chunk header and form, changed each way.
        for at in 0..bytes.len() {
            for value in [0, 1, 0x7F, 0xFF, b'L'] {
                let mut damaged = bytes.clone();
                damaged[at] = value;
                same(&damaged);
            }
        }
        let mut trailing = bytes.clone();
        trailing.extend([1, 2, 3]);
        same(&trailing);
    }
}

#[test]
fn the_sample_data_is_where_it_says() {
    let bytes = file(4);
    let sf2 = parse(&bytes).unwrap();
    let data = sf2.sample_data();
    let at = Records::read(Cursor::new(&bytes)).unwrap().sample_data();
    assert_eq!(at.points, data.frames());
    let smpl = at.smpl as usize;
    let points: Vec<i16> = bytes[smpl..smpl + 2 * at.points.get()]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&p| i16::from_le_bytes(p))
        .collect();
    assert!(points.iter().copied().eq(data.points()));
    let low = at.sm24.unwrap() as usize;
    assert_eq!(Some(&bytes[low..low + at.points.get()]), data.low_bytes());
}

/// A version 2.01 bank has an `sm24` that does not count, and no place is given for it.
#[test]
fn a_low_byte_chunk_that_does_not_count_has_no_place() {
    let at = Records::read(Cursor::new(file(1))).unwrap().sample_data();
    assert_eq!(at.sm24, None);
}

/// A version 3 writer may leave out the pad byte after an odd `smpl`, and then after the list and
/// the file around it.
#[test]
fn an_unpadded_version_3_file_reads_alike() {
    let mut riff = testing::Bank::compressed().riff();
    let smpl = riff.data_mut(b"smpl");
    if smpl.len().is_multiple_of(2) {
        smpl.push(1);
    }
    riff.list_mut(b"sdta").chunks[0].pad = false;
    riff.list_mut(b"sdta").pad = false;
    riff.pad = false;
    let bytes = riff.bytes();
    assert!(parse(&bytes).is_ok());
    same(&bytes);
}
