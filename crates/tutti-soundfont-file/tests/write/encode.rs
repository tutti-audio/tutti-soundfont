//! Samples compressed by [`Pcm::compress`]: what a written bank of them reads back as, and
//! how far the decoded audio is from what was encoded.

use crate::{holding, instrument, named, preset, text, zone};
use core::f64::consts::TAU;
use tutti_buffers::I24;
use tutti_soundfont_file::{
    Bank, Content, Pcm, Quality, Sample, SampleHz, SampleSource, Stream, Version, parse,
};

const RATE: u32 = 44_100;

fn rate() -> SampleHz {
    SampleHz::new(RATE).expect("a rate")
}

/// `count` points of a tone of `harmonics` harmonics of `hertz`, each harmonic as loud as one
/// over its number, peaking below half of full scale.
fn tone(count: usize, hertz: f64, harmonics: u32) -> Vec<i16> {
    let sum: f64 = (1..=harmonics).map(|h| 1.0 / f64::from(h)).sum();
    (0..count)
        .map(|n| {
            let at = TAU * hertz * n as f64 / f64::from(RATE);
            let value: f64 = (1..=harmonics)
                .map(|h| (at * f64::from(h)).sin() / f64::from(h))
                .sum();
            (value / sum * 0.45 * 32_768.0).round() as i16
        })
        .collect()
}

/// The values of the mono stream.
#[track_caller]
fn decode(stream: &[u8]) -> Vec<f32> {
    let audio = tutti_vorbis::decode(stream).expect("an Ogg Vorbis file");
    assert_eq!(audio.channels().count(), 1);
    audio.as_planes().get_plane(0).expect("a plane").to_vec()
}

/// The energy of the difference of `decoded` from `points`, as a fraction of theirs.
fn error(decoded: &[f32], points: &[i16]) -> f64 {
    let exact = points.iter().map(|&p| f64::from(p) / 32_768.0);
    let pairs = exact.clone().zip(decoded);
    let noise: f64 = pairs.map(|(a, &b)| (a - f64::from(b)).powi(2)).sum();
    noise / exact.map(|a| a * a).sum::<f64>()
}

fn compressed(name: &str, pcm: &Pcm) -> Sample {
    let stream = pcm.compress(rate(), Quality::default());
    named(holding(Content::Stream(stream)), name)
}

/// Spec: sf3/shdr#5, sf3/type#5
#[test]
fn compressed_samples_read_back_and_decode_to_their_length() {
    // A tone of 100 points to a period, looped over whole periods, and one of 24 bits.
    let short = Pcm::new(tone(6_000, 441.0, 3)).expect("a sample");
    let short = short.looped(1_000..5_000).expect("a loop");
    let wide_points: Vec<I24> = tone(3_001, 882.0, 1)
        .into_iter()
        .map(|p| I24::new(i32::from(p) << 8).expect("24 bits"))
        .collect();
    let wide = Pcm::new(wide_points).expect("a sample");
    let plain = Pcm::new(tone(100, 441.0, 1)).expect("a sample");

    let mut bank = Bank::new(text("compressed"));
    let first = bank
        .push_sample(compressed("short", &short))
        .expect("a sample");
    bank.push_sample(named(holding(Content::Pcm(plain)), "plain"))
        .expect("a sample");
    let [left, right] = bank
        .push_pair(compressed("left", &short), compressed("right", &wide))
        .expect("a pair");
    let zones = [(first, 0), (left, 1), (right, 1)].map(|(sample, key)| {
        let mut zone = zone(sample);
        let key = tutti_midi1::channel_voice::NoteNumber::new(key).expect("a key");
        zone.keys = Some(tutti_soundfont_file::KeyRange::new(key, key).expect("in order"));
        zone
    });
    let instrument = bank
        .push_instrument(instrument(zones.to_vec()))
        .expect("an instrument");
    bank.push_preset(preset(instrument)).expect("a preset");

    let bytes = bank.to_vec().expect("written").0;
    let sf2 = parse(&bytes).expect("a written file is read");
    assert_eq!(sf2.ignored(), []);
    assert_eq!(sf2.info().version, Version { major: 3, minor: 4 });
    let exact_wide = tone(3_001, 882.0, 1);
    let exact_short = tone(6_000, 441.0, 3);
    for (at, points, looped) in [
        (0, &exact_short, 1_000..5_000),
        (2, &exact_short, 1_000..5_000),
        (3, &exact_wide, 8..2_993),
    ] {
        let SampleSource::Compressed(span) = sf2.samples()[at].source else {
            panic!("sample {at} is compressed");
        };
        let decoded = decode(sf2.sample_data().stream(span).expect("a stream"));
        assert_eq!(decoded.len(), points.len(), "sample {at}");
        assert_eq!(
            span.decoded_loop_start..span.decoded_loop_end,
            looped,
            "sample {at}"
        );
        let error = error(&decoded, points);
        assert!(error < 0.01, "sample {at}: {error}");
    }
    let (read, changes) = Bank::from_sf2(&sf2, text("fallback"));
    assert_eq!(changes, []);
    assert_eq!(read, bank);
    assert_eq!(read.to_vec().expect("written again").0, bytes);
}

/// A 16-bit point and the 24-bit point of the same value are one value to the encoder.
#[test]
fn either_width_is_encoded_as_the_same_values() {
    let points = tone(500, 441.0, 2);
    let wide: Vec<I24> = points
        .iter()
        .map(|&p| I24::new(i32::from(p) << 8).expect("24 bits"))
        .collect();
    let compress = |pcm: Pcm| pcm.compress(rate(), Quality::default());
    let short = compress(Pcm::new(points).expect("a sample"));
    assert_eq!(compress(Pcm::new(wide).expect("a sample")), short);
}

#[test]
fn the_points_forced_around_a_loop_are_what_is_encoded() {
    // Not a whole number of periods, so forcing the points changes them.
    let pcm = Pcm::new(tone(600, 300.0, 1)).expect("a sample");
    let forced = pcm.clone().looped(100..400).expect("a loop");
    assert_ne!(forced.points(), pcm.points());
    let compress = |pcm: &Pcm| pcm.compress(rate(), Quality::default());
    let copied = Pcm::new(forced.points()).expect("a sample");
    assert_eq!(compress(&forced).bytes(), compress(&copied).bytes());
}

/// The step from the last point of the loop back to its first, in the decoded audio.
fn seam(stream: &Stream) -> f64 {
    let decoded = decode(stream.bytes());
    let range = stream.loop_range();
    let at = |point: i64| f64::from(decoded[usize::try_from(point).expect("in the sample")]);
    (at(range.start) - at(range.end - 1)).abs()
}

/// A loop of whole periods of a tone steps from its end to its start as the tone steps between
/// any two points. After coding, at the default quality, that step is no more than twice the
/// largest step of the tone; at the lowest quality it can be far more.
///
/// The bound is for these tones. A tone whose own steps are very small (a sine of 44 Hz) passes
/// it by up to ten times at the default quality: the error of the coding does not follow the
/// signal's slope.
#[test]
fn the_step_across_a_loop_is_bounded_at_the_default_quality() {
    // Tones of 100, 200 and 10 points to a period, and loops of 4,000 points.
    let tones = [(441.0, 1), (220.5, 8), (4_410.0, 1)];
    let mut worst_at_lowest: f64 = 0.0;
    for (hertz, harmonics) in tones {
        let points = tone(6_000, hertz, harmonics);
        let steps = points.windows(2).map(|w| i32::from(w[1]) - i32::from(w[0]));
        let largest = f64::from(steps.map(i32::abs).max().expect("steps")) / 32_768.0;
        let bound = 2.0 * largest;
        for start in [500, 1_000, 1_234] {
            let pcm = Pcm::new(points.clone()).expect("a sample");
            let pcm = pcm.looped(start..start + 4_000).expect("a loop");
            let step = seam(&pcm.compress(rate(), Quality::default()));
            assert!(
                step <= bound,
                "{hertz} Hz from {start}: {step} over {bound}"
            );
            let lowest = seam(&pcm.compress(rate(), Quality::MIN));
            worst_at_lowest = worst_at_lowest.max(lowest / bound);
        }
    }
    assert!(worst_at_lowest > 1.0, "{worst_at_lowest}");
}

/// Spec: sf2/7.10#14
#[test]
fn a_sample_at_any_rate_is_compressed() {
    let pcm = Pcm::new(tone(600, 441.0, 1)).expect("a sample");
    for rate in [1, 399, 96_000, u32::MAX] {
        let rate = SampleHz::new(rate).expect("a rate");
        let stream = pcm.compress(rate, Quality::default());
        assert_eq!(stream.length(), 600);
        assert_eq!(decode(stream.bytes()).len(), 600);
    }
}
