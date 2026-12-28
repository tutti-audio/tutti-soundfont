//! Version 3 banks, their samples decoded from Ogg Vorbis. Each file of `tests/data` is a sine
//! of amplitude 1/8 sampled at 8000 Hz, encoded by ffmpeg's `libvorbis`: `mono.ogg` is 200
//! samples of 400 Hz, `mono2.ogg` 300 of 500 Hz, and `stereo.ogg` is `mono.ogg`'s signal on two
//! channels.

use super::{MODES, layer, load, sounding};
use tutti_buffers::{AudioBuf, I24, Sample as _};
use tutti_dsp_sample::LoopMode;
use tutti_soundfont::{Bank, BankLoader, SampleFault, SamplePoints};
use tutti_soundfont_file::{Content, InfoText};
use tutti_soundfont_file_testing::{
    Bank as File, Instrument, Preset, Sample, Zone, amount, page, sample, stream, version, zone,
};
use tutti_units::{SampleRate, Samples};
use tutti_vorbis::Quality;

const MONO: &[u8] = include_bytes!("../data/mono.ogg");
const MONO2: &[u8] = include_bytes!("../data/mono2.ogg");
const STEREO: &[u8] = include_bytes!("../data/stereo.ogg");

/// The zero points that follow a sample (§6.1).
const GUARD: usize = 46;

/// A version 3.1 bank of `smpl` and `samples`, with preset `n` on an instrument of one looping
/// zone on sample `n`.
fn compressed(smpl: Vec<u8>, samples: Vec<Sample>) -> File {
    let count = samples.len();
    let mut file = File {
        presets: (0..count).map(|n| preset(n, [n])).collect(),
        instruments: (0..count).map(|n| over([n])).collect(),
        samples,
        smpl: Some(smpl),
        ..File::default()
    };
    file.info[0].1 = version(3, 1);
    file
}

/// Preset number `number`, with a zone on each of `instruments`.
fn preset<const N: usize>(number: usize, instruments: [usize; N]) -> Preset {
    Preset {
        name: "preset",
        number: u16::try_from(number).unwrap(),
        zones: instruments
            .map(|n| zone([super::instrument(i16::try_from(n).unwrap())]))
            .to_vec(),
        ..Preset::default()
    }
}

/// An instrument with a looping zone on each of `samples`.
fn over<const N: usize>(samples: [usize; N]) -> Instrument {
    let zones: [Zone; N] =
        samples.map(|n| zone([amount(MODES, 1), sample(i16::try_from(n).unwrap())]));
    Instrument {
        name: "instrument",
        zones: zones.to_vec(),
    }
}

/// `streams` one after another, each with a header from its first byte to one past its last.
fn bank_of(streams: &[&[u8]]) -> File {
    let mut smpl = Vec::new();
    let samples = streams
        .iter()
        .map(|stream| {
            let first = smpl.len();
            smpl.extend_from_slice(stream);
            Sample::compressed(first, stream.len())
        })
        .collect();
    compressed(smpl, samples)
}

/// The regions preset `number` sounds for key 60.
fn regions(bank: &Bank, number: u16) -> usize {
    let preset = bank.presets().find(|p| p.number == number).unwrap().id;
    bank.regions(preset, super::note(60), super::velocity(100))
        .count()
}

/// The 16-bit points of the first layer of preset `number`.
fn points(bank: &Bank, number: u16) -> &[i16] {
    let preset = bank.presets().find(|p| p.number == number).unwrap().id;
    let region = bank
        .regions(preset, super::note(60), super::velocity(100))
        .next()
        .expect("a region");
    match bank.points(&bank.region(region).layers()[0]) {
        Some(SamplePoints::Short(points)) => points,
        _ => panic!("16-bit points"),
    }
}

/// The greatest distance of `points` from the sine of `frequency` they were encoded from.
fn distance(points: &[i16], frequency: f64) -> f64 {
    points
        .iter()
        .enumerate()
        .map(|(at, &point)| {
            let phase = core::f64::consts::TAU * frequency * at as f64 / 8000.0;
            (f64::from(point) - 4096.0 * phase.sin()).abs()
        })
        .fold(0.0, f64::max)
}

/// Each stream ends one byte before the header's end, decodes to the number of samples its last
/// page states, and is followed by the 46 zeros of any sample.
///
/// Spec: sf3/decode#1, sf3/decode#2, sf3/decode#3
#[test]
fn a_compressed_sample_is_its_decoded_stream() {
    let bank = load(&bank_of(&[MONO, MONO2]));
    assert!(bank.unusable_samples().is_empty());
    for (number, frames, frequency) in [(0, 200, 400.0), (1, 300, 500.0)] {
        let points = points(&bank, number);
        assert_eq!(points.len(), frames + GUARD);
        let (sample, guard) = points.split_at(frames);
        assert!(distance(sample, frequency) < 400.0, "sample {number}");
        assert!(guard.iter().all(|&point| point == 0));
    }
}

#[test]
fn the_points_are_the_decoded_values_in_the_pools_format() {
    let decoded = tutti_vorbis::decode(MONO).unwrap();
    let values = decoded.as_planes().get_plane(0).unwrap().to_vec();

    let narrow = load(&bank_of(&[MONO]));
    let expected: Vec<i16> = values.iter().map(|v| v.convert_to()).collect();
    assert_eq!(&points(&narrow, 0)[..200], expected);

    // With `sm24` the pool is 24-bit, and the decoded points are too.
    let mut file = bank_of(&[MONO]);
    file.info[0].1 = version(3, 4);
    let low = file.smpl.as_ref().unwrap().len() / 2;
    file.sm24 = Some(vec![0; low + low % 2]);
    let wide = load(&file);
    let layer = layer(&wide);
    let Some(SamplePoints::Wide(points)) = wide.points(&layer) else {
        panic!("24-bit points");
    };
    let expected: Vec<I24> = values.iter().map(|v| v.convert_to()).collect();
    assert_eq!(&points[..200], expected);
}

/// The loop points of a header count from the first decoded sample, whatever its stream follows.
///
/// Spec: sf3/decode#4
#[test]
fn loop_points_count_from_the_decoded_start() {
    let mut file = bank_of(&[MONO, MONO2]);
    file.samples[1].points[2] = 30;
    file.samples[1].points[3] = 280;
    // One past the 200 samples of the first: no loop.
    file.samples[0].points[3] = 201;
    let bank = load(&file);
    let layout = |number: u16| {
        let preset = bank.presets().find(|p| p.number == number).unwrap().id;
        let region = bank.regions(preset, super::note(60), super::velocity(100));
        let region = region.into_iter().next().expect("a region");
        bank.region(region).layers()[0].layout()
    };
    let LoopMode::Continuous(looped) = layout(1).loop_mode() else {
        panic!("a loop");
    };
    assert_eq!(looped.span(), Samples::new(30)..Samples::new(280));
    assert_eq!(layout(1).region(), Samples::new(0)..Samples::new(300));
    assert!(matches!(layout(0).loop_mode(), LoopMode::NoLoop));
}

/// A stream that is not mono, has a damaged page, is cut off or is no Vorbis file, and a range
/// that names no bytes, each make their sample unusable; the good one still sounds.
///
/// Spec: sf3/decode#5, sf3/decode#6
#[test]
fn a_sample_that_cannot_be_decoded_is_listed_and_only_its_users_are_silent() {
    let mut damaged = MONO.to_vec();
    damaged[MONO.len() - 10] ^= 1;
    let cut = &MONO[..MONO.len() - 10];
    let fake = stream(200);
    let mut file = bank_of(&[STEREO, &damaged, cut, &fake, MONO, b"not Ogg", MONO2]);
    // The range of sample 5 lies past `smpl`.
    file.samples[5] = Sample::compressed(1_000_000, 7);
    // And one that no zone plays.
    file.samples.push(Sample::compressed(0, STEREO.len()));
    let bank = load(&file);

    let listed: Vec<usize> = bank.unusable_samples().iter().map(|u| u.sample).collect();
    assert_eq!(listed, [0, 1, 2, 3, 5, 7]);
    let fault = |n: usize| &bank.unusable_samples()[n].fault;
    assert!(matches!(fault(0), SampleFault::Channels(2)), "{}", fault(0));
    for n in 1..4 {
        assert!(matches!(fault(n), SampleFault::Decode(_)), "{}", fault(n));
    }
    assert!(matches!(fault(4), SampleFault::NoStream), "{}", fault(4));
    for number in [0, 1, 2, 3, 5] {
        assert_eq!(regions(&bank, number), 0, "preset {number}");
    }
    assert_eq!(points(&bank, 4).len(), 200 + GUARD);
    assert_eq!(points(&bank, 6).len(), 300 + GUARD);
}

/// The whole preset goes, the good zones beside the unusable one with it, and whether the bad
/// sample is under the same instrument or another.
///
/// Spec: sf3/decode#7
#[test]
fn every_instrument_and_preset_that_uses_an_unusable_sample_is_rejected() {
    let mut file = bank_of(&[MONO, b"not Ogg"]);
    file.instruments = vec![over([0]), over([1]), over([0, 1])];
    file.presets = vec![preset(0, [0]), preset(1, [2]), preset(2, [0, 1])];
    let bank = load(&file);
    assert_eq!(regions(&bank, 0), 1);
    assert_eq!(regions(&bank, 1), 0);
    assert_eq!(regions(&bank, 2), 0);
    assert_eq!(bank.presets().len(), 3);
}

/// Spec: sf3/decode#8
#[test]
fn zero_bytes_after_a_stream_in_its_range_are_ignored() {
    let mut padded = MONO.to_vec();
    padded.extend([0; 3]);
    let bank = load(&bank_of(&[&padded, MONO2]));
    assert!(bank.unusable_samples().is_empty());
    assert_eq!(points(&bank, 0).len(), 200 + GUARD);
}

/// Streams chained in the range of one sample (RFC 3533 §4) are that sample: each is decoded,
/// one after the other.
///
/// Spec: sf3/decode#9
#[test]
fn a_chain_of_streams_is_one_sample() {
    let chain = [MONO, MONO2].concat();
    let bank = load(&bank_of(&[&chain, MONO, MONO2]));
    assert!(bank.unusable_samples().is_empty());
    let whole = points(&bank, 0);
    assert_eq!(whole.len(), 200 + 300 + GUARD);
    assert_eq!(&whole[..200], &points(&bank, 1)[..200]);
    assert_eq!(&whole[200..500], &points(&bank, 2)[..300]);
}

/// [`MONO2`] with a first page that is sound Ogg and states a Vorbis version there is none of
/// (Vorbis I §4.2.2), its checksum made to match again (RFC 3533 §6).
fn unknown_version() -> Vec<u8> {
    let mut stream = MONO2.to_vec();
    // The header of the page, its one segment size, then `\x01vorbis` and the version.
    let page = 27 + 1 + usize::from(stream[27]);
    stream[27 + 1 + 7] = 1;
    stream[22..26].fill(0);
    let checksum = stream[..page].iter().fold(0_u32, |crc, &byte| {
        (0..8).fold(crc ^ (u32::from(byte) << 24), |crc, _| {
            (crc << 1) ^ (0x04C1_1DB7 * (crc >> 31))
        })
    });
    stream[22..26].copy_from_slice(&checksum.to_le_bytes());
    stream
}

/// A later stream of a chain that is at another rate, has two channels, is cut off or has a
/// damaged header makes the sample unusable: none of it is dropped to keep the rest.
///
/// Spec: sf3/decode#9
#[test]
fn a_chain_whose_later_stream_cannot_follow_is_listed() {
    let rate = SampleRate::new(16_000.0).unwrap();
    let audio = AudioBuf::from_mono(rate, &[0.0_f32; 400]);
    let faster = tutti_vorbis::encode(&audio, Quality::new(0.5).unwrap()).unwrap();
    let other_rate = [MONO, &faster].concat();
    let two_channels = [MONO, STEREO].concat();
    let cut = [MONO, &MONO2[..MONO2.len() - 10]].concat();
    let mut damaged = [MONO, MONO2].concat();
    // In the identification header of the later stream.
    damaged[MONO.len() + 40] ^= 1;
    let refused = [MONO, &unknown_version()].concat();
    let bank = load(&bank_of(&[
        &other_rate,
        &two_channels,
        &cut,
        &damaged,
        &refused,
    ]));

    let fault = |n: usize| &bank.unusable_samples()[n].fault;
    assert_eq!(bank.unusable_samples().len(), 5);
    assert!(
        matches!(
            fault(0),
            SampleFault::PartRate { first, later } if first.get() == 8000.0 && later.get() == 16_000.0
        ),
        "{}",
        fault(0)
    );
    assert!(matches!(fault(1), SampleFault::Channels(2)), "{}", fault(1));
    for n in 2..5 {
        assert!(matches!(fault(n), SampleFault::Decode(_)), "{}", fault(n));
    }
}

/// The points the player decodes and the length the writer's side reads of one sample of
/// `bytes`, `None` where one of them refuses it.
fn lengths(bytes: &[u8]) -> (Option<usize>, Option<u32>) {
    let file = bank_of(&[bytes]).bytes();
    let sf2 = tutti_soundfont_file::parse(&file).expect("a sound file");
    let played = Bank::new(&sf2).expect("a bank");
    let played = played
        .unusable_samples()
        .is_empty()
        .then(|| points(&played, 0).len() - GUARD);
    let name = InfoText::new("bank").expect("a text");
    let (converted, _) = tutti_soundfont_file::Bank::from_sf2(&sf2, name);
    let read = converted.samples().next().map(|(_, sample)| {
        let Content::Stream(stream) = &sample.content else {
            panic!("a compressed sample");
        };
        stream.length()
    });
    (played, read)
}

/// Bytes that are no page between or after chained streams are passed over to the next capture
/// pattern, by the player and by the writer's side alike (RFC 3533 §6). `MONO` is of 200
/// samples and `MONO2` of 300.
///
/// Spec: sf3/decode#9
#[test]
fn the_player_and_the_writer_agree_on_bytes_between_streams() {
    let both = (Some(500), Some(500));
    let first = (Some(200), Some(200));
    let neither = (None, None);
    let with = |junk: &[u8]| [MONO, junk, MONO2].concat();
    assert_eq!(lengths(&with(b"")), both);
    assert_eq!(lengths(&with(b"junk")), both);
    assert_eq!(lengths(&with(&[0; 3])), both);
    // Not the start of a page: a version of the format there is none of.
    assert_eq!(lengths(&with(b"OggS\x01\0")), both);
    assert_eq!(lengths(&[MONO, b"junk"].concat()), first);
    assert_eq!(lengths(&[MONO, b"OggS\0"].concat()), first);
    // A capture pattern with no sound first page of a stream behind it: audio would be left out.
    assert_eq!(lengths(&with(b"OggS\0\0")), neither);
    assert_eq!(lengths(&[MONO, b"junkOggS\0\x02"].concat()), neither);
    // A sound page that states what a first page does and is not marked as one.
    let mut identification = b"\x01vorbis\0\0\0\0\x01".to_vec();
    identification.extend(8000_u32.to_le_bytes());
    let unmarked = [page(0, 0, &identification), page(4, 300, &[0; 7])].concat();
    assert_eq!(lengths(&[MONO, &unmarked].concat()), neither);
    // A first page whose checksum is wrong, in a byte of the highest bit rate it states.
    let mut damaged = MONO2.to_vec();
    damaged[27 + 1 + 16] ^= 1;
    assert_eq!(lengths(&[MONO, b"junk", &damaged].concat()), neither);
}

/// Two headers over the same bytes play the same decoded points.
#[test]
fn a_stream_two_headers_name_is_kept_once() {
    let mut file = bank_of(&[MONO, MONO]);
    file.samples[1] = file.samples[0];
    let bank = load(&file);
    assert_eq!(points(&bank, 0).as_ptr(), points(&bank, 1).as_ptr());
}

/// PCM points and streams may be mixed. A PCM sample is read from `smpl` alone, so one that ends
/// with it does not run on into the decoded points.
#[test]
fn a_pcm_sample_beside_the_streams_ends_with_the_sample_data() {
    let mut smpl = MONO.to_vec();
    smpl.resize(MONO.len().next_multiple_of(2), 0);
    let first = u32::try_from(smpl.len() / 2).unwrap();
    smpl.extend((1..=48_i16).flat_map(i16::to_le_bytes));
    let pcm = Sample {
        points: [first, first + 48, first + 8, first + 40],
        ..Sample::default()
    };
    let bank = load(&compressed(
        smpl,
        vec![Sample::compressed(0, MONO.len()), pcm],
    ));
    assert_eq!(points(&bank, 1), (1..=48).collect::<Vec<i16>>());
}

/// A sample of no known type plays nothing, so its bytes are not decoded.
#[test]
fn a_compressed_sample_of_an_unknown_type_is_not_decoded() {
    let mut file = bank_of(&[b"not Ogg"]);
    file.samples[0].kind = 0x1f;
    let bank = load(&file);
    assert!(bank.unusable_samples().is_empty());
    assert_eq!(regions(&bank, 0), 0);
    assert!(sounding(&bank, 60, 100).is_empty());
}

/// Two good streams, one that cannot be decoded between them, a header that shares the first
/// one's bytes and one of an unknown type, which is never decoded.
fn mixed() -> File {
    let mut file = bank_of(&[MONO, b"not Ogg", MONO2, MONO, MONO]);
    file.samples[3] = file.samples[0];
    file.samples[4].kind = 0x1f;
    file
}

/// A step decodes one stream, and the bank is the one that one call makes.
#[test]
fn a_loader_decodes_one_stream_a_step() {
    let bytes = mixed().bytes();
    let expected = load(&mixed());
    let mut loader = BankLoader::new(bytes.clone());
    let mut progress = Vec::new();
    loop {
        let done = loader.step().unwrap().is_break();
        progress.push((loader.samples(), loader.samples_decoded()));
        if done {
            break;
        }
    }
    // Read; the first stream; the one that fails; the last, with its sharer; build.
    let counts = [0, 1, 2, 4, 4];
    assert_eq!(progress, counts.map(|done| (Some(4), done)));
    let bank = loader.into_parts().0.expect("a loaded bank");
    let run = BankLoader::new(bytes).run().unwrap();
    for bank in [&bank, &run] {
        assert_eq!(bank.unusable_samples().len(), 1);
        assert_eq!(bank.unusable_samples()[0].sample, 1);
        for number in 0..5 {
            assert_eq!(regions(bank, number), regions(&expected, number));
        }
        for number in [0, 2, 3] {
            assert_eq!(points(bank, number), points(&expected, number));
        }
        assert_eq!(points(bank, 0).as_ptr(), points(bank, 3).as_ptr());
    }
}

/// A stream that fails in the middle is listed by the bank; no step fails for it, and dropping
/// the loader there is fine.
#[test]
fn a_loader_goes_on_past_a_stream_that_cannot_be_decoded() {
    let mut loader = BankLoader::new(mixed().bytes());
    for _ in 0..3 {
        assert!(loader.step().unwrap().is_continue());
    }
    assert_eq!(loader.samples_decoded(), 2);
    let (bank, _) = loader.into_parts();
    assert!(bank.is_none());
}

/// Progress before the first step of a load of `file`, and after each one.
fn progress(file: &File) -> Vec<f32> {
    let mut loader = BankLoader::new(file.bytes());
    let mut seen = vec![loader.progress()];
    while loader.step().expect("a step").is_continue() {
        seen.push(loader.progress());
    }
    seen.push(loader.progress());
    seen
}

#[test]
fn a_step_adds_progress_in_proportion_to_the_stream_it_decodes() {
    let seen = progress(&bank_of(&[MONO, MONO2]));
    // Before the read, after it, after each stream, and made.
    assert_eq!(seen.len(), 5);
    assert_eq!(seen[0], 0.0);
    assert!(seen.windows(2).all(|pair| pair[0] < pair[1]), "{seen:?}");
    assert_eq!(seen[4], 1.0);
    let added = (seen[3] - seen[2]) / (seen[2] - seen[1]);
    let longer = MONO2.len() as f32 / MONO.len() as f32;
    assert!((added - longer).abs() < 1e-4, "{added} {longer}");
    // Decoding is most of the work.
    assert!(seen[1] < 0.1 && seen[3] > 0.9, "{seen:?}");
}

/// A stream that cannot be decoded takes a step for each sample on it, and its work counts once.
#[test]
fn a_stream_tried_twice_is_not_counted_twice() {
    let garbage = [0x5a; 500];
    let samples = vec![
        Sample::compressed(0, garbage.len()),
        Sample::compressed(0, garbage.len()),
    ];
    let seen = progress(&compressed(garbage.to_vec(), samples));
    assert_eq!(seen.len(), 5);
    assert_eq!(seen[2], seen[3]);
    assert!(seen[3] < 1.0, "{seen:?}");
}
