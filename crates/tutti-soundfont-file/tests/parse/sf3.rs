//! Version 3 banks: compressed samples beside PCM ones.
//!
//! The streams are Ogg pages shaped as a Vorbis stream is, and nothing is decoded.

use crate::{one_ignored, read, refused};
use tutti_soundfont_file::{
    CompressedSpan, Ignored, LowBytesFault, ParseError, PcmSpan, SampleChannel, SampleHeader,
    SampleSource, Version, parse,
};
use tutti_soundfont_file_testing::{Bank, FRAMES, Sample, page, stream, version};

const ROM: u16 = 0x8000;
const COMPRESSED: u16 = 0x10;

#[track_caller]
fn span(header: SampleHeader) -> CompressedSpan {
    let SampleSource::Compressed(span) = header.source else {
        panic!("a compressed sample, not {:?}", header.source);
    };
    span
}

/// The default version 3 bank with `smpl` and these sample headers.
fn with(smpl: Vec<u8>, samples: &[Sample]) -> Bank {
    Bank {
        smpl: Some(smpl),
        samples: samples.to_vec(),
        ..Bank::compressed()
    }
}

/// A version 3 bank of one compressed sample that is the whole of `smpl`.
fn one_stream(smpl: Vec<u8>) -> Bank {
    let sample = Sample::compressed(0, smpl.len());
    with(smpl, &[sample])
}

/// Spec: sf3/version#1
#[test]
fn version_3_is_read_with_any_minor() {
    for minor in [0, 1, 4] {
        let mut bank = Bank::compressed();
        bank.info[0].1 = version(3, minor);
        let sf2 = read(&bank);
        assert_eq!(sf2.info().version, Version { major: 3, minor });
        assert_eq!(sf2.ignored(), []);
    }
}

/// Spec: sf3/version#2
#[test]
fn versions_1_and_4_are_refused_as_before() {
    for major in [1, 4] {
        let mut bank = Bank::compressed();
        bank.info[0].1 = version(major, 0);
        let error = ParseError::UnsupportedVersion {
            version: Version { major, minor: 0 },
        };
        assert_eq!(refused(&bank.bytes()), error);
    }
}

/// Spec: sf3/type#1, sf3/shdr#1, sf3/shdr#2
#[test]
fn a_flagged_sample_is_a_range_of_bytes_and_a_loop_of_its_own() {
    let first = stream(200);
    let second = stream(50);
    let smpl = [&first[..], &second].concat();
    let samples = [
        Sample::compressed(0, first.len()),
        Sample::compressed(first.len(), second.len()),
    ];
    let sf2 = read(&with(smpl, &samples));
    assert_eq!(sf2.ignored(), []);
    let header = sf2.samples()[1];
    let expected = CompressedSpan {
        first_byte: first.len().try_into().unwrap(),
        end_byte: (first.len() + second.len()).try_into().unwrap(),
        decoded_loop_start: 8,
        decoded_loop_end: 40,
    };
    assert_eq!(span(header), expected);
    assert_eq!(header.kind.unwrap().channel, SampleChannel::Mono);
    // The end is one past the last byte.
    assert_eq!(sf2.sample_data().stream(expected), Some(&second[..]));
    assert_eq!(
        sf2.sample_data().stream(span(sf2.samples()[0])),
        Some(&first[..])
    );
}

/// PCM points come first; an unflagged sample keeps the rules of version 2.
///
/// Spec: sf3/shdr#3
#[test]
fn an_unflagged_sample_of_a_version_3_file_is_pcm() {
    // 94 points, then an odd number of stream bytes.
    let mut smpl = vec![1; 188];
    let tone = stream(200);
    assert_eq!(tone.len() % 2, 1);
    smpl.extend(&tone);
    let pcm = Sample {
        points: [2, 48, 8, 40],
        ..Sample::default()
    };
    let sf2 = read(&with(smpl, &[pcm, Sample::compressed(188, tone.len())]));
    assert_eq!(sf2.ignored(), []);
    let expected = PcmSpan {
        start: 2,
        end: 48,
        loop_start: 8,
        loop_end: 40,
    };
    assert_eq!(sf2.samples()[0].source, SampleSource::Pcm(expected));
    assert_eq!(
        sf2.sample_data().stream(span(sf2.samples()[1])),
        Some(&tone[..])
    );
}

/// Spec: sf3/smpl#1
#[test]
fn an_odd_smpl_of_version_3_may_go_without_its_pad() {
    let bank = Bank::compressed();
    let size = bank.smpl.as_ref().unwrap().len();
    assert_eq!(size % 2, 1);
    for padded in [true, false] {
        let mut riff = bank.riff();
        let sdta = riff.list_mut(b"sdta");
        sdta.chunks[0].pad = padded;
        // The sizes around an unpadded chunk are odd, and they go without a pad too.
        sdta.pad = false;
        riff.pad = false;
        let sf2 = parse(riff.bytes().leak()).expect("the bank is read");
        assert_eq!(sf2.ignored(), []);
        let tone = sf2.sample_data().stream(span(sf2.samples()[0]));
        assert_eq!(tone.map(<[u8]>::len), Some(size));
        assert_eq!(sf2.presets().len(), 1);
    }

    let mut version_2 = Bank {
        smpl: Some(vec![0; 189]),
        ..Bank::default()
    }
    .riff();
    version_2.list_mut(b"sdta").chunks[0].pad = false;
    version_2.list_mut(b"sdta").pad = false;
    version_2.pad = false;
    let odd = ParseError::OddSampleData { size: 189 };
    assert_eq!(refused(&version_2.bytes()), odd);
}

/// Spec: sf3/type#2
#[test]
fn the_flag_is_no_part_of_a_version_3_type() {
    let tone = stream(200);
    let sample = |kind, link| Sample {
        kind: kind | COMPRESSED,
        link,
        ..Sample::compressed(0, tone.len())
    };
    let pcm = Sample {
        kind: 4,
        link: 1,
        ..Sample::default()
    };
    let mut smpl = vec![0; 188];
    let samples = [
        // A PCM left and a compressed right one.
        pcm,
        Sample {
            points: [188, 188 + u32::try_from(tone.len()).unwrap(), 8, 40],
            ..sample(2, 0)
        },
    ];
    smpl.extend(&tone);
    let sf2 = read(&with(smpl, &samples));
    assert_eq!(sf2.ignored(), []);
    let channels: Vec<_> = sf2
        .samples()
        .iter()
        .map(|s| s.kind.unwrap().channel)
        .collect();
    let SampleChannel::Left(right) = channels[0] else {
        panic!("a left sample");
    };
    let SampleChannel::Right(left) = channels[1] else {
        panic!("a right sample");
    };
    assert_eq!((right.get(), left.get()), (1, 0));
}

/// Spec: sf3/type#3
#[test]
fn the_flag_in_a_version_2_file_is_listed_and_names_no_type() {
    let flagged = Sample {
        kind: COMPRESSED | 1,
        points: [0, 1_000, 8, 40],
        ..Sample::default()
    };
    let bank = Bank {
        samples: vec![flagged],
        ..Bank::default()
    };
    let (sf2, what) = one_ignored(&bank);
    assert_eq!(what, Ignored::CompressedInVersion2 { record: 0 });
    let header = sf2.samples()[0];
    assert_eq!(header.kind, None);
    // Not read as compressed: the four numbers are as written.
    assert!(matches!(header.source, SampleSource::Pcm(span) if span.end == 1_000));
}

/// Spec: sf3/shdr#4
#[test]
fn a_range_outside_smpl_or_empty_is_listed() {
    let tone = stream(200);
    let length = u32::try_from(tone.len()).unwrap();
    for [first, end] in [[0, length + 1], [length, length], [9, 3], [0, u32::MAX]] {
        let sample = Sample {
            points: [first, end, 0, 0],
            kind: COMPRESSED | 1,
            ..Sample::default()
        };
        let (sf2, what) = one_ignored(&with(tone.clone(), &[sample]));
        assert_eq!(what, Ignored::StreamBounds { record: 0 }, "{first}..{end}");
        assert_eq!(sf2.sample_data().stream(span(sf2.samples()[0])), None);
    }
}

/// The default compressed sample with these loop points, over `smpl`.
fn looped(smpl: Vec<u8>, loop_start: u32, loop_end: u32) -> Vec<Ignored> {
    let mut sample = Sample::compressed(0, smpl.len());
    sample.points[2] = loop_start;
    sample.points[3] = loop_end;
    let sf2 = read(&with(smpl, &[sample]));
    assert_eq!(span(sf2.samples()[0]).decoded_loop_end, loop_end);
    sf2.ignored().to_vec()
}

/// Spec: sf3/loop#1
#[test]
fn a_loop_past_the_length_the_stream_states_is_listed() {
    let past = vec![Ignored::StreamLoop { record: 0 }];
    assert_eq!(looped(stream(200), 0, FRAMES), []);
    assert_eq!(looped(stream(200), 0, FRAMES + 1), past);
    assert_eq!(looped(stream(200), FRAMES + 1, 0), past);
    // Zero padding after the last page is in the range and changes nothing.
    let padded = [stream(200), vec![0; 3]].concat();
    assert_eq!(looped(padded, 0, FRAMES + 1), past);
}

#[test]
fn a_length_the_framing_does_not_state_lists_no_loop() {
    let header = page(2, 0, b"\x01vorbis");
    let other_codec = [page(2, 0, b"OpusHead"), page(4, 10, &[0])].concat();
    let no_end = [header.clone(), page(0, 10, &[0])].concat();
    let no_position = [header.clone(), page(4, -1, &[0])].concat();
    let mut cut = [header.clone(), page(4, 10, &[0; 9])].concat();
    cut.pop();
    let mut not_ogg = stream(10);
    not_ogg[0] = b'o';
    let mut version_1 = stream(10);
    version_1[4] = 1;
    for smpl in [
        other_codec,
        no_end,
        no_position,
        cut,
        not_ogg,
        version_1,
        header,
    ] {
        assert_eq!(looped(smpl, 0, 40), []);
    }
}

/// Spec: sf3/sm24#1
#[test]
fn sm24_counts_from_minor_version_4() {
    for (minor, counts) in [(1, false), (4, true)] {
        let mut bank = Bank::compressed();
        let points = bank.smpl.as_ref().unwrap().len() / 2;
        bank.info[0].1 = version(3, minor);
        bank.sm24 = Some(vec![7; points.next_multiple_of(2)]);
        let sf2 = read(&bank);
        assert_eq!(sf2.sample_data().low_bytes().is_some(), counts);
        let fault = Ignored::LowBytes {
            fault: LowBytesFault::Version,
        };
        let expected = if counts { vec![] } else { vec![fault] };
        assert_eq!(sf2.ignored(), expected);
    }
}

/// No source says what a compressed sample in a ROM is.
#[test]
fn a_compressed_rom_sample_has_no_kind() {
    let mut bank = one_stream(stream(200));
    bank.samples[0].kind = ROM | COMPRESSED | 1;
    bank.samples[0].points = [1_000, 2_000, 8, 40];
    bank.info.push((*b"irom", b"1MGM\0\0".to_vec()));
    bank.info.push((*b"iver", version(1, 36)));
    let (sf2, what) = one_ignored(&bank);
    assert_eq!(what, Ignored::SampleType { record: 0 });
    assert_eq!(sf2.samples()[0].kind, None);
    assert_eq!(span(sf2.samples()[0]).end_byte, 2_000);
}
