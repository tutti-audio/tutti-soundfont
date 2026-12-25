//! Banks with compressed samples: what of one is kept when it is read, and the version 3 file
//! it is written as.
//!
//! The streams here are Ogg pages shaped as a Vorbis stream is, and nothing is decoded.

use crate::{name, text};
use tutti_buffers::I24;
use tutti_soundfont_file::{
    Bank, Change, Content, Pcm, SampleChannel, SampleFault, SampleSource, Sf2, Version, parse,
};
use tutti_soundfont_file_testing as testing;
use tutti_soundfont_file_testing::{page, sample, stream, version, zone};

/// The point after 48 points of PCM and the 46 zeros that follow them, as a byte of `smpl`.
const AFTER_PCM: usize = 2 * (48 + 46);
/// Where the channel count of a [`stream`] is: after the page header, its one segment size, the
/// signature and the version.
const CHANNELS: usize = 27 + 1 + 7 + 4;

/// The points of the PCM sample, and its zero points.
fn pcm_bytes() -> Vec<u8> {
    let points = (1..=48_i16).chain([0; 46]);
    points.flat_map(i16::to_le_bytes).collect()
}

fn named(mut sample: testing::Sample, name: &'static str) -> testing::Sample {
    sample.name = name;
    sample
}

/// A version 3.4 file of these samples over `smpl`, each in a zone of one instrument, two
/// samples keys apart.
fn file(smpl: Vec<u8>, samples: Vec<testing::Sample>) -> testing::Bank {
    let zones = (0..samples.len()).map(|at| {
        let key = at as u8;
        zone([testing::keys(key, key), sample(at as i16)])
    });
    let mut file = testing::Bank {
        smpl: Some(smpl),
        instruments: vec![testing::Instrument {
            name: "instrument",
            zones: zones.collect(),
        }],
        samples,
        ..testing::Bank::default()
    };
    file.info[0].1 = version(3, 4);
    file
}

/// A file of a compressed sample that comes before a PCM one in the headers, over `smpl` laid
/// out as a written file has it: the PCM points, then the stream, then a zero byte to an even
/// size.
fn mixed() -> testing::Bank {
    let tone = stream(200);
    let mut smpl = pcm_bytes();
    smpl.extend(&tone);
    assert_eq!(smpl.len() % 2, 1);
    smpl.push(0);
    let compressed = named(testing::Sample::compressed(AFTER_PCM, tone.len()), "tone");
    let pcm = named(testing::Sample::default(), "points");
    file(smpl, vec![compressed, pcm])
}

#[track_caller]
fn convert(file: &testing::Bank) -> (Bank, Vec<Change>) {
    let bytes = file.bytes();
    let sf2 = parse(&bytes).expect("the file is read");
    Bank::from_sf2(&sf2, text("fallback"))
}

/// The bytes a header of `sf2` names as its stream.
#[track_caller]
fn stored<'a>(sf2: &Sf2<'a>, at: usize) -> &'a [u8] {
    let SampleSource::Compressed(span) = sf2.samples()[at].source else {
        panic!("sample {at} is not compressed");
    };
    sf2.sample_data().stream(span).expect("a stream")
}

#[test]
fn a_compressed_sample_is_kept_as_its_bytes() {
    let (bank, changes) = convert(&testing::Bank::compressed());
    assert_eq!(changes, []);
    let (_, sample) = bank.samples().next().expect("the sample");
    let Content::Stream(kept) = &sample.content else {
        panic!("a stream, not {:?}", sample.content);
    };
    assert_eq!(kept.bytes(), stream(200));
    assert_eq!((kept.length(), kept.loop_range()), (200, 8..40));
}

/// A stream is written where the PCM points end, whatever the order of the samples, with no
/// zero points after it: the written file is the one the layout builder makes.
///
/// Spec: sf3/smpl#2
#[test]
fn pcm_precedes_streams() {
    let file = mixed();
    let (bank, changes) = convert(&file);
    assert_eq!(changes, []);
    assert_eq!(bank.to_vec().expect("written").0, file.bytes());
}

/// The same bytes, checked field by field on what is read back.
///
/// Spec: sf3/version#3, sf3/shdr#5
#[test]
fn a_compressed_header_states_bytes_and_decoded_points() {
    let (bank, _) = convert(&mixed());
    let bytes = bank.to_vec().expect("written").0;
    let sf2 = parse(&bytes).expect("a written file is read");
    assert_eq!(sf2.ignored(), []);
    assert_eq!(sf2.info().version, Version { major: 3, minor: 4 });
    // The stream's header: the terminal record ends the file, and the PCM sample's comes before it.
    let record = &bytes[bytes.len() - 3 * 46..][..46];
    let number = |at: usize| u32::from_le_bytes(record[at..at + 4].try_into().unwrap());
    let end = AFTER_PCM + stream(200).len();
    assert_eq!(number(20), AFTER_PCM as u32);
    assert_eq!(number(24), end as u32);
    assert_eq!((number(28), number(32)), (8, 40));
    assert_eq!(record[44..], (0x10_u16 | 1).to_le_bytes());
}

#[test]
fn streams_are_written_byte_for_byte() {
    // Two streams that differ, the first of odd length, with other bytes between them.
    let first = stream(200);
    let second = [stream(100), vec![7; 3]].concat();
    let smpl = [&first[..], &[0xaa; 5], &second].concat();
    let samples = vec![
        named(testing::Sample::compressed(0, first.len()), "first"),
        named(
            testing::Sample::compressed(first.len() + 5, second.len()),
            "second",
        ),
    ];
    let (bank, changes) = convert(&file(smpl, samples));
    assert_eq!(changes, []);
    let bytes = bank.to_vec().expect("written").0;
    let sf2 = parse(&bytes).expect("a written file is read");
    assert_eq!(sf2.ignored(), []);
    assert_eq!(stored(&sf2, 0), first);
    assert_eq!(stored(&sf2, 1), second);
    // Back to back, from the start of a `smpl` with no PCM.
    let joined = [&first[..], &second].concat();
    assert_eq!(
        &bytes[bytes_at(&bytes, b"smpl") + 8..][..joined.len()],
        joined
    );
    assert_eq!(Bank::from_sf2(&sf2, text("fallback")).0, bank);
}

/// Where the chunk `id` starts.
#[track_caller]
fn bytes_at(file: &[u8], id: &[u8; 4]) -> usize {
    file.windows(4).position(|w| w == id).expect("the chunk")
}

/// A bank with no compressed sample is a version 2.04 file, whatever the file it was read
/// from, and a compressed one that is taken out leaves such a file.
#[test]
fn a_bank_without_a_stream_is_written_as_version_2() {
    let (mut bank, _) = convert(&mixed());
    let (compressed, _) = bank.samples().next().expect("the stream");
    let (at, instrument) = bank.instruments().next().expect("the instrument");
    let mut instrument = instrument.clone();
    instrument.zones.remove(0);
    bank.set_instrument(at, instrument).expect("in place");
    bank.remove_sample(compressed).expect("unused");

    let mut expected = testing::Bank::default();
    expected.info[0].1 = version(2, 4);
    expected.instruments[0].zones = vec![zone([testing::keys(1, 1), sample(0)])];
    expected.samples = vec![named(testing::Sample::default(), "points")];
    assert_eq!(bank.to_vec().expect("written").0, expected.bytes());
}

/// `sm24` is half of the whole of `smpl`, rounded up to even, and zero beside the streams.
///
/// Spec: sf3/sm24#2
#[test]
fn sm24_covers_the_streams_with_zeros() {
    let (mut bank, _) = convert(&mixed());
    let (at, mut pcm) = bank
        .samples()
        .nth(1)
        .map(|(at, s)| (at, s.clone()))
        .expect("the points");
    let points: Vec<I24> = (1..=48).map(|p| I24::new(p * 257).unwrap()).collect();
    pcm.content = Content::Pcm(Pcm::new(points.clone()).expect("a sample"));
    bank.set_sample(at, pcm).expect("in place");

    let bytes = bank.to_vec().expect("written").0;
    let sf2 = parse(&bytes).expect("a written file is read");
    assert_eq!(sf2.ignored(), []);
    let data = sf2.sample_data();
    let low = data.low_bytes().expect("sm24 counts");
    let size = (AFTER_PCM + stream(200).len()).div_ceil(2);
    assert_eq!(data.frames().get(), size);
    let at = bytes_at(&bytes, b"sm24");
    let stated = u32::from_le_bytes(bytes[at + 4..at + 8].try_into().unwrap());
    assert_eq!(stated as usize, size.next_multiple_of(2));
    let expected: Vec<u8> = points.iter().map(|p| p.to_le_bytes()[0]).collect();
    assert_eq!(low[..48], expected);
    assert!(low[48..].iter().all(|&b| b == 0));
    assert_eq!(stored(&sf2, 0), stream(200));
}

/// Spec: sf3/link#2
#[test]
fn the_links_of_compressed_samples_are_written() {
    let tone = stream(200);
    let side = |kind: u16, link: u16, name| {
        let mut sample = named(testing::Sample::compressed(0, tone.len()), name);
        sample.kind = kind | 0x10;
        sample.link = link;
        sample
    };
    let samples = vec![side(4, 1, "left"), side(2, 0, "right")];
    let (bank, changes) = convert(&file(tone.clone(), samples));
    assert_eq!(changes, []);
    let bytes = bank.to_vec().expect("written").0;
    let sf2 = parse(&bytes).expect("a written file is read");
    assert_eq!(sf2.ignored(), []);
    let channels: Vec<_> = sf2
        .samples()
        .iter()
        .map(|s| s.kind.unwrap().channel)
        .collect();
    let (SampleChannel::Left(right), SampleChannel::Right(left)) = (channels[0], channels[1])
    else {
        panic!("a pair, not {channels:?}");
    };
    assert_eq!((right.get(), left.get()), (1, 0));
}

/// Spec: sf3/type#5
#[test]
fn a_compressed_sample_a_bank_cannot_hold_is_left_out() {
    let changed = |change: fn(&mut Vec<u8>)| {
        let mut tone = stream(200);
        change(&mut tone);
        tone
    };
    let sized = |smpl: &[u8]| testing::Sample::compressed(0, smpl.len());
    let mut outside = sized(&stream(200));
    outside.points[1] += 1;
    let cases = [
        // Two channels, no channel count, another codec, no last page, bytes outside.
        (changed(|t| t[CHANNELS] = 2), None, SampleFault::Channels),
        (
            [page(2, 0, b"\x01vorbis"), page(4, 200, &[0])].concat(),
            None,
            SampleFault::Stream,
        ),
        (
            [page(2, 0, b"OpusHead\0\0\0\x01"), page(4, 200, &[0])].concat(),
            None,
            SampleFault::Stream,
        ),
        (
            changed(|t| t.truncate(t.len() - 1)),
            None,
            SampleFault::Stream,
        ),
        (stream(200), Some(outside), SampleFault::Bounds),
    ];
    for (smpl, header, fault) in cases {
        let header = header.unwrap_or_else(|| sized(&smpl));
        let (bank, changes) = convert(&file(smpl, vec![header]));
        let expected = Change::Sample { sample: 0, fault };
        assert!(changes.contains(&expected), "{fault:?}: {changes:?}");
        assert_eq!(bank.samples().count(), 0, "{fault:?}");
    }
}

/// The first page of a mono Vorbis stream that states `rate`, and its last one at `frames`.
fn stream_at(rate: u32, frames: i64) -> Vec<u8> {
    let identification = [&b"\x01vorbis\0\0\0\0\x01"[..], &rate.to_le_bytes()].concat();
    [page(2, 0, &identification), page(4, frames, &[0; 7])].concat()
}

/// The length of chained streams is the sum of theirs, which a loop may reach into.
#[test]
fn a_chain_of_compressed_streams_has_the_length_of_all_of_them() {
    let smpl = [stream_at(8000, 100), stream_at(8000, 200)].concat();
    let mut header = testing::Sample::compressed(0, smpl.len());
    header.points[2] = 50;
    header.points[3] = 250;
    let (bank, changes) = convert(&file(smpl, vec![header]));
    assert_eq!(changes, []);
    assert_eq!(bank.samples().count(), 1);
}

#[test]
fn a_chain_a_bank_cannot_hold_is_left_out() {
    let two = [
        page(2, 0, b"\x01vorbis\0\0\0\0\x02\0"),
        page(4, 200, &[0; 7]),
    ]
    .concat();
    let cut = stream(200);
    let cases = [
        (
            [stream_at(8000, 200), stream_at(16_000, 200)].concat(),
            SampleFault::PartRate,
        ),
        ([stream(200), two].concat(), SampleFault::Channels),
        (
            [&stream(200)[..], &cut[..cut.len() - 1]].concat(),
            SampleFault::Stream,
        ),
    ];
    for (smpl, fault) in cases {
        let header = testing::Sample::compressed(0, smpl.len());
        let (bank, changes) = convert(&file(smpl, vec![header]));
        let expected = Change::Sample { sample: 0, fault };
        assert!(changes.contains(&expected), "{fault:?}: {changes:?}");
        assert_eq!(bank.samples().count(), 0, "{fault:?}");
    }
}

#[test]
fn a_compressed_sample_under_a_minimum_is_kept() {
    let sized = |smpl: &[u8], loop_end| {
        let mut header = testing::Sample::compressed(0, smpl.len());
        header.points[3] = loop_end;
        header
    };
    let cases = [
        (stream(47), 39, SampleFault::Short),
        (stream(200), 193, SampleFault::LoopEnd),
        (stream(200), 39, SampleFault::LoopLength),
    ];
    for (smpl, loop_end, fault) in cases {
        let header = sized(&smpl, loop_end);
        let (bank, changes) = convert(&file(smpl.clone(), vec![header]));
        assert!(
            changes.contains(&Change::BelowMinimum { sample: 0, fault }),
            "{fault:?}: {changes:?}"
        );
        let (_, sample) = bank.samples().next().expect("kept");
        let Content::Stream(kept) = &sample.content else {
            panic!("a stream");
        };
        assert_eq!(kept.bytes(), smpl);
        assert_eq!(sample.fault(), Some(fault));
    }
}

/// Headers that name the same bytes, or bytes that overlap, do not multiply what is kept.
#[test]
fn the_bytes_of_a_read_bank_are_kept_once() {
    let tone = stream(200);
    let smpl = [&tone[..], &tone, &[0; 50]].concat();
    let whole = smpl.len();
    let one = tone.len();
    // The second stream alone, inside the range of the first, and ranges that reach into the
    // padding.
    let ranges = [
        ("both", 0, 2 * one),
        ("second", one, one),
        ("again", one, one),
        ("padded", one, whole - one),
    ];
    let samples =
        ranges.map(|(name, first, size)| named(testing::Sample::compressed(first, size), name));
    let (bank, changes) = convert(&file(smpl, samples.to_vec()));
    assert_eq!(changes, []);
    assert_eq!(bank.stored_stream_bytes(), whole);
    assert_eq!(bank.stored_points(), 0);
    for ((_, sample), (_, _, size)) in bank.samples().zip(ranges) {
        let Content::Stream(kept) = &sample.content else {
            panic!("a stream");
        };
        assert_eq!(kept.bytes().len(), size);
    }
}

/// A sample of a version 3 file is replaced by another: the new name is written with the
/// old bytes.
#[test]
fn a_change_that_is_not_to_the_audio_keeps_the_bytes() {
    let (mut bank, _) = convert(&testing::Bank::compressed());
    let (at, mut sample) = bank
        .samples()
        .next()
        .map(|(at, s)| (at, s.clone()))
        .expect("the sample");
    sample.name = name("renamed");
    sample.correction = -3;
    bank.set_sample(at, sample).expect("in place");
    let bytes = bank.to_vec().expect("written").0;
    let sf2 = parse(&bytes).expect("a written file is read");
    assert_eq!(stored(&sf2, 0), stream(200));
}
